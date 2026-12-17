use super::{single_call, Book, COUNT, MAX_STEPS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const DAY_MS: u64 = 86_400_000;
pub(super) const MAX_SEQUENCES: usize = 64;
pub(super) const MAX_SIGHTINGS: usize = 128;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observation {
    pub(super) commands: Vec<String>,
    pub(super) times: Vec<u64>,
}

/// Render from structured actions, never from the transcript. In particular,
/// dropping private operands but keeping the action could change its meaning.
pub(super) fn sequence(commands: &[String]) -> Option<Vec<String>> {
    if !(1..=MAX_STEPS).contains(&commands.len()) {
        return None;
    }
    commands
        .iter()
        .map(|command| {
            if command.contains(COUNT) {
                return None;
            }
            let call = single_call(command)?;
            let args = &call.1;
            let phrase = match call.0 {
                "launch_app" => {
                    let app = match args["name"].as_str()?.strip_suffix(".exe")? {
                        "msedge" => "Edge",
                        "code" => "Visual Studio Code",
                        app => app,
                    };
                    format!("open {app}")
                }
                "browser_tabs" if args["url"].is_null() && args["window_id"].is_null() => {
                    browser_phrase(args)?
                }
                "native_action" => match args["op"].as_str()? {
                    "inspect" => "inspect window".to_owned(),
                    "minimize" => "minimize window".to_owned(),
                    _ => return None,
                },
                _ => return None,
            };
            // Do not suggest an approximation (e.g. closing an active tab
            // instead of the indexed tab that was actually verified).
            (single_call(&phrase)? == call).then_some(phrase)
        })
        .collect()
}

fn browser_phrase(args: &Value) -> Option<String> {
    let browser = match args["browser"].as_str()? {
        "brave" => "Brave",
        "chrome" => "Chrome",
        _ => return None,
    };
    let count = args["count"].as_u64().unwrap_or(1);
    let noun = if count == 1 { "tab" } else { "tabs" };
    let index = args["index"].as_u64();
    let action = match args["op"].as_str()? {
        "create" => format!("open {count} new {noun}"),
        "list" => "list tabs".to_owned(),
        "close" if index.is_some() => format!("close tab {}", index?),
        "close" => format!("close {count} {noun}"),
        "reopen" => format!("reopen {count} {noun}"),
        "switch" => match index {
            Some(i) => format!("switch to tab {i}"),
            None => match args["direction"].as_str()? {
                direction @ ("next" | "previous" | "last") => format!("switch to {direction} tab"),
                _ => return None,
            },
        },
        "reload" => index.map_or_else(|| "reload tab".to_owned(), |i| format!("reload tab {i}")),
        "back" => "go back".to_owned(),
        "forward" => "go forward".to_owned(),
        "localhost" => "find my localhost tab".to_owned(),
        _ => return None,
    };
    Some(format!("{action} in {browser}"))
}

impl super::Skill {
    /// A parameterized skill can cover many concrete observations, but the
    /// same quantity must work for every parameterized step in a given run.
    pub(super) fn covers(&self, sequence: &[String]) -> bool {
        if self.commands.len() != sequence.len() {
            return false;
        }
        let mut count = None;
        for (saved, observed) in self.commands.iter().zip(sequence) {
            if saved.eq_ignore_ascii_case(observed) {
                continue;
            }
            let Some(call) = single_call(observed) else {
                return false;
            };
            let action = if saved.contains(COUNT) {
                let Some(n) = call.1["count"].as_u64() else {
                    return false;
                };
                let n = count.get_or_insert_with(|| n.to_string());
                single_call(&saved.replace(COUNT, n))
            } else {
                single_call(saved)
            };
            if action != Some(call) {
                return false;
            }
        }
        true
    }
}

impl Book {
    pub(super) fn record(&mut self, commands: Vec<String>, now: u64) -> bool {
        if self.skills.iter().any(|s| s.covers(&commands)) {
            return false;
        }
        let mut item = if let Some(i) = self
            .observations
            .iter()
            .position(|o| o.commands == commands)
        {
            self.observations.remove(i)
        } else {
            if self.observations.len() == MAX_SEQUENCES {
                self.observations.remove(0);
            }
            Observation {
                commands,
                times: Vec::new(),
            }
        };
        if item.times.len() == MAX_SIGHTINGS {
            item.times.remove(0);
        }
        item.times.push(now);
        self.observations.push(item);
        true
    }

    // Age each verification independently. A recent hit must not refresh the
    // entire count, or a workflow used once per month would never expire.
    pub(super) fn expire(&mut self, now: u64, days: u32) -> bool {
        let ttl = u64::from(days.max(1)) * DAY_MS;
        let mut changed = false;
        self.observations.retain_mut(|item| {
            let before = item.times.len();
            item.times.retain(|&t| t <= now && now - t < ttl);
            changed |= item.times.len() != before;
            !item.times.is_empty()
        });
        changed
    }

    pub(super) fn suggestions(&self) -> Vec<(Vec<String>, u32)> {
        let mut items: Vec<_> = self
            .observations
            .iter()
            .rev()
            .filter(|o| o.times.len() >= 2 && sequence(&o.commands).as_ref() == Some(&o.commands))
            .collect();
        items.sort_by_key(|o| std::cmp::Reverse(o.times.len()));
        items
            .into_iter()
            .map(|o| (o.commands.clone(), o.times.len() as u32))
            .collect()
    }
}
