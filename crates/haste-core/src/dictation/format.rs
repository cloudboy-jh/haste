use crate::storage::Settings;

type Edges = (Option<char>, Option<char>);

pub(super) fn valid_text(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
}

pub(super) async fn prepare(
    raw: &str,
    edges: Edges,
    settings: &Settings,
    report: &mut crate::storage::events::Report,
) -> String {
    let polished = match settings.dictation_mode.as_str() {
        "smart" => false,
        "polished" => true,
        _ => return raw.to_owned(),
    };
    // Do not recase a shell executable, interpret arguments as punctuation
    // or append a sentence terminator to a literal command.
    if command_line(raw.trim()) {
        return raw.to_owned();
    }
    // Only speech goes to the optional local model. A missing or unavailable
    // model still leaves deterministic on-device cleanup and the user's terms.
    let model = settings.local_model.trim();
    let refined = if polished && !model.is_empty() && raw.split_whitespace().nth(4).is_some() {
        crate::brain::local::polish(raw, model, report, settings)
            .await
            .ok()
            .filter(|s| !s.trim().is_empty() && valid_text(s))
    } else {
        None
    };
    let source = refined.as_deref().unwrap_or(raw);
    let mut text = rewrite(source, &settings.vocabulary, polished, edges.0);
    place(&mut text, edges, polished);
    text
}

const SPOKEN: &[(&str, &str)] = &[
    ("new paragraph", "\n\n"),
    ("new line", "\n"),
    ("newline", "\n"),
    ("comma", ","),
    ("period", "."),
    ("full stop", "."),
    ("question mark", "?"),
    ("exclamation mark", "!"),
    ("exclamation point", "!"),
    ("colon", ":"),
    ("semicolon", ";"),
    ("semi colon", ";"),
    ("ellipsis", "..."),
    ("open parenthesis", "("),
    ("close parenthesis", ")"),
    ("open paren", "("),
    ("close paren", ")"),
    ("open bracket", "["),
    ("close bracket", "]"),
    ("open brace", "{"),
    ("close brace", "}"),
];

// Whole phrases only. Personal aliases always win, and this table is never
// applied to an Agent request or an approval.
const DEVELOPER: &[(&str, &str)] = &[
    ("v s code", "VS Code"),
    ("vs code", "VS Code"),
    ("visual studio code", "Visual Studio Code"),
    ("git hub", "GitHub"),
    ("github", "GitHub"),
    ("git lab", "GitLab"),
    ("gitlab", "GitLab"),
    ("type script", "TypeScript"),
    ("typescript", "TypeScript"),
    ("java script", "JavaScript"),
    ("javascript", "JavaScript"),
    ("node js", "Node.js"),
    ("node j s", "Node.js"),
    ("c plus plus", "C++"),
    ("c sharp", "C#"),
    ("a p i", "API"),
    ("api", "API"),
    ("s q l", "SQL"),
    ("sql", "SQL"),
    ("j s o n", "JSON"),
    ("json", "JSON"),
    ("html", "HTML"),
    ("css", "CSS"),
    ("n p m", "npm"),
];

fn command_line(input: &str) -> bool {
    let mut parts = input.split_whitespace();
    let Some(program) = parts.next() else {
        return false;
    };
    if program.starts_with(['$', '.', '/']) || program.contains('\\') {
        return true;
    }
    let Some(arg) = parts.next() else {
        return false;
    };
    if program.eq_ignore_ascii_case("git")
        && ["hub", "lab"]
            .iter()
            .any(|s| arg.trim_end_matches(punctuation).eq_ignore_ascii_case(s))
    {
        return false;
    }
    arg.starts_with('-')
        || [
            "git", "cargo", "rustup", "npm", "npx", "pnpm", "yarn", "pip", "python", "dotnet",
            "docker", "kubectl", "curl", "ssh", "cd", "ls",
        ]
        .iter()
        .any(|p| program.eq_ignore_ascii_case(p))
}

fn literal(token: &str) -> bool {
    token.contains(['/', '\\', '@', '_', '=', '`'])
        || token.starts_with("--")
        || token.trim_end_matches(punctuation).contains('.')
}

fn rule(entry: &str) -> Option<(&str, &str)> {
    let (from, to) = entry.split_once('=').unwrap_or((entry, entry));
    let (from, to) = (from.trim(), to.trim());
    if from.is_empty() || to.is_empty() || to.contains('=') || entry.chars().any(char::is_control) {
        return None;
    }
    Some((from, to))
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '’')
}

