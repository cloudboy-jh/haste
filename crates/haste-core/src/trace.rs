//! One text-free receipt per request. Only closed vocabularies and sanitized
//! attempt counters cross the diagnostics boundary, never plans or tool data.
use crate::brain::{Command, Direct, Plan, Report as Reading};
use crate::storage::{
    events::{self, Report},
    now_unix_ms, HistoryEntry,
};
use crate::timing::Summary;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, time::Instant};

macro_rules! labels {
    ($name:ident { $first:ident => $default:expr, $($variant:ident => $text:expr),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { #[default] $first, $($variant),+ }
        impl std::str::FromStr for $name {
            type Err = serde::de::value::Error;
            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::deserialize(serde::de::value::StrDeserializer::new(&value.replace('-', "_")))
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self { Self::$first => $default, $(Self::$variant => $text),+ })
            }
        }
    };
}

labels!(Source {
    Desktop => "Desktop", Shortcut => "Shortcut", Pill => "Pill", Phone => "iPhone",
    Home => "Home", Companion => "Companion", Activity => "Activity", Discover => "Discover"
});
labels!(Device { Desktop => "Desktop", Iphone => "iPhone" });
labels!(Platform { Windows => "Windows", Macos => "macOS", Linux => "Linux", Ios => "iOS" });
labels!(Surface {
    Unknown => "Unknown", Shortcut => "Shortcut", MercuryPill => "Mercury pill", Home => "Home",
    Companion => "Companion", Activity => "Activity", Discover => "Discover"
});
labels!(Activation {
    Unknown => "Unknown", Hold => "Hold", Tap => "Tap", DoubleTap => "Double tap",
    Toggle => "Tap to talk", Click => "Click", Submit => "Submit", Press => "Press"
});
labels!(Input { Unknown => "Unknown", Voice => "Voice", Text => "Text", Preset => "Example", Paste => "Paste last" });

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Origin {
    pub device: Device,
    pub platform: Platform,
    pub surface: Surface,
    pub activation: Activation,
    pub input: Input,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    pub device: Device,
    pub platform: Platform,
}

impl Destination {
    pub fn local() -> Self {
        let platform = if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Macos
        } else {
            Platform::Linux
        };
        Self {
            device: Device::Desktop,
            platform,
        }
    }
}

impl fmt::Display for Destination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} · {}", self.platform, self.device)
    }
}

impl Source {
    pub fn origin(self, activation: Activation, input: Input) -> Origin {
        let Destination { device, platform } = if self == Self::Phone {
            Destination {
                device: Device::Iphone,
                platform: Platform::Ios,
            }
        } else {
            Destination::local()
        };
        let surface = match self {
            Self::Desktop | Self::Phone => Surface::Unknown,
            Self::Shortcut => Surface::Shortcut,
            Self::Pill => Surface::MercuryPill,
            Self::Home => Surface::Home,
            Self::Companion => Surface::Companion,
            Self::Activity => Surface::Activity,
            Self::Discover => Surface::Discover,
        };
        Origin {
            device,
            platform,
            surface,
            activation,
            input,
        }
    }
}
labels!(Mode { Command => "Command", Auto => "Talk", WakeWord => "Talk with wake word", Reply => "Task reply", Dictate => "Dictate" });
labels!(Route {
    Capture => "Voice capture", Native => "Native command", Direct => "Direct control",
    Clarify => "Clarification", Agent => "Agent planner", Workflow => "Guided workflow",
    Dictation => "Dictation", Conversation => "Local answer", Question => "Provider question",
    Reply => "Task reply", Website => "Website chat"
});
labels!(Status {
    Completed => "Completed", Cancelled => "Cancelled", Failed => "Failed", Silent => "No speech",
    Blocked => "Blocked", Clarification => "Needs clarification", Limit => "Limit reached",
    Unplaced => "Not inserted", Microphone => "Microphone unavailable", Recognition => "Recognition failed",
    Access => "Access denied", Field => "Field unavailable", Busy => "Task limit", Stale => "Target changed"
});
labels!(Verification {
    NotApplicable => "Not applicable", Read => "Reading returned", Inserted => "Text inserted",
    Unconfirmed => "Not independently verified", NotRun => "Not executed", Partial => "Partially completed"
});
labels!(Intent {
    Action => "Desktop action", Uptime => if cfg!(windows) { "System uptime (GetTickCount64)" } else { "System uptime" },
    Cpu => if cfg!(windows) { "CPU usage (GetSystemTimes)" } else { "CPU usage" },
    Memory => if cfg!(windows) { "Memory (GlobalMemoryStatusEx)" } else { "Memory" },
    Storage => if cfg!(windows) { "Storage (GetDiskFreeSpaceExW)" } else { "Storage" },
    Network => if cfg!(windows) { "Network (GetNetworkConnectivityHint)" } else { "Network" },
    Apps => "List applications", Displays => "List displays", Playing => "Now playing", Battery => "Battery level",
    Window => "Arrange window", Playback => "Media control", Settings => "Open settings", Launch => "Open application",
    Browser => "Browser control", Repositories => "Repository pages", Clipboard => "Clipboard action",
    Insert => "Insert text", Account => "Account access", Install => "Software installation", Project => "Repository workflow"
});

