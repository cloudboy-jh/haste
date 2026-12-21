//! Small class-conditional language models for single, spoken requests.
//! Only the intent is predicted. Targets, quantities and directions have to
//! come from the request, and the normal command parser validates the result.
use super::desktop::{application_name, location_suffix};
use super::grammar::{browser_name, number};
use super::{launch, Direct};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Place,
    Maximize,
    Minimize,
    Center,
    Restore,
    Launch,
    Create,
    List,
    Louder,
    Quieter,
    Pause,
    Resume,
}
use Intent::*;

// Examples after slot extraction. A single model per intent, not a match
// against complete phrases. A held-out word order can use unigram backoff.
const EXAMPLES: &[(Intent, &str)] = &[
    (Place, "slide @ over #|move @ across #|shift @ #|push @ over #|shove @ over #|drag @ #|send @ #|transfer @ #|relocate @ #|put @ #|place @ #|position @ #|arrange @ #|snap @ #|dock @ #|pin @ #|tile @ #|split @ #|bring @ over #|pull @ #|stick @ #|fit @ #|park @ #"),
    (Maximize, "expand @|maximize @|enlarge @|make @ bigger|make @ fill screen|stretch @ across entire screen|fill screen @|make @ take up whole screen|make @ full size"),
    (Minimize, "minimize @|minimise @|send @ down dock|minimize @ down|tuck @ away"),
    (Center, "center @|centre @|move @ middle|put @ center|place @ middle|position @ centre|slide @ middle screen"),
    (Restore, "restore @|restore @ original size|put @ back|return @ its previous size|bring @ back original position"),
    (Launch, "open @|fire up @|boot up @|start up @|launch @|pull up @|bring up @|load @|start @ up"),
    (Create, "give tabs @|get fresh tabs @|make new tabs @|pop open tabs @|open up more blank tabs @|create additional tabs @|add new tabs @|start fresh tabs @|spin up new tabs @|generate blank tabs @|set up tabs @|pull up new tabs @|open another tabs @"),
    (List, "show all open tabs @|list tabs @|display current tabs @|find open tabs @|enumerate tabs @|show which tabs are open @|list all active tabs @"),
    (Louder, "turn volume up|increase speaker volume|raise sound|make audio louder|bump up volume|crank up sound|boost speaker volume|dial volume up"),
    (Quieter, "turn volume down|decrease speaker volume|lower sound|make audio quieter|reduce speaker volume|dial down volume|drop volume|bring sound down"),
    (Pause, "pause playback @|pause music @|pause song @|pause @ playback"),
    (Resume, "resume playback @|resume music @|continue playing @|play music again @|start playing @ again|resume song @"),
];

#[derive(Default)]
struct Language {
    samples: u32,
    words: HashMap<&'static str, u32>,
    pairs: HashMap<(&'static str, &'static str), u32>,
    total: u32,
}

impl Language {
    fn learn(examples: &'static str) -> Self {
        let mut model = Self::default();
        for example in examples.split('|') {
            model.samples += 1;
            let mut previous = "";
            for word in example.split_ascii_whitespace() {
                *model.words.entry(word).or_default() += 1;
                *model.pairs.entry((previous, word)).or_default() += 1;
                model.total += 1;
                previous = word;
            }
        }
        model
    }

    fn starts_with(&self, verb: &str) -> bool {
        self.pairs.contains_key(&("", verb))
    }

    fn likelihood(&self, words: &[&str]) -> Option<f32> {
        // No out-of-vocabulary smoothing: a negation, second action or
        // unexplained modifier cannot disappear into an otherwise good match.
        if !self.starts_with(words.first()?) {
            return None;
        }
        let mut previous = "";
        let mut score = 1.0;
        for &word in words {
            let unigram = *self.words.get(word)? as f32 / self.total as f32;
            let prior = self.words.get(previous).copied().unwrap_or(self.samples);
            let pair = self.pairs.get(&(previous, word)).copied().unwrap_or(0);
            score *= (pair as f32 + unigram) / (prior + 1) as f32;
            previous = word;
        }
        Some(score)
    }
}

static MODELS: LazyLock<Vec<(Intent, Language)>> = LazyLock::new(|| {
    EXAMPLES
        .iter()
        .map(|&(intent, samples)| (intent, Language::learn(samples)))
        .collect()
});

fn predict(words: &[&str]) -> Option<Intent> {
    let (mut best, mut runner_up, mut winner) = (0.0, 0.0, None);
    for (intent, model) in MODELS.iter() {
        let Some(score) = model.likelihood(words) else {
            continue;
        };
        if score > best {
            (best, runner_up, winner) = (score, best, Some(*intent));
        } else if score > runner_up {
            runner_up = score;
        }
    }
    if best > 3.0 * runner_up {
        winner
    } else {
        None
    }
}

