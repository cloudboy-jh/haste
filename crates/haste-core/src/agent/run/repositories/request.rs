//! Parse only the routing envelope. Never let a model guess a checkout or a host.
use super::{Agent, Checkout, MAX_REPOS};
use crate::projects::alias_key;

const EXAMPLE: &str = "Try ‘Use Oh My Pi to update sign-in across repos web and api on this Mac’.";

pub(super) struct Request {
    pub agent: Option<Agent>,
    pub task: String,
    pub host: Option<String>,
    pub root: Option<String>,
    selection: Selection,
}

enum Selection {
    All(Option<usize>),
    Named(Vec<String>),
}

const AGENTS: &[(&str, Agent)] = &[
    ("oh my pi", Agent::Omp),
    ("oh my pie", Agent::Omp),
    ("oh-my-pi", Agent::Omp),
    ("o m p", Agent::Omp),
    ("omp", Agent::Omp),
    ("claude code", Agent::Claude),
    ("claude", Agent::Claude),
];

pub(super) fn matches(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let named = text
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word, "omp" | "claude" | "codex" | "opencode"))
        || text.contains("oh my pi")
        || text.contains("oh-my-pi")
        || text.contains("o m p");
    let repo = text.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(word, "repos" | "repositories" | "checkouts" | "repose")
            || named && matches!(word, "repo" | "repository" | "checkout")
    });
    let across = text.contains(" across ") || text.starts_with("across ");
    (repo
        && (across
            || [
                "use ",
                "ask ",
                "update ",
                "change ",
                "fix ",
                "work ",
                "edit ",
                "add ",
                "refactor ",
                "dispatch ",
                "implement ",
                "run ",
            ]
            .iter()
            .any(|s| text.contains(s))))
        || named
            && (across
                || text.contains(" in ") && (text.contains(" and ") || text.contains(','))
                || (text.starts_with("use ") || text.starts_with("ask ")) && text.contains(" to "))
}

// Only plain spoken objectives can appear in a shared review. In particular,
// don't echo pasted paths, URLs, command lines or credential assignments.
fn objective(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (3..=100).contains(&text.len())
        && text.contains(' ')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " -_.,'’".contains(c))
        && ![
            "password",
            "api key",
            "api_key",
            "secret",
            "token ",
            "bearer ",
            "sk-",
            "ghp_",
            "github_pat_",
            "akia",
            "push",
            "commit",
            "deploy",
            "publish",
        ]
        .iter()
        .any(|word| lower.contains(word))
        && !text.split_whitespace().any(|word| word.len() > 32)
}

fn count(value: &str) -> Option<usize> {
    [
        "one", "two", "three", "four", "five", "six", "seven", "eight",
    ]
    .iter()
    .position(|&n| n == value)
    .map(|n| n + 1)
    .or_else(|| value.parse().ok())
}

fn selection(value: &str) -> Result<Selection, &'static str> {
    let mut words: Vec<_> = value.split_whitespace().collect();
    if matches!(words.first(), Some(&"the" | &"these")) {
        words.remove(0);
    }
    let all = words.first() == Some(&"all");
    if all {
        words.remove(0);
    }
    if all && words.get(1..3) == Some(&["of", "these"]) {
        words.drain(1..3);
    }
    let mut saw_repo = false;
    words.retain(|w| {
        if matches!(
            *w,
            "repo"
                | "repos"
                | "repository"
                | "repositories"
                | "checkout"
                | "checkouts"
                | "repose"
                | "named"
                | "called"
        ) {
            saw_repo = true;
            false
        } else {
            true
        }
    });
    if all || saw_repo && words.len() == 1 && count(words[0]).is_some() {
        return match words.as_slice() {
            [] if saw_repo => Ok(Selection::All(None)),
            [n] if count(n).is_some_and(|n| (1..=MAX_REPOS).contains(&n)) => {
                Ok(Selection::All(count(n)))
            }
            _ => Err("Name one to eight repos or say ‘all three repos’."),
        };
    }
    let list = words.join(" ").replace(", and ", ",").replace(" and ", ",");
    let mut keys = Vec::new();
    for name in list.split(',') {
        let key = alias_key(name.trim());
        if key.is_empty() || keys.contains(&key) || keys.len() == MAX_REPOS {
            return Err("Name each repo once, separated by commas or ‘and’ (up to eight).");
        }
        keys.push(key);
    }
    Ok(Selection::Named(keys))
}

