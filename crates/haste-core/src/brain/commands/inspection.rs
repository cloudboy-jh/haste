//! Match a whole question about this computer. Never turn an app-specific,
//! historical or remote measurement into a reading from the local machine.
use super::Report;

fn machine(text: &str) -> bool {
    let name = ["my ", "this ", "the "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix));
    matches!(
        name,
        Some("machine" | "computer" | "desktop" | "laptop" | "system")
    ) || matches!(name, Some("mac" | "macbook"))
        || cfg!(windows) && matches!(name, Some("pc" | "windows pc"))
}

pub(super) fn on_device(text: &str) -> &str {
    text.rsplit_once(" on ")
        .filter(|(_, target)| machine(target))
        .map_or(text, |(body, _)| body)
}

fn subject(text: &str) -> &str {
    let text = ["whats ", "what is ", "how is ", "hows ", "give me "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    // Apostrophes have been removed: “this Mac’s CPU usage” → “this macs cpu usage”.
    let text = text
        .match_indices("s ")
        .find_map(|(i, _)| machine(&text[..i]).then_some(&text[i + 2..]))
        .unwrap_or(text);
    let text = text
        .strip_prefix("my ")
        .or_else(|| text.strip_prefix("the "))
        .unwrap_or(text);
    text.strip_prefix("current ").unwrap_or(text)
}

pub(super) fn reading(text: &str, explicit: bool) -> Option<Report> {
    use Report::*;
    if !explicit
        && ["what is ", "whats "].iter().any(|prefix| {
            text.strip_prefix(prefix).is_some_and(|term| {
                matches!(
                    term,
                    "ram"
                        | "cpu"
                        | "memory"
                        | "storage"
                        | "network"
                        | "uptime"
                        | "battery"
                        | "disk space"
                )
            })
        })
    {
        return None;
    }
    if let Some(body) = text.strip_prefix("how long has ") {
        let (target, state) = body.split_once(" been ")?;
        let state = state.strip_suffix(" for").unwrap_or(state);
        return (machine(target)
            && matches!(state, "up" | "on" | "running" | "turned on" | "powered on"))
        .then_some(Uptime);
    }
    if let Some(target) = text
        .strip_prefix("how long since ")
        .and_then(|s| s.strip_suffix(" restarted"))
    {
        return machine(target).then_some(Uptime);
    }
    if let Some(body) = text.strip_prefix("how much ") {
        let body = body
            .strip_prefix("free ")
            .or_else(|| body.strip_prefix("available "))
            .or_else(|| body.strip_prefix("of my "))
            .unwrap_or(body);
        let (metric, rest) = [
            "disk space",
            "storage space",
            "space",
            "storage",
            "ram",
            "memory",
            "cpu",
            "battery life",
            "battery",
        ]
        .into_iter()
        .find_map(|name| Some((name, body.strip_prefix(name)?.strip_prefix(' ')?)))?;
        let usage = matches!(
            rest,
            "is in use" | "am i using" | "is being used" | "is used"
        ) || rest
            .strip_prefix("is ")
            .and_then(|s| s.strip_suffix(" using"))
            .is_some_and(machine);
        let available = matches!(
            rest,
            "is free"
                | "is available"
                | "is left"
                | "is remaining"
                | "do i have"
                | "do i have free"
                | "do i have left"
                | "do i have available"
                | "do i have remaining"
        ) || rest
            .strip_prefix("does ")
            .and_then(|s| s.strip_suffix(" have"))
            .is_some_and(machine);
        return match metric {
            "cpu" if usage => Some(Cpu),
            "ram" | "memory" if available || usage => Some(Memory),
            "space" | "storage" | "disk space" | "storage space" if available || usage => {
                Some(Storage)
            }
            "battery" | "battery life" if available => Some(Battery),
            _ => None,
        };
    }
    if let Some(body) = text.strip_prefix("is ") {
        if let Some((target, "connected" | "online")) = body.rsplit_once(' ') {
            return machine(target).then_some(Network);
        }
    }
    match subject(text) {
        "uptime"
        | "up time"
        | "system uptime"
        | "system up time"
        | "machine uptime"
        | "computer uptime"
        | "how long since the last reboot"
        | "how long since the last restart" => Some(Uptime),
        "cpu" | "cpu usage" | "cpu utilization" | "cpu utilisation" | "cpu load"
        | "processor usage" | "cpu activity" => Some(Cpu),
        "memory" | "memory usage" | "ram" | "ram usage" | "available memory" | "free memory"
        | "memory use" | "system memory" => Some(Memory),
        "storage"
        | "storage usage"
        | "available storage"
        | "storage space"
        | "free space"
        | "disk usage"
        | "disk space"
        | "free disk space"
        | "available disk space"
        | "disk space left" => Some(Storage),
        "network"
        | "network status"
        | "network connection"
        | "connection status"
        | "am i connected"
        | "am i online"
        | "internet connection"
        | "internet status" => Some(Network),
        "battery" | "battery status" | "battery level" | "battery percentage" | "battery at"
        | "battery life" | "battery charge" => Some(Battery),
        _ => None,
    }
}

// Reserve hardware measurements we cannot verify. A general question like
// “What is RAM?” or a how-to is not permission to inspect this computer.
pub(crate) fn measurement(text: &str) -> bool {
    let first = text.split_ascii_whitespace().next().unwrap_or_default();
    if !matches!(
        first,
        "what"
            | "what's"
            | "what’s"
            | "whats"
            | "which"
            | "how"
            | "is"
            | "are"
            | "when"
            | "check"
            | "show"
            | "tell"
            | "give"
            | "list"
            | "measure"
            | "get"
            | "read"
            | "why"
            | "do"
            | "does"
            | "whens"
            | "whys"
            | "hows"
    ) || [
        "how do i ",
        "how can i ",
        "how to ",
        "what does ",
        "what is a ",
        "what is an ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
    {
        return false;
    }
    if [
        "network logs",
        "network requests",
        "network tab",
        "network errors",
        "memory leak",
    ]
    .iter()
    .any(|term| text.contains(term))
    {
        return false;
    }
    let mut scoped = matches!(
        first,
        "check" | "show" | "list" | "measure" | "get" | "read"
    ) || text.contains(" usage")
        || text.contains(" speed")
        || text.contains(" temperature")
        || text.contains(" do i have")
        || text.contains(" do we have");
    let mut metric = false;
    for word in text.split_ascii_whitespace() {
        match word {
            "my" | "this" | "current" | "currently" | "our" | "now" | "left" | "remaining"
            | "using" | "available" | "free" | "running" => scoped = true,
            "cpu" | "gpu" | "ram" | "memory" | "processor" | "disk" | "storage" | "uptime"
            | "battery" | "temperature" | "thermals" | "fan" | "fans" | "network" | "bandwidth"
            | "wifi" | "wi-fi" | "ping" | "latency" | "swap" | "reboot" | "restarted" | "boot"
            | "booted" | "ssd" | "vram" | "hardware" | "ip" | "overheating" | "cores"
            | "bluetooth" => metric = true,
            _ => {}
        }
    }
    scoped && metric
}
