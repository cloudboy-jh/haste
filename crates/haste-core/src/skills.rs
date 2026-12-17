//! User-approved direct workflows. Learning only produces suggestions; the
//! caller dispatches expanded steps through the normal permission checks.
use crate::agent::direct::Direct;
use crate::error::{Error, Result};
use crate::storage::{data_dir, now_unix_ms, Settings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;

mod learning;
mod store;

const MAX_SKILLS: usize = 64;
const MAX_STEPS: usize = 12;
const MAX_STEP_BYTES: usize = 256;
const COUNT: &str = "{count}";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub name: String,
    pub commands: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    skills: Vec<Skill>,
    observations: Vec<learning::Observation>,
}

pub fn list() -> Result<Vec<Skill>> {
    Ok(store::read(&data_dir())?.skills)
}

pub fn save(name: &str, commands: Vec<String>) -> Result<()> {
    let skill = Skill::new(name, commands)?;
    store::update(&data_dir(), |book| {
        book.teach(skill)?;
        Ok(((), true))
    })
}

pub fn remove(name: &str) -> Result<()> {
    let name = normalize(name).to_lowercase();
    store::update(&data_dir(), |book| {
        let before = book.skills.len();
        book.skills.retain(|s| s.name.to_lowercase() != name);
        if book.skills.len() == before {
            return Err(Error::new("skill not found"));
        }
        Ok(((), true))
    })
}

/// `run NAME [count]` is shorthand; only `run skill ...` reserves unknown
/// names. In particular, ordinary planner requests like `run my tests` pass through.
pub fn expand(request: &str) -> Result<Option<Vec<String>>> {
    let request = request.trim().trim_end_matches(['.', '!', '?']).trim_end();
    let request = strip_word(request, "please").unwrap_or(request);
    let Some(rest) = strip_word(request, "run") else {
        return Ok(None);
    };
    store::read(&data_dir())?.expand(rest)
}

/// Call only for a complete, verified run. Never learn a safe-looking subset
/// of a sequence that included an unsupported or private operation.
pub fn observe(commands: &[String]) -> Result<()> {
    let settings = Settings::load();
    if !settings.learning {
        return Ok(());
    }
    let Some(sequence) = learning::sequence(commands) else {
        return Ok(());
    };
    store::update(&data_dir(), |book| {
        let now = now_unix_ms();
        let expired = book.expire(now, settings.retention_days);
        let recorded = book.record(sequence, now);
        Ok(((), expired || recorded))
    })
}

pub fn suggestions() -> Result<Vec<(Vec<String>, u32)>> {
    let settings = Settings::load();
    let dir = data_dir();
    let mut book = store::read(&dir)?;
    if book.expire(now_unix_ms(), settings.retention_days) {
        // Only take the writer lock for actual cleanup. Re-read under it so
        // a concurrent observation or edit cannot be lost.
        store::update(&dir, |current| {
            Ok(((), current.expire(now_unix_ms(), settings.retention_days)))
        })?;
    }
    Ok(if settings.learning {
        book.suggestions()
    } else {
        Vec::new()
    })
}

pub fn clear_suggestions() -> Result<()> {
    store::update(&data_dir(), |book| {
        let changed = !book.observations.is_empty();
        book.observations.clear();
        Ok(((), changed))
    })
}

fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.split_whitespace().next()?;
    head.eq_ignore_ascii_case(word)
        .then(|| text[head.len()..].trim_start())
}

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn quantity(text: &str) -> Option<u8> {
    const WORDS: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    if text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse().ok().filter(|n| (1..=20).contains(n))
    } else {
        WORDS
            .iter()
            .position(|&word| word == text)
            .map(|i| i as u8 + 1)
    }
}

impl Book {
    fn teach(&mut self, skill: Skill) -> Result<()> {
        let name = skill.name.to_lowercase();
        let existing = self
            .skills
            .iter()
            .position(|s| s.name.to_lowercase() == name);
        if existing.is_none() && self.skills.len() >= MAX_SKILLS {
            return Err(Error::new("remove a skill before saving another"));
        }
        self.observations.retain(|o| !skill.covers(&o.commands));
        if let Some(i) = existing {
            self.skills[i] = skill;
        } else {
            self.skills.push(skill);
        }
        Ok(())
    }