pub(super) fn parse(text: &str) -> Result<Request, &'static str> {
    if text.len() > 1536 || text.chars().any(char::is_control) {
        return Err(EXAMPLE);
    }
    let text = text.trim().trim_end_matches(['.', '?', '!']).trim();
    // ASCII case folding preserves byte offsets into the original, including paths.
    let lower = text.to_ascii_lowercase();
    let mut line = lower.strip_prefix("please ").unwrap_or(&lower);
    let mut agent = None;
    if let Some(rest) = line
        .strip_prefix("use ")
        .or_else(|| line.strip_prefix("ask "))
    {
        let (a, body) = rest.split_once(" to ").ok_or(EXAMPLE)?;
        agent = Some(AGENTS.iter().find(|(alias, _)| *alias == a).ok_or("Choose Oh My Pi or Claude Code. Other agents can't be restricted to tool-free work here.")?.1);
        line = body;
    }
    let (task, scope) = line
        .split_once(" across ")
        .or_else(|| line.rsplit_once(" in "))
        .ok_or(EXAMPLE)?;
    let scope_start = text.len() - scope.len();
    if !objective(task) {
        return Err(
            "Give a short code change without secrets, paths, commits, pushes or deployments.",
        );
    }
    let (scope, host) = match scope.rsplit_once(" on ") {
        Some((repos, host)) if !alias_key(host).is_empty() => {
            (repos.trim_end_matches(" here"), Some(host.to_owned()))
        }
        Some(_) => return Err("Name this computer or one saved SSH alias."),
        None => (scope, None),
    };
    let (repos, root) = match scope.split_once(" under ") {
        None => (scope, None),
        Some((repos, root)) => {
            let end = scope_start + scope.len();
            let raw = text[end - root.len()..end].trim().trim_matches('"');
            let path = std::path::Path::new(raw);
            if !path.is_absolute()
                || path
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return Err("Use an absolute local checkout root without parent references.");
            }
            (repos, Some(raw.to_owned()))
        }
    };
    let start = lower.len() - line.len();
    Ok(Request {
        agent,
        task: text[start..start + task.len()].to_owned(),
        host,
        root,
        selection: selection(repos)?,
    })
}

impl Request {
    pub fn select(&self, mut repos: Vec<Checkout>) -> Result<Vec<Checkout>, &'static str> {
        if repos.is_empty() {
            return Err(
                "No Git checkouts found. Choose a local project root or check the destination.",
            );
        }
        repos.sort_by_cached_key(|r| alias_key(&r.name));
        if repos
            .windows(2)
            .any(|pair| alias_key(&pair[0].name) == alias_key(&pair[1].name))
        {
            return Err("Multiple checkouts share a spoken name. Choose a narrower project root.");
        }
        match &self.selection {
            Selection::All(Some(n)) if *n != repos.len() => Err(
                "The repo count doesn't match. Name the repos or choose a narrower project root.",
            ),
            Selection::All(_) if repos.len() > MAX_REPOS => {
                Err("Choose up to eight checkouts by name.")
            }
            Selection::All(_) => Ok(repos),
            Selection::Named(keys) => keys
                .iter()
                .map(|key| {
                    let index = repos
                        .iter()
                        .position(|r| alias_key(&r.name) == *key)
                        .ok_or(
                            "A requested checkout wasn't found. Check its name and project root.",
                        )?;
                    Ok(repos.remove(index))
                })
                .collect(),
        }
    }
}