/// Return a byte boundary in the original speech, not the lowercased key:
/// Unicode case conversions need not have the same byte length.
fn phrase_len(input: &str, key: &str) -> Option<usize> {
    let mut rest = input;
    let mut key = key.chars().peekable();
    while let Some(c) = key.next() {
        let next = rest.chars().next()?;
        if c == ' ' && matches!(next, ' ' | '\t') {
            rest = rest.trim_start_matches([' ', '\t']);
            while key.next_if_eq(&' ').is_some() {}
        } else if c.eq_ignore_ascii_case(&next)
            || (!c.is_ascii() && c.to_lowercase().eq(next.to_lowercase()))
        {
            rest = &rest[next.len_utf8()..];
        } else {
            return None;
        }
    }
    (!rest.starts_with(word)).then_some(input.len() - rest.len())
}

fn replacement<'a>(input: &str, rules: &[(&str, &'a str)]) -> Option<(usize, &'a str)> {
    rules
        .iter()
        .filter_map(|&(key, value)| phrase_len(input, key).map(|len| (len, value)))
        .max_by_key(|&(len, _)| len)
}

fn sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '\n' | '\r')
}

fn punctuation(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | ',' | ':' | ';')
}

fn opener(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '“' | '‘')
}

fn closer(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '”' | '’')
}

/// Consume each match once. Replacement text is literal, even if it looks
/// like another alias or a spoken formatting command.
fn rewrite(raw: &str, vocabulary: &[String], polished: bool, left: Option<char>) -> String {
    let rules: Vec<_> = vocabulary.iter().filter_map(|entry| rule(entry)).collect();
    let mut input = raw.trim();
    let mut out = String::with_capacity(input.len() + 2);
    let mut space = false;
    while let Some(first) = input.chars().next() {
        if first.is_whitespace() {
            if first == '\n' || (first == '\r' && !input.starts_with("\r\n")) {
                out.push('\n');
            }
            space = true;
            input = &input[first.len_utf8()..];
            continue;
        }
        // Keep aliases and spoken punctuation out of URLs, filenames, flags
        // and identifiers. Only inspect a chunk once, at its first token.
        let literal = (space || out.is_empty())
            .then(|| &input[..input.find(char::is_whitespace).unwrap_or(input.len())])
            .filter(|chunk| literal(chunk));
        let custom = replacement(input, &rules)
            .filter(|(len, _)| literal.is_none_or(|chunk| *len >= chunk.len()))
            .or_else(|| literal.map(|chunk| (chunk.len(), chunk)))
            .or_else(|| replacement(input, DEVELOPER));
        let token = if let Some((len, term)) = custom {
            input = &input[len..];
            term
        } else if let Some((len, mark)) = replacement(input, SPOKEN) {
            // ASR may supply a second punctuation mark after a spoken one.
            input = input[len..].trim_start_matches(punctuation);
            if mark.starts_with(punctuation) && out.ends_with(mark) {
                out.truncate(out.len() - mark.len());
            } else if mark.starts_with(punctuation) && out.ends_with([',', '.']) {
                out.pop();
            }
            mark
        } else {
            let len = if word(first) {
                input.find(|c| !word(c)).unwrap_or(input.len())
            } else {
                first.len_utf8()
            };
            let token = &input[..len];
            input = &input[len..];
            if polished
                && ["um", "uh", "umm", "uhh"]
                    .iter()
                    .any(|s| token.eq_ignore_ascii_case(s))
            {
                input = input.trim_start_matches(',');
                continue;
            }
            token
        };
        let start = out.is_empty() && left.is_none_or(sentence_end)
            || out.ends_with('\n')
            || (space && out.ends_with(sentence_end));
        if space
            && !out.is_empty()
            && !out.ends_with(opener)
            && !out.ends_with('\n')
            && !token.starts_with(closer)
            && !token.starts_with(punctuation)
            && !token.starts_with('\n')
        {
            out.push(' ');
        }
        if polished && start && custom.is_none() && first.is_lowercase() && token.starts_with(first)
        {
            out.extend(first.to_uppercase());
            out.push_str(&token[first.len_utf8()..]);
        } else {
            out.push_str(token);
        }
        space = false;
    }
    out
}

fn separate(left: char, right: char) -> bool {
    (left.is_alphanumeric() || closer(left) || punctuation(left))
        && (right.is_alphanumeric() || opener(right))
}

/// Only the inserted range can be changed. Don't consume whitespace or
/// punctuation belonging to the document either side of the selection.
fn place(text: &mut String, (left, right): Edges, polished: bool) {
    if let Some(next) = right.filter(|&c| punctuation(c)) {
        if (text.ends_with('.') && !text.ends_with("..")) || text.ends_with(next) {
            text.pop();
        }
    } else if polished
        && right.is_none()
        && text.ends_with(char::is_alphanumeric)
        && !text.split_whitespace().next_back().is_some_and(literal)
    {
        text.push('.');
    }
    if let (Some(before), Some(first)) = (left, text.chars().next()) {
        if separate(before, first) {
            text.insert(0, ' ');
        }
    }
    if let (Some(last), Some(after)) = (text.chars().next_back(), right) {
        if separate(last, after) {
            text.push(' ');
        }
    }
}

#[cfg(test)]
mod tests;
