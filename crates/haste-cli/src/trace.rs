use clap::{Args, Subcommand, ValueEnum};
use haste_core::error::{Error, Result};
use haste_core::trace::{self, Activation, Input, Mode, Route, Source, Status, Trace};
use serde_json::json;
use std::io::{self, Write};

#[derive(Subcommand)]
pub(super) enum Action {
    /// List retained requests, newest first
    List(Filters),
    /// Inspect the most recent request
    Last,
    /// Inspect a request by its exact ID from `haste trace list`
    Show { id: String },
    /// Summarize outcomes, model use and measured latencies
    Stats {
        #[command(flatten)]
        filters: Filters,
        /// Split by source, including platform, activation and input
        #[arg(long, value_enum)]
        group_by: Option<GroupBy>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum GroupBy {
    Source,
}

#[derive(Clone, Copy, ValueEnum)]
enum RequestMode {
    Command,
    Dictation,
    Reply,
}

#[derive(Args, Default)]
pub(super) struct Filters {
    /// Starting surface: home, pill, shortcut, discover, companion, activity, phone or desktop
    #[arg(long)]
    source: Option<Source>,
    /// Starting gesture, e.g. hold, double-tap, toggle, click or submit
    #[arg(long)]
    activation: Option<Activation>,
    /// Input type, e.g. voice, text, preset or paste
    #[arg(long)]
    input: Option<Input>,
    /// Filter by command, dictation or task reply, including earlier automatic recordings
    #[arg(long, value_enum)]
    mode: Option<RequestMode>,
    /// Execution route, e.g. native, agent or dictation
    #[arg(long)]
    route: Option<Route>,
    /// Exclude successes, cancellations, silence and clarification prompts
    #[arg(long)]
    failed: bool,
}

impl Filters {
    fn matches(&self, t: &Trace) -> bool {
        self.source
            .is_none_or(|s| t.source == s && (s != Source::Pill || t.origin.is_some()))
            && self
                .activation
                .is_none_or(|a| t.origin.is_some_and(|o| o.activation == a))
            && self
                .input
                .is_none_or(|i| t.origin.is_some_and(|o| o.input == i))
            && self.mode.is_none_or(|mode| match mode {
                RequestMode::Dictation => t.route == Route::Dictation || t.mode == Mode::Dictate,
                RequestMode::Reply => t.route == Route::Reply || t.mode == Mode::Reply,
                RequestMode::Command => {
                    !matches!(t.route, Route::Dictation | Route::Reply)
                        && !matches!(t.mode, Mode::Dictate | Mode::Reply)
                        && (t.route != Route::Capture || t.mode == Mode::Command)
                }
            })
            && self.route.is_none_or(|r| t.route == r)
            && (!self.failed || t.failed())
    }
}

pub(super) fn run(json: bool, action: Action) -> Result<()> {
    let traces = trace::list()?;
    render(&mut io::stdout().lock(), json, action, traces).map_err(|e| Error::new(e.to_string()))
}

fn render(
    out: &mut impl Write,
    json: bool,
    action: Action,
    mut traces: Vec<Trace>,
) -> io::Result<()> {
    if let Action::List(filters) | Action::Stats { filters, .. } = &action {
        traces.retain(|t| filters.matches(t));
    }
    let selected = match action {
        Action::List(_) if json => {
            serde_json::to_writer(&mut *out, &traces)?;
            return writeln!(out);
        }
        Action::List(_) => {
            if traces.is_empty() {
                return writeln!(out, "No retained traces.");
            }
            for t in traces {
                writeln!(
                    out,
                    "{}  {}  {} · {} · {} · {} · {:.2} ms",
                    t.id,
                    t.at_ms,
                    t.origin_label(),
                    t.mode,
                    t.route,
                    t.status,
                    t.timing.total_ms
                )?;
            }
            return Ok(());
        }
        Action::Stats { group_by: None, .. } => return stats(out, json, &traces, false),
        Action::Stats {
            group_by: Some(GroupBy::Source),
            ..
        } => {
            if traces.is_empty() && !json {
                return writeln!(out, "No retained traces.");
            }
            let key = |t: &Trace| (t.source, t.origin);
            traces.sort_unstable_by_key(key);
            if json {
                write!(out, "[")?;
            }
            for (i, group) in traces.chunk_by(|a, b| key(a) == key(b)).enumerate() {
                if i != 0 {
                    write!(out, "{}", if json { "," } else { "\n" })?;
                }
                stats(out, json, group, true)?;
            }
            if json {
                writeln!(out, "]")?;
            }
            return Ok(());
        }
        Action::Last => traces.first(),
        Action::Show { id } => {
            let found = traces.iter().find(|t| t.id == id);
            if found.is_none() {
                if json {
                    writeln!(out, "null")?;
                }
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "Trace not found. Use `haste trace list` for retained IDs.",
                ));
            }
            found
        }
    };
    if json {
        serde_json::to_writer(&mut *out, &selected)?;
        writeln!(out)
    } else if let Some(t) = selected {
        details(out, t)
    } else {
        writeln!(out, "No retained traces.")
    }
}

