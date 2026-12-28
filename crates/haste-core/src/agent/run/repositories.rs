//! Reviewed, bounded repository changes. The model has no tools, checkout,
//! SSH session or write authority. Only the fixed worker may apply validated
//! replacements to the exact existing source files it supplied to the model.
use super::*;
use crate::projects::alias_key;
use crate::storage::ApprovalPolicy;
use request::Request;

mod request;
#[cfg(test)]
mod tests;
mod transport;

const MAX_REPOS: usize = 8;
const AGENTS: [Agent; 2] = [Agent::Omp, Agent::Claude];
const POLICY: &str = "Access or task limits changed. Review the request again.";

pub(super) fn matches(text: &str) -> bool {
    request::matches(text)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Agent {
    Omp,
    Claude,
}

impl Agent {
    fn name(self) -> &'static str {
        match self {
            Self::Omp => "Oh My Pi",
            Self::Claude => "Claude Code",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Omp => "omp",
            Self::Claude => "claude",
        }
    }

    fn permitted(self, settings: &Settings) -> bool {
        let aliases = match self {
            Self::Omp => ["oh-my-pi", "ohmypi", "bun"],
            Self::Claude => ["claude-code", "claudecode", "node"],
        };
        [self.name(), self.command()]
            .into_iter()
            .chain(aliases)
            .all(|n| allowed(n, settings))
    }
}

fn allowed(name: &str, settings: &Settings) -> bool {
    crate::safety::check_app(name, &settings.excluded_apps).is_ok()
}

fn label(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.starts_with('.')
        && name.trim() == name
        && name.len() <= 48
        && !alias_key(name).is_empty()
        && !name.split_whitespace().any(|w| w.len() > 32)
        && !["sk-", "ghp_", "github_pat_", "akia", "secret", "password"]
            .iter()
            .any(|s| lower.contains(s))
}

#[derive(serde::Deserialize)]
struct Checkout {
    name: String,
    id: String,
}

struct Policy {
    excluded: Vec<String>,
    roots: Vec<String>,
    #[cfg(target_os = "macos")]
    hosts: std::collections::BTreeMap<String, bool>,
    approval: ApprovalPolicy,
    parallel: u32,
    limits: (u32, u64, u64),
}

impl Policy {
    fn snapshot(s: &Settings) -> Self {
        Self {
            excluded: s.excluded_apps.clone(),
            roots: s.project_roots.clone(),
            #[cfg(target_os = "macos")]
            hosts: s.machine_hosts.clone(),
            approval: s.approval_policy,
            parallel: s.max_tasks,
            limits: (
                s.limits.max_turns,
                s.limits.max_wall_secs,
                s.limits.max_output_tokens,
            ),
        }
    }

    fn current(&self) -> Result<(), &'static str> {
        let s = crate::actions::launch::named::settings().map_err(|_| POLICY)?;
        #[cfg(target_os = "macos")]
        if self.hosts != s.machine_hosts {
            return Err(POLICY);
        }
        if self.excluded != s.excluded_apps
            || self.roots != s.project_roots
            || self.approval != s.approval_policy
            || self.parallel != s.max_tasks
            || self.limits
                != (
                    s.limits.max_turns,
                    s.limits.max_wall_secs,
                    s.limits.max_output_tokens,
                )
        {
            return Err(POLICY);
        }
        Ok(())
    }
}

enum Destination {
    Local,
    #[cfg(target_os = "macos")]
    Ssh(crate::machines::ssh::Host),
}

impl Destination {
    fn name(&self) -> &str {
        match self {
            Self::Local if cfg!(target_os = "macos") => "This Mac",
            Self::Local => "This computer",
            #[cfg(target_os = "macos")]
            Self::Ssh(host) => &host.alias,
        }
    }

    fn remote(&self) -> bool {
        !matches!(self, Self::Local)
    }
}

