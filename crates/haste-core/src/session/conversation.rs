use std::borrow::Cow;

#[derive(Debug)]
pub(super) enum Local {
    Reply(String),
    Discover,
    Idle,
}

#[derive(Debug)]
pub(super) enum Intent {
    Local(Local),
    Status,
    Question,
    Command,
}

/// Match on speech, but pass the original spelling, punctuation and literal payloads on.
pub(super) fn classify(text: &str, has_context: bool) -> (Intent, &str) {
    let text = without_greeting(super::addressed(text).unwrap_or(text));
    let words = normalized(text);
    let phrase = words.strip_suffix(" please").unwrap_or(&words);
    // An address can end a social phrase, but "Haste" could also be the app
    // being targeted. Never drop it from a command or clarification candidate.
    let intent = match phrase.strip_suffix(" haste").unwrap_or(phrase) {
        "hi" | "hello" | "hi there" | "hello there" | "good morning" | "good afternoon"
        | "good evening" => reply("Hey. What can I help with?"),
        "hey" | "hey there" | "haste" | "you there" | "are you there" | "are you listening" => {
            reply("I'm here.")
        }
        "how are you" | "how are you doing" | "hows it going" | "whats up" => {
            reply("I'm ready. What can I help with?")
        }
        "test" | "testing" | "test test" | "testing testing" | "mic check" | "mic test"
        | "microphone check" | "microphone test" | "is this thing on" => reply("I hear you."),
        "testing one two three"
        | "testing 1 2 3"
        | "testing 123"
        | "one two three"
        | "1 2 3"
        | "testing testing one two three"
        | "testing testing 1 2 3"
        | "testing testing 123" => {
            let heard = text.trim().trim_end_matches(['.', '!', '?']);
            Intent::Local(Local::Reply(format!("Heard “{heard}”")))
        }
        "who are you" | "whats your name" | "what is your name" => {
            reply("I'm Haste, your voice companion.")
        }
        "thanks" | "thank you" | "thanks a lot" | "thank you so much" | "thanks so much" => {
            reply("Anytime.")
        }
        "never mind"
        | "nevermind"
        | "forget it"
        | "no thanks"
        | "scratch that"
        | "wait"
        | "hold on"
        | "cancel that"
        | "stop"
        | "cancel"
        | "wait dont send that"
        | "dont send that"
        | "do not send that" => Intent::Local(Local::Idle),
        _ => request(phrase, has_context),
    };
    (intent, text)
}

fn reply(text: &str) -> Intent {
    Intent::Local(Local::Reply(text.into()))
}

fn without_greeting(text: &str) -> &str {
    fn consume<'a>(text: &'a str, names: &[&str]) -> Option<&'a str> {
        let end = text
            .find(|c: char| c.is_whitespace() || c == ',')
            .unwrap_or(text.len());
        let word = text[..end].trim_end_matches(['.', '!', '?', ':']);
        names
            .iter()
            .any(|s| word.eq_ignore_ascii_case(s))
            .then(|| text[end..].trim_start_matches(|c: char| c.is_whitespace() || c == ','))
    }

    let Some(rest) = consume(text.trim_start(), &["hey", "hi", "hello"]) else {
        return text;
    };
    let rest = consume(rest, &["haste", "there"]).unwrap_or(rest);
    if rest.is_empty() {
        text
    } else {
        rest
    }
}

fn normalized(text: &str) -> Cow<'_, str> {
    let text = text
        .trim()
        .trim_end_matches(['.', ',', '!', '?', '…'])
        .trim_end();
    if text
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b' ')
        && !text.contains("  ")
    {
        return Cow::Borrowed(text);
    }
    let mut words = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() || matches!(c, '.' | ',' | '!' | '?' | ';' | ':') {
            space = !words.is_empty();
        } else if !matches!(c, '\'' | '’') {
            if space {
                words.push(' ');
                space = false;
            }
            words.push(c.to_ascii_lowercase());
        }
    }
    Cow::Owned(words)
}