impl Intent {
    pub(crate) fn from_report(about: Reading) -> Self {
        match about {
            Reading::Apps => Self::Apps,
            Reading::Displays => Self::Displays,
            Reading::Playing => Self::Playing,
            Reading::Uptime => Self::Uptime,
            Reading::Cpu => Self::Cpu,
            Reading::Memory => Self::Memory,
            Reading::Storage => Self::Storage,
            Reading::Network => Self::Network,
            Reading::Battery => Self::Battery,
        }
    }

    fn from_step(step: &Direct) -> Self {
        match step {
            Direct::Local(Command::Report(about)) => Self::from_report(*about),
            Direct::Local(Command::Arrange { .. }) => Self::Window,
            Direct::Local(Command::Playback(..)) => Self::Playback,
            Direct::Local(Command::Settings(_)) => Self::Settings,
            Direct::Launch(_) | Direct::Action("launch_app", _) => Self::Launch,
            Direct::Navigate(_) | Direct::Localhost | Direct::Action("browser_tabs", _) => {
                Self::Browser
            }
            Direct::Action("clipboard_read" | "clipboard_write", _) => Self::Clipboard,
            Direct::Action(_, _) => Self::Action,
        }
    }

    fn reading(self) -> bool {
        matches!(
            self,
            Self::Apps
                | Self::Displays
                | Self::Playing
                | Self::Uptime
                | Self::Cpu
                | Self::Memory
                | Self::Storage
                | Self::Network
                | Self::Battery
        )
    }
}

/// All timestamps are millisecond offsets from capture or request start.
/// Missing stages are not zero-duration samples.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Timings {
    pub mic_ready_ms: Option<f64>,
    pub first_audio_ms: Option<f64>,
    pub speech_detected_ms: Option<f64>,
    pub first_partial_ms: Option<f64>,
    pub released_ms: Option<f64>,
    pub final_text_ms: Option<f64>,
    pub routed_ms: Option<f64>,
    pub first_action_ms: Option<f64>,
    pub inserted_ms: Option<f64>,
    pub total_ms: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Trace {
    pub id: String,
    pub at_ms: u64,
    pub source: Source,
    // Old "pill" rows included Home. Never infer their surface from source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
    #[serde(default)]
    pub retries: u8,
    pub mode: Mode,
    pub route: Route,
    pub status: Status,
    pub intents: Vec<Intent>,
    pub verification: Verification,
    pub warm: Option<bool>,
    pub timing: Timings,
    pub report: Report,
    pub provider_calls: u32,
    pub provider_cost: Option<f64>,
}

impl Trace {
    pub fn origin_label(&self) -> String {
        let Some(o) = self.origin else {
            return format!("{} (legacy)", self.source);
        };
        use std::fmt::Write;
        let mut label = String::with_capacity(48);
        write!(label, "{}", o.platform).unwrap();
        if o.surface != Surface::Unknown {
            write!(label, " · {}", o.surface).unwrap();
        }
        if o.activation != Activation::Unknown {
            write!(label, " · {}", o.activation).unwrap();
        }
        if o.input != Input::Unknown {
            write!(label, " · {}", o.input).unwrap();
        }
        label
    }

    pub fn failed(&self) -> bool {
        !matches!(
            self.status,
            Status::Completed | Status::Silent | Status::Cancelled | Status::Clarification
        )
    }

    pub fn agent_calls(&self) -> u32 {
        if self.route == Route::Agent {
            self.provider_calls
        } else {
            0
        }
    }