fn tabs(words: &[&str]) -> Option<String> {
    let mut browser = None;
    let mut count = None;
    let mut plural = None;
    let mut phrase = Vec::with_capacity(words.len());
    for &word in words {
        if let Some(name) = browser_name(word) {
            if browser.replace(name).is_some() {
                return None;
            }
            phrase.push("@");
        } else if matches!(word, "tabs" | "tab") {
            if plural.replace(word == "tabs").is_some() {
                return None;
            }
            phrase.push("tabs");
        } else if let Some(n) = number(word).or_else(|| (word == "couple").then_some(2)) {
            // A number after "tab" could be an index, not a quantity.
            if plural.is_some() || count.replace(n).is_some() {
                return None;
            }
        } else if word != "browser" {
            phrase.push(word);
        }
    }
    let operation = match predict(&phrase)? {
        Create => {
            let plural = plural?;
            if (plural && count.is_none()) || (!plural && count.unwrap_or(1) != 1) {
                return None;
            }
            if phrase.contains(&"another") && (count.is_some() || plural) {
                return None;
            }
            // "Give me my open tabs" is not a request for new ones.
            if phrase.windows(2).any(|pair| pair == ["open", "tabs"])
                && !matches!(phrase.first(), Some(&"open" | &"pop"))
            {
                return None;
            }
            format!("open {} new tabs", count.unwrap_or(1))
        }
        List if count.is_none() && plural? => "list tabs".to_owned(),
        _ => return None,
    };
    Some(match browser {
        Some(browser) => format!("{operation} in {browser}"),
        None => operation,
    })
}

fn audio(words: &[&str]) -> Option<String> {
    let mut player = None;
    let mut phrase = Vec::with_capacity(words.len());
    for &word in words {
        match word {
            "spotify" | "itunes" | "vlc" | "apple music" => {
                if player.replace(word).is_some() {
                    return None;
                }
                phrase.push("@");
            }
            "bit" | "little" | "slightly" => (),
            _ => phrase.push(word),
        }
    }
    match predict(&phrase)? {
        Louder | Quieter
            if player.is_none()
                && phrase
                    .iter()
                    .any(|w| matches!(*w, "volume" | "audio" | "sound")) =>
        {
            let up = phrase
                .iter()
                .any(|w| matches!(*w, "up" | "louder" | "increase" | "raise" | "boost"));
            let down = phrase.iter().any(|w| {
                matches!(
                    *w,
                    "down" | "quieter" | "decrease" | "lower" | "reduce" | "drop"
                )
            });
            if up == down {
                return None;
            }
            Some(if up { "louder" } else { "quieter" }.into())
        }
        intent @ (Pause | Resume) => {
            let op = if intent == Pause { "pause" } else { "resume" };
            Some(format!("{op} {}", player?))
        }
        _ => None,
    }
}

fn window(words: &[&str], monitor: Option<&str>) -> Option<String> {
    let mut phrase = Vec::with_capacity(words.len() + 1);
    let mut target = None;
    let mut direction = None;
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        i += 1;
        match word {
            "left" | "right" | "top" | "bottom" => {
                if direction.is_some() {
                    return None;
                }
                let mut side = word.to_owned();
                if matches!(word, "top" | "bottom")
                    && matches!(words.get(i), Some(&"left" | &"right"))
                {
                    side.push(' ');
                    side.push_str(words[i]);
                    i += 1;
                }
                direction = Some(side);
                phrase.push("#");
            }
            "side" | "half" | "corner" | "quarter" | "screen" if direction.is_some() => (),
            "this" | "that" | "current" | "active" | "it" | "window" | "app" => {
                if target.replace("this window").is_some() {
                    return None;
                }
                if matches!(words.get(i), Some(&"window" | &"app")) {
                    i += 1;
                }
                phrase.push("@");
            }
            // Allow an unfamiliar app name in the object slot. It must still
            // resolve to a unique permitted app before execution.
            _ if i > 1
                && (launch::application(word).is_some()
                    || word == "copy"
                    || application_name(word)
                        && !MODELS
                            .iter()
                            .any(|(_, model)| model.words.contains_key(word))) =>
            {
                if target.replace(word).is_some() {
                    return None;
                }
                if matches!(words.get(i), Some(&"window" | &"app")) {
                    i += 1;
                }
                phrase.push("@");
            }
            _ => phrase.push(word),
        }
    }
    if monitor.is_some() && direction.is_none() {
        phrase.push("#");
    }
    let target = target?;
    let intent = predict(&phrase)?;
    let mut command = match intent {
        Place => match direction {
            Some(side) => format!("snap {target} {side}"),
            None if monitor.is_some() => format!("move {target}"),
            None => return None,
        },
        Maximize
            if phrase.iter().any(|w| {
                matches!(
                    *w,
                    "maximize"
                        | "enlarge"
                        | "expand"
                        | "bigger"
                        | "fill"
                        | "whole"
                        | "entire"
                        | "full"
                )
            }) =>
        {
            format!("maximize {target}")
        }
        Minimize
            if phrase
                .iter()
                .any(|w| matches!(*w, "minimize" | "minimise" | "dock" | "away")) =>
        {
            format!("minimize {target}")
        }
        Center
            if phrase
                .iter()
                .any(|w| matches!(*w, "center" | "centre" | "middle")) =>
        {
            format!("center {target}")
        }
        Restore
            if phrase
                .iter()
                .any(|w| matches!(*w, "restore" | "original" | "previous")) =>
        {
            format!("restore {target}")
        }
        Launch if target != "this window" && application_name(target) => format!("open {target}"),
        _ => return None,
    };
    if let Some(monitor) = monitor {
        command.push_str(" on ");
        command.push_str(monitor);
        if !monitor.contains(' ') {
            command.push_str(" monitor");
        }
    }
    Some(command)
}