fn request(phrase: &str, has_context: bool) -> Intent {
    let body = crate::brain::request(phrase);
    let local = body
        .strip_suffix(" in haste")
        .or_else(|| body.strip_suffix(" haste"))
        .unwrap_or(body);
    let local = local.strip_suffix(" for me").unwrap_or(local);
    if crate::brain::task_status(local) {
        return Intent::Status;
    }
    match local {
        "status"
        | "are you working"
        | "are you still working"
        | "are you busy"
        | "what are you doing"
        | "what are you doing right now"
        | "what are you working on"
        | "whats your status"
        | "what is your status" => return Intent::Status,
        "hear me"
        | "hear me now"
        | "do you hear me"
        | "check my mic"
        | "check my microphone"
        | "is my mic working"
        | "is my microphone working" => return reply("Loud and clear."),
        "help"
        | "help me"
        | "what can you do"
        | "what do you do"
        | "what can you help me with"
        | "how can you help"
        | "how can you help me"
        | "what are your capabilities"
        | "show me what you can do"
        | "what can i say" => {
            return Intent::Local(Local::Discover);
        }
        _ => {}
    }
    if crate::brain::report(local).is_some() || crate::brain::measurement(local) {
        return Intent::Command;
    }
    match body {
        "can you" | "could you" | "would you" | "please" | "i need you to" | "i want you to" => {
            return reply("What would you like me to do?");
        }
        "open" | "open the" | "open my" | "launch" | "start" => {
            return reply("What should I open?")
        }
        "close" | "close the" => return reply("What should I close?"),
        "check" | "check the" => return reply("What should I check?"),
        "find" | "look up" | "search" | "search for" => return reply("What should I look for?"),
        "go to" | "navigate to" => return reply("Where should I go?"),
        "explain" | "tell me about" | "what is" | "whats" => {
            return reply("What would you like to know?");
        }
        "repeat that" | "say that again" | "do that again" | "do it again" => {
            return if has_context {
                Intent::Question
            } else {
                reply("What would you like me to repeat?")
            };
        }
        _ => {}
    }

    // A question mark alone never makes an instruction a knowledge question. In
    // particular, requests for observations also need the verified tool path.
    let topic = body.strip_prefix("tell me ").unwrap_or(body);
    let mut words = topic.split_whitespace();
    let first = words.next().unwrap_or_default();
    let follow_up = matches!(
        body,
        "why"
            | "why is that"
            | "how so"
            | "tell me more"
            | "elaborate"
            | "explain that"
            | "explain that further"
            | "explain it further"
            | "go on"
    ) || body.starts_with("what about ")
        || body.starts_with("how about ");
    let question = matches!(
        first,
        "what"
            | "whats"
            | "who"
            | "whos"
            | "when"
            | "where"
            | "wheres"
            | "why"
            | "which"
            | "how"
            | "hows"
            | "is"
            | "are"
            | "was"
            | "were"
            | "does"
            | "do"
            | "did"
            | "can"
            | "should"
            | "explain"
            | "define"
            | "compare"
    ) || body.starts_with("tell me about ")
        || body.starts_with("tell me the difference ")
        || matches!(words.next(), Some("vs" | "versus"));
    if !(question || follow_up) || needs_tools(body) {
        return Intent::Command;
    }
    if follow_up && !has_context {
        return reply("What would you like to know more about?");
    }
    Intent::Question
}