    fn expand(self, rest: &str) -> Result<Option<Vec<String>>> {
        let explicit = strip_word(rest, "skill");
        let request = normalize(explicit.unwrap_or(rest)).to_lowercase();
        // Prefer an exact name, then the longest matching name, so that
        // "work", "work day" and "work day 2" are unambiguous.
        let mut matched = None;
        let mut longest = 0;
        for skill in self.skills {
            let name = skill.name.to_lowercase();
            if name.len() <= longest {
                continue;
            }
            let Some(tail) = request.strip_prefix(&name) else {
                continue;
            };
            if tail.is_empty() || tail.starts_with(' ') {
                longest = name.len();
                matched = Some((skill, tail.trim_start()));
            }
        }
        let Some((skill, tail)) = matched else {
            return if explicit.is_some() {
                Err(Error::new("skill not found"))
            } else {
                Ok(None)
            };
        };
        let count = if tail.is_empty() {
            1
        } else {
            if !skill.commands.iter().any(|c| c.contains(COUNT)) {
                return Err(Error::new("this skill takes no arguments"));
            }
            quantity(tail).ok_or_else(|| Error::new("use a skill count from 1 to 20"))?
        };
        let mut commands = skill.commands;
        for command in &mut commands {
            if let Cow::Owned(expanded) = checked_step(command, count)? {
                *command = expanded;
            }
        }
        Ok(Some(commands))
    }
}

impl Skill {
    fn new(name: &str, mut commands: Vec<String>) -> Result<Self> {
        let name = normalize(name);
        if name.chars().count() > 48
            || !name.chars().any(char::is_alphabetic)
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            || strip_word(&name, "skill").is_some()
        {
            return Err(Error::new("use 1–48 letters, digits, spaces, - or _; include a letter and don’t start with ‘skill’"));
        }
        if !(1..=MAX_STEPS).contains(&commands.len()) {
            return Err(Error::new("a skill needs 1–12 direct commands"));
        }
        for command in &mut commands {
            if command.trim().len() != command.len() {
                *command = command.trim().to_owned();
            }
            checked_step(command, 1)?;
            if command.contains(COUNT) {
                checked_step(command, 20)?;
            }
        }
        Ok(Self { name, commands })
    }
}

fn single_call(command: &str) -> Option<(&'static str, Value)> {
    if command.len() > MAX_STEP_BYTES || command.chars().any(char::is_control) {
        return None;
    }
    let plan = Direct::plan(command)?;
    let [step] = plan.as_slice() else {
        return None;
    };
    Some(step.call())
}

/// A template may change the quantity of a direct action, not its target,
/// URL, arguments or grammar. Re-check the concrete command on each run.
fn checked_step(command: &str, count: u8) -> Result<Cow<'_, str>> {
    let invalid = || {
        Error::new("use one supported direct action per step; no scripts, clipboard, text, private URLs or nested skills")
    };
    let has_parameter = command.contains(COUNT);
    if command.len() > MAX_STEP_BYTES {
        return Err(invalid());
    }
    let concrete = if has_parameter {
        if !command.split_whitespace().any(|word| word == COUNT) {
            return Err(invalid());
        }
        Cow::Owned(command.replacen(COUNT, &count.to_string(), 1))
    } else {
        Cow::Borrowed(command)
    };
    if concrete.contains(['{', '}']) {
        return Err(invalid());
    }
    let (tool, args) = single_call(&concrete).ok_or_else(invalid)?;
    let op = args["op"].as_str().unwrap_or_default();
    if has_parameter
        && !(tool == "browser_tabs"
            && matches!(op, "create" | "close" | "reopen")
            && args["count"] == count
            && args["url"].is_null())
    {
        return Err(Error::new("{count} is only for tab quantities"));
    }
    let allowed = match tool {
        "launch_app" => args["name"].as_str().is_some_and(|name| {
            crate::agent::launch::application(name).is_some()
                || crate::agent::launch::resolve(name).is_ok()
        }),
        "browser_tabs" => {
            matches!(
                op,
                "create"
                    | "list"
                    | "close"
                    | "switch"
                    | "navigate"
                    | "reload"
                    | "back"
                    | "forward"
                    | "reopen"
                    | "localhost"
            ) && args["window_id"].is_null()
                && (args["url"].is_null() || public_origin(&concrete, &args["url"]))
        }
        "native_action" => {
            matches!(op, "inspect" | "minimize" | "shortcut")
                && args["value"].is_null()
                && args["label"].is_null()
                && args["pid"].is_null()
                && args["window_id"].is_null()
        }
        _ => false,
    };
    if !allowed {
        return Err(invalid());
    }
    Ok(concrete)
}

// Only deliberately taught site origins, never paths, credentials, queries or
// fragments. Check the spelling too: URL normalization can erase private data.
fn public_origin(command: &str, url: &Value) -> bool {
    let Some(url) = url.as_str().and_then(|s| url::Url::parse(s).ok()) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && !command.contains(['@', '?', '#', '%', '\\'])
        && command.split_whitespace().all(|word| {
            let host = word.split_once("://").map_or(word, |(_, host)| host);
            !host.strip_suffix('/').unwrap_or(host).contains('/')
        })
}

#[cfg(test)]
mod tests;