fn details(out: &mut impl Write, t: &Trace) -> io::Result<()> {
    writeln!(out, "{} · {} (Unix ms) · {}", t.id, t.at_ms, t.status)?;
    writeln!(out, "{} · {} · {}", t.origin_label(), t.mode, t.route)?;
    if let Some(destination) = t.destination {
        writeln!(out, "Destination: {destination}")?;
    }
    if t.retries > 0 {
        writeln!(out, "Retries: {}", t.retries)?;
    }
    for intent in &t.intents {
        writeln!(out, "Intent: {intent}")?;
    }
    writeln!(out, "Verification: {}", t.verification)?;
    if let Some(warm) = t.warm {
        writeln!(out, "Voice: {}", if warm { "warm" } else { "cold" })?;
    }
    for (label, ms) in t.metrics() {
        writeln!(out, "  {label}: {ms:.2} ms")?;
    }
    for (i, a) in t.report.attempts.iter().enumerate() {
        writeln!(
            out,
            "Attempt {}: {} via {} · {}/{} · {} · {} ms",
            i + 1,
            a.action,
            a.strategy,
            a.completed,
            a.requested,
            a.code,
            a.ms
        )?;
    }
    let r = &t.report;
    writeln!(
        out,
        "Model calls: {} · local: {} · provider: {} · agent: {}",
        r.model_calls,
        r.local_calls,
        t.provider_calls,
        t.agent_calls()
    )?;
    if r.model_calls > 0 {
        writeln!(
            out,
            "Tokens: {} in · {} out",
            r.input_tokens, r.output_tokens
        )?;
    }
    cost(out, t.provider_cost)
}

fn cost(out: &mut impl Write, amount: Option<f64>) -> io::Result<()> {
    match amount {
        Some(n) => writeln!(out, "Provider cost: ${n:.6}"),
        None => writeln!(out, "Provider cost: unknown"),
    }
}