fn needs_tools(body: &str) -> bool {
    let how_to = body.starts_with("how do i ")
        || body.starts_with("how can i ")
        || body.starts_with("how to ");
    let mut previous = "";
    let mut inventory = false;
    let mut count_or_state = false;
    for word in body.split_whitespace() {
        // A device noun alone may be a definition or a how-to. Counts and
        // connection state require an observation, even with an article or
        // modifier between the question and the device ("a second monitor").
        if matches!(
            word,
            "app"
                | "apps"
                | "application"
                | "applications"
                | "screen"
                | "screens"
                | "monitor"
                | "monitors"
                | "display"
                | "displays"
                | "device"
                | "devices"
        ) {
            inventory = true;
            if !how_to && matches!(previous, "which" | "what" | "the") {
                return true;
            }
        }
        match (previous, word) {
            ("do", "that" | "it" | "something" | "a")
            | ("can" | "could" | "would", "you")
            | ("go", "to")
            | ("in" | "on", "chrome" | "brave" | "firefox" | "safari" | "spotify" | "edge")
            | (_, "frontmost" | "focused" | "foreground" | "muted" | "paused")
            | ("in" | "has", "focus")
            | ("i", "using" | "viewing" | "looking")
            | (_, "my" | "this" | "these" | "here" | "current" | "active" | "selected" | "then")
            | (_, "running" | "installed" | "playing" | "clipboard" | "localhost" | "compi") => {
                return true;
            }
            ("how", "many") | (_, "connected" | "attached" | "plugged" | "visible") => {
                count_or_state = true;
            }
            // “What is a browser?” and “How do I open …?” don't ask us to act.
            ("a" | "an", _) => {}
            ("i" | "to", _) if how_to => {}
            (
                _,
                "screen" | "desktop" | "window" | "windows" | "tab" | "tabs" | "page" | "browser",
            )
            | (_, "console" | "logs" | "terminal" | "editor" | "screenshot" | "open" | "launch")
            | (_, "start" | "close" | "switch" | "reopen" | "restore" | "set" | "play" | "stop")
            | (_, "turn" | "fix" | "move" | "minimize" | "maximize" | "refresh" | "reload")
            | (_, "navigate" | "click" | "press" | "type" | "copy" | "paste" | "send" | "run")
            | (_, "check" | "inspect" | "find" | "search" | "show" | "create" | "write" | "edit")
            | (_, "save" | "delete" | "select" | "change" | "add" | "mute" | "pause" | "resume")
            | (_, "install" | "connect" | "dispatch") => return true,
            _ => {}
        }
        previous = word;
    }
    inventory && count_or_state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_speech_matches_the_whole_utterance() {
        for text in [
            "Hi!",
            "Hey, Haste.",
            "Testing...",
            "Mic check",
            "Hello, can you hear me?",
            "Who are you?",
            "Thank you, Haste!",
            "Can you please open…?",
        ] {
            let (intent, _) = classify(text, false);
            assert!(matches!(intent, Intent::Local(Local::Reply(_))), "{text}");
        }
        for text in [
            "What can you do?",
            "Help!",
            "Hey Haste, could you help me please?",
        ] {
            let (intent, _) = classify(text, false);
            assert!(matches!(intent, Intent::Local(Local::Discover)), "{text}");
        }
        let (intent, _) = classify("Never mind.", true);
        assert!(matches!(intent, Intent::Local(Local::Idle)));
        for text in [
            "Are you working?",
            "What are you doing?",
            "Show my tasks",
            "Hey Haste, would you show me my open tasks now?",
            "What tasks do I have running on my Mac?",
            "Please list my tasks in Haste.",
        ] {
            assert!(matches!(classify(text, false).0, Intent::Status), "{text}");
        }
    }

    #[test]
    fn interruptions_never_become_questions_or_actions() {
        for text in [
            "Stop!",
            "Wait, don’t send that.",
            "Hold on",
            "Scratch that",
            "Cancel that",
        ] {
            assert!(
                matches!(classify(text, true).0, Intent::Local(Local::Idle)),
                "{text}"
            );
        }
    }

    #[test]
    fn microphone_echo_preserves_the_words_heard() {
        for heard in ["Testing one two three", "Testing, 1, 2, 3", "testing 123"] {
            let (intent, _) = classify(&format!("Hey Haste, {heard}!"), false);
            assert!(matches!(intent, Intent::Local(Local::Reply(text)) if text.contains(heard)));
        }
    }

    #[test]
    fn strips_only_a_leading_salutation_from_commands() {
        for (input, expected) in [
            ("Hi, open Spotify", "open Spotify"),
            (
                "Hey Haste! Copy to clipboard: Hi, Zoë?!",
                "Copy to clipboard: Hi, Zoë?!",
            ),
            ("  Copy to clipboard: Hi!  ", "  Copy to clipboard: Hi!  "),
            ("hi-fi mode", "hi-fi mode"),
            ("hi.example.com", "hi.example.com"),
        ] {
            let (intent, text) = classify(input, true);
            assert!(matches!(intent, Intent::Command), "{input}");
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn knowledge_and_contextual_follow_ups() {
        for text in [
            "What’s the difference between Rust and Go?",
            "Rust vs. Go",
            "Can you explain ownership?",
            "What is a browser?",
            "What is a monitor?",
            "How do displays work?",
            "What is the volume of a sphere?",
            "How do I open a tab?",
            "Can you tell me why the sky is blue?",
        ] {
            assert!(
                matches!(classify(text, false).0, Intent::Question),
                "{text}"
            );
        }
        for text in [
            "Why?",
            "What about Firefox?",
            "Explain that further.",
            "Can you say that again?",
            "Do that again.",
        ] {
            assert!(matches!(classify(text, true).0, Intent::Question), "{text}");
            let (intent, _) = classify(text, false);
            assert!(matches!(intent, Intent::Local(Local::Reply(_))), "{text}");
        }
    }

    #[test]
    fn commands_observations_and_mixed_requests_still_need_verification() {
        for text in [
            "Can you open Spotify?",
            "What’s running on my Mac?",
            "Could you show me what apps are running on my Mac?",
            "Could you turn Spotify down a little?",
            "Pause Spotify, actually resume Spotify.",
            "Connect GitHub",
            "Install Blender on BruisedPear",
            "Use Oh My Pi to update sign-in across all three repos on BruisedPear",
            "What tabs are open?",
            "How many displays?",
            "Hey Haste, how many displays are connected?",
            "Could you tell me how many external monitors are attached?",
            "Is a second monitor connected?",
            "Which app has focus?",
            "What apps are in the foreground?",
            "Which app is frontmost?",
            "What's in Safari?",
            "Are the speakers muted?",
            "What's on my clipboard?",
            "Explain this page",
            "Are there any console errors?",
            "What errors are on this page?",
            "What's in Chrome?",
            "Is Spotify playing?",
            "Can you open Haste?",
            "Do that again and open Chrome",
            "Read that to me",
            "Testing one two three and open Chrome",
            "Never mind, launch Firefox",
            "What can you do and check my browser?",
            "What is Rust? Then open Spotify.",
            "What about Firefox and close the tab?",
            "Why? Copy that to the clipboard.",
        ] {
            assert!(matches!(classify(text, true).0, Intent::Command), "{text}");
        }
    }
}