// Keep multiword app aliases intact before filtering filler words. Only join
// complete tokens from the utterance, never substrings of another name.
fn tokens(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        text = text.trim_start();
        if text.is_empty() {
            return None;
        }
        let mut ends = text.match_indices(' ').map(|(i, _)| i).chain([text.len()]);
        let mut end = ends.next()?;
        for i in ends.take(3) {
            let name = &text[..i];
            if name == "apple music" || launch::application(name).is_some() {
                end = i;
            }
        }
        let (token, rest) = text.split_at(end);
        text = rest;
        Some(token)
    })
}

/// Called only on a direct miss. Never reinterpret a sequence or a payload.
pub(super) fn infer(text: &str) -> Option<Vec<Direct>> {
    if text.len() > 192 || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ') {
        return None;
    }
    let text = text.strip_suffix(" for me").unwrap_or(text);
    let text = request_body(text);
    let (body, monitor) = if [" monitor", " screen", " display"]
        .iter()
        .any(|s| text.ends_with(s))
        || [" display ", " monitor ", " screen "]
            .iter()
            .any(|s| text.contains(s))
    {
        location_suffix(text, true)
    } else {
        (text, None)
    };
    let first = body.split_ascii_whitespace().next()?;
    if !matches!(first, "just" | "kindly" | "quickly")
        && !MODELS.iter().any(|(_, m)| m.starts_with(first))
    {
        return None;
    }
    let words: Vec<_> = tokens(body)
        .filter(|w| {
            !matches!(
                *w,
                "please"
                    | "kindly"
                    | "just"
                    | "quickly"
                    | "now"
                    | "the"
                    | "a"
                    | "my"
                    | "to"
                    | "on"
                    | "in"
                    | "of"
                    | "me"
                    | "for"
                    | "some"
                    | "into"
                    | "towards"
            )
        })
        .collect();
    if !(2..=16).contains(&words.len())
        || words.iter().any(|w| {
            matches!(
                *w,
                "not"
                    | "never"
                    | "dont"
                    | "unless"
                    | "except"
                    | "instead"
                    | "and"
                    | "or"
                    | "then"
                    | "without"
            )
        })
    {
        return None;
    }
    let canonical = if words.iter().any(|w| matches!(*w, "tab" | "tabs")) {
        if monitor.is_some() {
            return None;
        }
        tabs(&words)?
    } else if words.iter().any(|w| {
        matches!(
            *w,
            "volume" | "sound" | "audio" | "playback" | "music" | "song" | "playing"
        )
    }) {
        if monitor.is_some() {
            return None;
        }
        audio(&words)?
    } else {
        window(&words, monitor)?
    };
    let steps = Direct::plan(&canonical)?;
    (steps.len() == 1).then_some(steps)
}

fn request_body(text: &str) -> &str {
    text.strip_prefix("i want you to ")
        .or_else(|| text.strip_prefix("i need you to "))
        .unwrap_or(text)
}

// Do not let a planner reinterpret an incomplete local instruction, or turn
// a negation into permission to act. Ordinary questions remain questions.
pub(super) fn needs_clarification(text: &str) -> bool {
    let text = request_body(text);
    let mut words = text
        .split_ascii_whitespace()
        .filter(|w| !matches!(*w, "just" | "quickly" | "kindly"));
    let Some(first) = words.next() else {
        return false;
    };
    if matches!(first, "don't" | "don’t" | "dont" | "never" | "not") || text.starts_with("do not ")
    {
        return true;
    }
    let local = words.any(|w| {
        matches!(
            w,
            "tab"
                | "tabs"
                | "window"
                | "app"
                | "monitor"
                | "volume"
                | "left"
                | "right"
                | "screen"
                | "display"
                | "playback"
                | "sound"
                | "audio"
                | "music"
                | "playing"
        )
    });
    local && MODELS.iter().any(|(_, m)| m.starts_with(first))
}
