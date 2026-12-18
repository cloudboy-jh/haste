//! Bounded, process-local latency samples. No audio, text, window identifiers
//! or timestamps leave the process. Aggregate only when diagnostics are opened.
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CAPACITY: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Metric {
    Listening,
    Activation,
    CommandRouting,
    SmartRouting,
    DictationRouting,
    FirstWord,
    Recognition,
    FirstAction,
    Insertion,
    ThreeTabs,
}

#[derive(Serialize)]
pub struct Summary {
    pub label: String,
    pub count: usize,
    pub median_ms: f64,
    pub p95_ms: f64,
}

struct Timings {
    enabled: bool,
    listening: Option<(Instant, bool)>,
    samples: BTreeMap<(Metric, bool), VecDeque<Duration>>,
}

static TIMINGS: Mutex<Timings> = Mutex::new(Timings {
    enabled: false,
    listening: None,
    samples: BTreeMap::new(),
});

pub fn enable(enabled: bool) {
    let mut t = TIMINGS.lock().unwrap();
    t.enabled = enabled;
    if !enabled {
        t.listening = None;
        t.samples.clear();
    }
}

pub(crate) fn clear() {
    let mut t = TIMINGS.lock().unwrap();
    t.samples.clear();
    t.listening = None;
}

pub(crate) fn listening_started(press: Instant, warm: bool) {
    let mut t = TIMINGS.lock().unwrap();
    t.listening = t.enabled.then_some((press, warm));
}

pub fn listening_drawn() {
    let mut t = TIMINGS.lock().unwrap();
    if let Some((press, warm)) = t.listening.take() {
        t.push(Metric::Listening, press.elapsed(), warm);
    }
}

pub(crate) fn record_voice(metric: Metric, elapsed: Duration, warm: bool) {
    TIMINGS.lock().unwrap().push(metric, elapsed, warm);
}

pub(crate) fn record(metric: Metric, elapsed: Duration) {
    // Browser timings cover operations on an already authorized connection.
    record_voice(metric, elapsed, true);
}

impl Timings {
    fn push(&mut self, metric: Metric, elapsed: Duration, warm: bool) {
        if !self.enabled {
            return;
        }
        let samples = self.samples.entry((metric, warm)).or_default();
        if samples.len() == CAPACITY {
            samples.pop_front();
        }
        samples.push_back(elapsed);
    }
}

pub fn summary() -> Vec<Summary> {
    let t = TIMINGS.lock().unwrap();
    t.samples
        .iter()
        .map(|(&(metric, warm), samples)| {
            let name = match metric {
                Metric::Listening => "Press to pill",
                Metric::Activation => "Press to mic ready",
                Metric::CommandRouting => "Command routing",
                Metric::SmartRouting => "Smart routing",
                Metric::DictationRouting => "Dictation routing",
                Metric::FirstWord => "Press to first word",
                Metric::Recognition => "Release to text",
                Metric::FirstAction => "Release to first action",
                Metric::Insertion => "Release to insert",
                Metric::ThreeTabs => "Three Brave tabs",
            };
            let mode = if warm { "warm" } else { "cold" };
            summarize(format!("{name} ({mode})"), samples)
        })
        .collect()
}

fn summarize(label: String, samples: &VecDeque<Duration>) -> Summary {
    let mut ms: Vec<_> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    ms.sort_unstable_by(f64::total_cmp);
    let count = ms.len();
    Summary {
        label,
        count,
        median_ms: (ms[(count - 1) / 2] + ms[count / 2]) / 2.0,
        p95_ms: ms[(count * 95).div_ceil(100) - 1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_nearest_rank_tail_without_mixing_cold_and_warm() {
        let mut t = Timings {
            enabled: true,
            samples: BTreeMap::new(),
            listening: None,
        };
        t.push(Metric::Insertion, Duration::from_secs(5), false);
        for ms in (1..=20).rev() {
            t.push(Metric::Insertion, Duration::from_millis(ms), true);
        }
        let row = summarize(String::new(), &t.samples[&(Metric::Insertion, true)]);
        assert_eq!((row.median_ms, row.p95_ms), (10.5, 19.0));
        let cold = summarize(String::new(), &t.samples[&(Metric::Insertion, false)]);
        assert_eq!((cold.median_ms, cold.p95_ms), (5000.0, 5000.0));
    }
}