    pub fn metrics(&self) -> impl Iterator<Item = (&'static str, f64)> {
        let t = &self.timing;
        let delta = |from: Option<f64>, to: Option<f64>| {
            to.zip(from)
                .and_then(|(end, start)| (end >= start).then_some(end - start))
        };
        [
            ("Press to mic ready", t.mic_ready_ms),
            ("Press to first audio", t.first_audio_ms),
            ("Press to speech detection", t.speech_detected_ms),
            ("Press to first word", t.first_partial_ms),
            (
                "Speech detection to first word",
                delta(t.speech_detected_ms, t.first_partial_ms),
            ),
            ("Press to release", t.released_ms),
            ("Release to text", delta(t.released_ms, t.final_text_ms)),
            ("Text to route", delta(t.final_text_ms, t.routed_ms)),
            (
                "Release to first action",
                delta(t.released_ms, t.first_action_ms),
            ),
            ("Release to insert", delta(t.released_ms, t.inserted_ms)),
            (
                "Release to completion",
                delta(
                    t.released_ms,
                    (self.status == Status::Completed).then_some(t.total_ms),
                ),
            ),
            (
                "Request to first action",
                if t.released_ms.is_none() {
                    t.first_action_ms
                } else {
                    None
                },
            ),
            ("Total", Some(t.total_ms)),
        ]
        .into_iter()
        .filter_map(|(label, ms)| ms.map(|ms| (label, ms)))
    }

    pub(crate) fn plan(&mut self, plan: &Plan) {
        self.route = Route::Native;
        match plan {
            Plan::Steps(steps) => {
                self.intents.extend(steps.iter().map(Intent::from_step));
                if self
                    .intents
                    .iter()
                    .any(|i| matches!(i, Intent::Action | Intent::Browser))
                {
                    self.route = Route::Direct;
                }
            }
            Plan::Apps(names) => self.intents.resize(names.len(), Intent::Launch),
            Plan::Repositories { .. } => {
                self.route = Route::Direct;
                self.intents.push(Intent::Repositories);
            }
        }
    }

    pub(crate) fn evidence(&self, status: Status) -> Verification {
        let steps = &self.report.attempts;
        if self.timing.first_action_ms.is_none() && steps.is_empty() {
            return Verification::NotRun;
        }
        let completed = steps
            .iter()
            .filter(|a| a.requested > 0 && a.completed == a.requested && a.code == "ok")
            .count();
        if status != Status::Completed && steps.iter().any(|a| a.completed > 0) {
            Verification::Partial
        } else if status == Status::Completed
            && !self.intents.is_empty()
            && self.intents.iter().all(|i| i.reading())
            && completed == self.intents.len()
            && completed == steps.len()
        {
            Verification::Read
        } else {
            // A successful dispatch (e.g. a player accepting Pause) isn't a read-back.
            Verification::Unconfirmed
        }
    }
}

pub(crate) struct Request {
    pub started: Instant,
    pub trace: Box<Trace>,
}

impl Request {
    pub fn new(started: Instant, source: Source) -> Self {
        Self {
            started,
            trace: Box::new(Trace {
                id: HistoryEntry::new_id(),
                source,
                origin: Some(source.origin(Activation::Unknown, Input::Unknown)),
                destination: Some(Destination::local()),
                ..Default::default()
            }),
        }
    }

    pub fn with_input(mut self, activation: Activation, input: Input) -> Self {
        self.trace.origin = Some(self.trace.source.origin(activation, input));
        self
    }

    pub fn follow_up(source: Source) -> Self {
        let mut request = Self::new(Instant::now(), source).with_input(
            Activation::Submit,
            if source == Source::Phone {
                Input::Unknown
            } else {
                Input::Text
            },
        );
        if source == Source::Phone {
            request.trace.origin.as_mut().unwrap().surface = Surface::Activity;
        }
        request.trace.mode = Mode::Reply;
        request.route(Route::Reply);
        request
    }

    pub fn offset(&self, at: Instant) -> f64 {
        at.saturating_duration_since(self.started).as_secs_f64() * 1000.0
    }

    pub fn route(&mut self, route: Route) {
        self.trace.route = route;
        self.trace.timing.routed_ms = Some(self.offset(Instant::now()));
    }