fn destinations(s: &Settings) -> Vec<Destination> {
    let choices = vec![Destination::Local];
    #[cfg(target_os = "macos")]
    let mut choices = choices;
    #[cfg(target_os = "macos")]
    if allowed("ssh", s) {
        for (alias, &windows) in &s.machine_hosts {
            if label(alias) && allowed(alias, s) {
                if let Ok(host) = crate::machines::ssh::Host::new(alias, windows) {
                    choices.push(Destination::Ssh(host));
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = s;
    choices
}

async fn local_key(settings: &Settings) -> String {
    #[cfg(target_os = "macos")]
    if allowed("scutil", settings) {
        if let Ok(output) = tokio::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .kill_on_drop(true)
            .output()
            .await
        {
            if output.status.success() {
                return alias_key(String::from_utf8_lossy(&output.stdout).trim());
            }
        }
    }
    let _ = settings;
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").map_or_else(|_| String::new(), |name| alias_key(&name));
    #[cfg(not(windows))]
    String::new()
}

fn stuck(note: &str) -> RunOutcome {
    RunOutcome::Stuck { note: note.into() }
}

async fn destination(
    run: &mut AgentRun,
    request: &Request,
    share: bool,
) -> Result<Destination, RunOutcome> {
    let mut choices = destinations(&run.settings);
    if let Some(host) = &request.host {
        let key = alias_key(host);
        let local = matches!(
            key.as_str(),
            "local" | "locally" | "thiscomputer" | "thismachine" | "localhost"
        ) || cfg!(target_os = "macos") && key == "thismac"
            || key == local_key(&run.settings).await;
        choices.retain(|d| {
            if d.remote() {
                alias_key(d.name()) == key
            } else {
                local
            }
        });
        if choices.len() != 1 {
            return Err(stuck(
                "Name this computer or a unique, permitted SSH alias in Machines.",
            ));
        }
    }
    if request.root.is_some() {
        choices.retain(|d| !d.remote());
        if choices.is_empty() {
            return Err(stuck("An explicit local root cannot be used over SSH."));
        }
    }
    if choices.len() > 7 {
        return Err(stuck("Name a destination in the request."));
    }
    let mut labels: Vec<_> = choices
        .iter()
        .map(|d| {
            if d.remote() {
                format!("SSH · {}", d.name())
            } else {
                d.name().to_owned()
            }
        })
        .collect();
    labels.push("Cancel".into());
    let prompt = if request.root.is_some() {
        "Find Git checkouts in the local folder named in your request?"
    } else {
        "Where should I look for Git checkouts and installed agents? SSH scans only standard project folders. No source is sent yet."
    };
    let i = run
        .choose(prompt.into(), labels, share && request.root.is_none())
        .await
        .ok_or(RunOutcome::Cancelled)?;
    if i == choices.len() {
        return Err(RunOutcome::Cancelled);
    }
    Ok(choices.remove(i))
}

fn project_roots(
    request: &Request,
    dest: &Destination,
    settings: &Settings,
) -> Result<Vec<String>, &'static str> {
    if dest.remote() {
        return Ok(Vec::new());
    }
    let roots = request
        .root
        .as_ref()
        .map_or(settings.project_roots.as_slice(), std::slice::from_ref);
    if roots.len() > crate::projects::MAX_ROOTS {
        return Err("Choose fewer project roots.");
    }
    roots
        .iter()
        .map(|p| {
            crate::projects::validate_root(p).map_err(|_| {
                "Choose a local project folder without links, shared drives or parent references."
            })
        })
        .collect()
}

async fn pick(
    run: &mut AgentRun,
    prompt: String,
    available: &[Agent],
    share: bool,
) -> Result<Agent, RunOutcome> {
    let mut choices: Vec<String> = available.iter().map(|a| a.name().into()).collect();
    choices.push("Cancel".into());
    let index = run
        .choose(prompt, choices, share)
        .await
        .ok_or(RunOutcome::Cancelled)?;
    available.get(index).copied().ok_or(RunOutcome::Cancelled)
}

async fn review(
    run: &mut AgentRun,
    request: &Request,
    dest: &Destination,
    repos: &[Checkout],
    available: &[Agent],
    share: bool,
) -> Result<Vec<Option<Agent>>, RunOutcome> {
    let default = match request.agent {
        Some(a) if available.contains(&a) => a,
        Some(a) => {
            pick(
                run,
                format!(
                    "{} isn't available on {}. Which installed agent should I use?",
                    a.name(),
                    dest.name()
                ),
                available,
                share,
            )
            .await?
        }
        None => {
            pick(
                run,
                format!("Choose an installed agent on {}.", dest.name()),
                available,
                share,
            )
            .await?
        }
    };
    let mut decisions = Vec::with_capacity(repos.len());
    while decisions.len() < repos.len() {
        let remaining = &repos[decisions.len()..];
        let mut agent = default;
        loop {
            let all = remaining.len() > 1 && agent == default;
            let mut choices = vec!["Accept".into(), "Decline".into()];
            let mut prompt = format!("{} · {} · {}\n{}\nSend selected tracked source to this agent's provider. Apply checked edits only. No commands, commit or push.",
                dest.name(), remaining[0].name, agent.name(), request.task);
            if all {
                let names = remaining
                    .iter()
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                prompt.push_str(&format!("\nAccept all uses {} for: {names}.", agent.name()));
                choices.push("Accept all".into());
            }
            if available.len() > 1 {
                choices.push("Change agent".into());
            }
            choices.push("Cancel".into());
            let index = run
                .choose(prompt, choices, share)
                .await
                .ok_or(RunOutcome::Cancelled)?;
            match index {
                0 => decisions.push(Some(agent)),
                1 => decisions.push(None),
                2 if all => decisions.resize(repos.len(), Some(agent)),
                i if i == 2 + usize::from(all) && available.len() > 1 => {
                    agent = pick(
                        run,
                        format!("Agent for {} only", remaining[0].name),
                        available,
                        share,
                    )
                    .await?;
                    continue;
                }
                _ => return Err(RunOutcome::Cancelled),
            }
            break;
        }
    }
    Ok(decisions)
}

// Bound overlapping requests too. A checkout cannot have two pending writers.
static BUSY: Mutex<Vec<String>> = Mutex::new(Vec::new());
static RELEASED: tokio::sync::Notify = tokio::sync::Notify::const_new();
struct Slot<'a>(&'a str);

impl<'a> Slot<'a> {
    async fn reserve(id: &'a str, limit: usize) -> Result<Self, &'static str> {
        loop {
            let ready = RELEASED.notified();
            {
                let mut busy = BUSY.lock().unwrap();
                if busy.iter().any(|key| key == id) {
                    return Err("Another task is editing this checkout.");
                }
                if busy.len() < limit {
                    busy.push(id.into());
                    return Ok(Self(id));
                }
            }
            ready.await;
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        BUSY.lock().unwrap().retain(|id| id != self.0);
        RELEASED.notify_waiters();
    }
}

pub(super) async fn run(run: &mut AgentRun) -> RunOutcome {
    match orchestrate(run).await {
        Ok(summary) => run.done(summary),
        Err(outcome) => outcome,
    }
}

async fn orchestrate(run: &mut AgentRun) -> Result<String, RunOutcome> {
    let request = request::parse(&run.transcript)
        .map_err(|text| RunOutcome::Question { text: text.into() })?;
    let policy = Policy::snapshot(&run.settings);
    let share = policy.approval != ApprovalPolicy::Strict;
    if !["python", "python3", "py", "git"]
        .iter()
        .all(|name| allowed(name, &run.settings))
    {
        return Err(stuck(
            "Git or Python is excluded. No checkout was accessed.",
        ));
    }
    let mut available: Vec<_> = AGENTS
        .into_iter()
        .filter(|a| a.permitted(&run.settings))
        .collect();
    if available.is_empty() {
        return Err(stuck("The supported coding agents are excluded."));
    }
    let dest = destination(run, &request, share).await?;
    policy.current().map_err(stuck)?;
    let roots = project_roots(&request, &dest, &run.settings).map_err(stuck)?;
    run.progress("Finding Git checkouts and installed agents");
    let scan = transport::scan(&dest, &roots, &available)
        .await
        .map_err(stuck)?;
    policy.current().map_err(stuck)?;
    let repos = request.select(scan.repos).map_err(stuck)?;
    available.retain(|a| scan.agents.contains_key(a.command()));
    if available.is_empty() {
        return Err(stuck("No permitted Oh My Pi or Claude Code executable found on this computer. Install and sign in there first."));
    }
    let decisions = review(run, &request, &dest, &repos, &available, share).await?;
    let accepted = decisions.iter().flatten().count();
    if accepted == 0 {
        return Err(RunOutcome::Cancelled);
    }
    if accepted > run.config.max_turns as usize {
        return Err(RunOutcome::Limit {
            reason: "Allow at least one turn per accepted repo, or select fewer repos.".into(),
            manage_usage_url: None,
        });
    }
    let budget = (run.config.max_output_tokens / accepted as u64).min(32000);
    let parallel = policy.parallel.clamp(1, 16) as usize;
    if dest.remote() {
        let scopes = repos
            .iter()
            .zip(&decisions)
            .filter_map(|(r, a)| a.map(|a| format!("{} · {}", r.name, a.name())))
            .collect::<Vec<_>>()
            .join("\n");
        let message = format!("Allow one SSH edit on {}?\n{}\n{scopes}\nShare selected tracked source with these agents and apply checked changes. No push or lasting permission.", dest.name(), request.task);
        if run
            .choose(message, vec!["Cancel".into(), "Allow once".into()], false)
            .await
            != Some(1)
        {
            return Err(RunOutcome::Cancelled);
        }
    }
    run.started();
    let mut results = vec![String::new(); repos.len()];
    let mut jobs = Vec::with_capacity(accepted);
    for (i, (repo, decision)) in repos.iter().zip(decisions).enumerate() {
        if let Some(agent) = decision {
            let payload = json!({
                "roots": roots, "agents": [agent], "repo": repo.id,
                "tool": scan.agents[agent.command()], "task": request.task, "budget": budget,
            });
            let (dest, policy) = (&dest, &policy);
            jobs.push(async move {
                let result = match Slot::reserve(&repo.id, parallel).await {
                    Ok(_slot) => transport::edit(dest, payload, policy).await,
                    Err(note) => Err(note),
                };
                (i, repo, agent, result)
            });
        } else {
            results[i] = format!("{} · Declined", repo.name);
        }
    }
    let mut jobs = futures_util::stream::iter(jobs).buffer_unordered(parallel);
    let mut complete = 0;
    let mut failed = false;
    #[cfg(target_os = "macos")]
    let (mut files, mut added, mut removed) = (0, 0, 0);
    run.progress(&format!(
        "Preparing edits for {accepted} repos on {}",
        dest.name()
    ));
    while let Some((i, repo, agent, result)) = jobs.next().await {
        complete += 1;
        let detail = match result {
            Ok(s) => {
                #[cfg(target_os = "macos")]
                {
                    files += s.files;
                    added += s.added;
                    removed += s.removed;
                    run.changes(files, added, removed);
                }
                let noun = if s.files == 1 { "file" } else { "files" };
                format!("{} {noun} · +{} −{}", s.files, s.added, s.removed)
            }
            Err(error) => {
                failed = true;
                error.to_owned()
            }
        };
        results[i] = format!("{} · {} · {detail}", repo.name, agent.name());
        run.progress(&format!("{complete}/{accepted} · {}", results[i]));
    }
    let summary = format!(
        "{} · Working-tree results (tests not run)\n{}",
        dest.name(),
        results.join("\n")
    );
    if failed {
        Err(RunOutcome::Stuck { note: summary })
    } else {
        Ok(summary)
    }
}