fn stats(out: &mut impl Write, json: bool, traces: &[Trace], grouped: bool) -> io::Result<()> {
    let mut failures = 0usize;
    let mut statuses = Vec::<(Status, usize)>::new();
    let mut attempts = 0;
    let mut model_calls = 0;
    let mut local_calls = 0;
    let mut provider_calls = 0;
    let mut agent_calls = 0;
    let mut provider_cost = Some(0.0);
    for t in traces {
        if let Some((_, count)) = statuses.iter_mut().find(|(status, _)| *status == t.status) {
            *count += 1;
        } else {
            statuses.push((t.status, 1));
        }
        failures += usize::from(t.failed());
        attempts += t.report.attempts.len();
        model_calls += u64::from(t.report.model_calls);
        local_calls += u64::from(t.report.local_calls);
        provider_calls += u64::from(t.provider_calls);
        agent_calls += u64::from(t.agent_calls());
        provider_cost = provider_cost
            .zip(t.provider_cost)
            .map(|(sum, cost)| sum + cost)
            .filter(|sum| sum.is_finite());
    }
    let metrics = trace::stats(traces);
    let failure_rate = (!traces.is_empty()).then(|| failures as f64 / traces.len() as f64);
    if json {
        let statuses = statuses
            .iter()
            .map(|(status, count)| json!({"status": status, "count": count}))
            .collect::<Vec<_>>();
        let mut summary = json!({
            "count": traces.len(),
            "failures": failures,
            "failure_rate": failure_rate,
            "statuses": statuses,
            "attempts": attempts,
            "model_calls": model_calls,
            "local_calls": local_calls,
            "provider_calls": provider_calls,
            "agent_calls": agent_calls,
            "provider_cost": provider_cost,
            "metrics": metrics,
        });
        if grouped {
            summary["source"] = json!(traces[0].source);
            summary["origin"] = json!(traces[0].origin);
            return write!(out, "{summary}");
        }
        return writeln!(out, "{summary}");
    }
    if traces.is_empty() {
        return writeln!(out, "No retained traces.");
    }
    if grouped {
        writeln!(out, "{}", traces[0].origin_label())?;
    }
    writeln!(
        out,
        "Requests: {} · failures: {failures} ({:.1}%) · attempts: {attempts}",
        traces.len(),
        failure_rate.unwrap() * 100.0
    )?;
    for (status, count) in statuses {
        writeln!(out, "  {status}: {count}")?;
    }
    writeln!(out, "Model calls: {model_calls} · local: {local_calls} · provider: {provider_calls} · agent: {agent_calls}")?;
    cost(out, provider_cost)?;
    for row in metrics {
        writeln!(
            out,
            "{} (n={}): median {:.2} ms · p95 {:.2} ms",
            row.label, row.count, row.median_ms, row.p95_ms
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn as_json(action: Action, traces: &[Trace]) -> Value {
        let mut out = Vec::new();
        render(&mut out, true, action, traces.to_vec()).unwrap();
        serde_json::from_slice(&out).unwrap()
    }

    fn summary() -> Action {
        Action::Stats {
            filters: Filters::default(),
            group_by: None,
        }
    }

    #[test]
    fn grouping_keeps_legacy_pill_separate_and_filters_resolved_talk() {
        #[derive(clap::Parser)]
        struct Cli {
            #[command(subcommand)]
            action: Action,
        }
        use clap::Parser;
        let row = |source: Source, activation, route, status| Trace {
            source,
            origin: Some(source.origin(activation, Input::Voice)),
            mode: Mode::Auto,
            route,
            status,
            ..Default::default()
        };
        let rows = [
            Trace {
                source: Source::Pill,
                mode: Mode::Command,
                route: Route::Native,
                ..Default::default()
            },
            row(
                Source::Home,
                Activation::Click,
                Route::Native,
                Status::Completed,
            ),
            row(
                Source::Pill,
                Activation::Click,
                Route::Native,
                Status::Completed,
            ),
            row(
                Source::Shortcut,
                Activation::Hold,
                Route::Dictation,
                Status::Unplaced,
            ),
            row(
                Source::Shortcut,
                Activation::Hold,
                Route::Capture,
                Status::Silent,
            ),
            row(
                Source::Shortcut,
                Activation::DoubleTap,
                Route::Native,
                Status::Completed,
            ),
        ];
        let run = |args: &str| as_json(Cli::parse_from(args.split_whitespace()).action, &rows);
        let groups = run("trace stats --group-by source");
        let groups = groups.as_array().unwrap();
        assert_eq!(groups.len(), 5);
        let hold = groups
            .iter()
            .find(|g| g["origin"]["activation"] == "hold")
            .unwrap();
        assert_eq!(hold["failure_rate"], 0.5);
        assert_eq!(run("trace stats --source pill")["count"], 1);
        assert_eq!(run("trace stats --source home")["count"], 1);
        assert_eq!(
            run("trace stats --source shortcut --activation double-tap --route native")["count"],
            1
        );
        assert_eq!(run("trace stats --mode dictation")["count"], 1);
        // The legacy uptime command is still valid for mode and route queries.
        assert_eq!(run("trace stats --mode command")["count"], 4);
        assert_eq!(run("trace stats --route native")["count"], 4);
        let failed = run("trace list --failed");
        assert_eq!(failed.as_array().unwrap().len(), 1);
        assert_eq!(failed[0]["status"], "unplaced");
    }

    #[test]
    fn empty_and_missing_are_distinct_and_do_not_echo_input() {
        assert_eq!(as_json(Action::List(Filters::default()), &[]), json!([]));
        assert_eq!(as_json(Action::Last, &[]), Value::Null);
        let stats = as_json(summary(), &[]);
        assert_eq!(stats["count"], 0);
        assert_eq!(stats["metrics"], json!([]));
        let mut out = Vec::new();
        let action = Action::Show {
            id: "private text".into(),
        };
        let error = render(&mut out, true, action, Vec::new()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(out, b"null\n");
        assert!(!error.to_string().contains("private text"));
    }

    #[test]
    fn exact_lookup_and_unknown_provider_cost_across_requests() {
        let mut newest = Trace {
            id: "1234".into(),
            status: Status::Completed,
            provider_cost: Some(0.0),
            ..Trace::default()
        };
        newest.report.start_local_call();
        let mut older = Trace {
            id: "123".into(),
            status: Status::Failed,
            provider_calls: 1,
            provider_cost: None,
            ..Trace::default()
        };
        older.report.start_call();
        let traces = [newest, older];
        assert_eq!(as_json(Action::Last, &traces)["id"], "1234");
        assert_eq!(
            as_json(Action::Show { id: "123".into() }, &traces)["id"],
            "123"
        );
        let stats = as_json(summary(), &traces);
        assert_eq!(stats["model_calls"], 2);
        assert_eq!(stats["local_calls"], 1);
        assert_eq!(stats["provider_calls"], 1);
        assert_eq!(stats["provider_cost"], Value::Null);
    }
}