    pub fn complete(mut self, status: Status, verification: Verification) -> Box<Trace> {
        self.trace.timing.total_ms = self.offset(Instant::now());
        self.trace.at_ms = now_unix_ms();
        self.trace.status = status;
        self.trace.verification = verification;
        let report = &self.trace.report;
        self.trace.provider_calls = report.model_calls.saturating_sub(report.local_calls);
        self.trace.provider_cost = if self.trace.provider_calls == 0 {
            Some(0.0)
        } else {
            report.cost
        };
        self.trace
    }

    pub fn finish(self, status: Status, verification: Verification) {
        let trace = self.complete(status, verification);
        if let Err(error) = events::save_trace(trace) {
            eprintln!("Haste: could not save request diagnostics: {error}");
        }
    }
}

/// Retained local diagnostics, newest completed request first.
pub fn list() -> crate::error::Result<Vec<Trace>> {
    events::traces()
}

/// Retained timings, partitioned by cold, warm and non-voice requests.
pub fn stats(traces: &[Trace]) -> Vec<Summary> {
    let mut groups = BTreeMap::<_, Vec<f64>>::new();
    for trace in traces {
        for (label, ms) in trace.metrics() {
            groups.entry((label, trace.warm)).or_default().push(ms);
        }
    }
    groups
        .into_iter()
        .map(|((label, warm), samples)| {
            let suffix = match warm {
                Some(true) => " (warm)",
                Some(false) => " (cold)",
                None => " (no mic timing)",
            };
            crate::timing::distribution(format!("{label}{suffix}"), samples)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_latency_starts_at_release_and_missing_stages_do_not_count() {
        let mut request = Request::new(Instant::now(), Source::Shortcut);
        request.trace.warm = Some(true);
        request.trace.timing = Timings {
            first_partial_ms: Some(900.0),
            speech_detected_ms: Some(655.0),
            released_ms: Some(1840.0),
            final_text_ms: Some(1904.5),
            inserted_ms: Some(1944.0),
            ..Default::default()
        };
        request.trace.report.start_local_call();
        let receipt = request.complete(Status::Completed, Verification::Inserted);
        assert_eq!(
            (receipt.provider_calls, receipt.provider_cost),
            (0, Some(0.0))
        );
        let mut silent = Trace {
            warm: Some(true),
            ..Default::default()
        };
        silent.timing.speech_detected_ms = Some(700.0);
        let rows = stats(&[*receipt, silent]);
        let metric = |key: &str| rows.iter().find(|row| row.label.starts_with(key)).unwrap();
        assert_eq!(metric("Release to insert").count, 1);
        assert_eq!(metric("Release to insert").median_ms, 104.0);
        assert_eq!(metric("Release to text").median_ms, 64.5);
        assert_eq!(metric("Speech detection to first word").median_ms, 245.0);
    }

    #[test]
    fn phone_input_runs_on_the_local_desktop() {
        let request = Request::new(Instant::now(), Source::Phone)
            .with_input(Activation::Submit, Input::Voice);
        let row = serde_json::to_value(&request.trace).unwrap();
        assert_eq!(row["origin"]["platform"], "ios");
        assert_eq!(row["destination"]["device"], "desktop");
        assert_eq!(row["destination"]["platform"], std::env::consts::OS);
    }

    #[test]
    fn old_pill_rows_have_no_inferred_origin_and_do_not_contaminate_completion_times() {
        let mut trace = Trace {
            source: Source::Pill,
            ..Default::default()
        };
        trace.timing.released_ms = Some(100.0);
        trace.timing.total_ms = 134.0;
        let old: Trace = serde_json::from_value(serde_json::to_value(&trace).unwrap()).unwrap();
        assert_eq!(old.origin_label(), "Pill (legacy)");
        assert_eq!(old.destination, None);
        trace.status = Status::Failed;
        trace.timing.total_ms = 500.0;
        let rows = stats(&[old, trace]);
        let row = rows
            .iter()
            .find(|row| row.label.starts_with("Release to completion"))
            .unwrap();
        assert_eq!((row.count, row.median_ms), (1, 34.0));
    }

    #[test]
    fn failed_provider_requests_still_count_even_without_usage() {
        let mut request = Request::new(Instant::now(), Source::Desktop);
        request.route(Route::Agent);
        request.trace.report.start_call();
        let trace = request.complete(Status::Failed, Verification::Unconfirmed);
        assert_eq!(
            (
                trace.agent_calls(),
                trace.provider_calls,
                trace.provider_cost
            ),
            (1, 1, None)
        );
    }
}
