//! Read only literal fetch URLs. Never evaluate includes, rewrites, helpers or Git commands.

use url::Url;

/// Prefer origin. Without it, use a remote only if all fetch URLs agree.
pub(super) fn from_config(config: &str) -> Option<Url> {
    let mut remote = None;
    let mut has_origin = false;
    let mut origin = None;
    let mut other = None;
    for line in config.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.ends_with('\\') || line.contains('\0') {
            // A continued value could hide what looks like a new remote section.
            return None;
        }
        if line.starts_with('[') {
            remote = remote_name(line);
            has_origin |= remote == Some("origin");
            continue;
        }
        let Some(name) = remote else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("url") {
            continue;
        }
        let slot = if name == "origin" {
            &mut origin
        } else {
            &mut other
        };
        let page = value.trim();
        let page = page
            .strip_prefix('"')
            .and_then(|p| p.strip_suffix('"'))
            .unwrap_or(page);
        let page = project_page(page);
        match slot {
            None => *slot = Some(page),
            Some(previous) if *previous != page => *previous = None,
            _ => {}
        }
    }
    if has_origin { origin } else { other }.flatten()
}

fn remote_name(line: &str) -> Option<&str> {
    let header = line.strip_prefix('[')?.strip_suffix(']')?.trim();
    let (section, name) = header.split_once(char::is_whitespace)?;
    let name = name.trim().strip_prefix('"')?.strip_suffix('"')?;
    (section.eq_ignore_ascii_case("remote") && !name.is_empty() && !name.contains(['"', '\\']))
        .then_some(name)
}

/// Rebuild a web URL from a known forge and plain project components. Parsing the
/// original path as a URL first would silently normalize dot segments and slashes.
pub(super) fn project_page(remote: &str) -> Option<Url> {
    if remote.len() > 2048
        || !remote.bytes().all(|b| b.is_ascii_graphic())
        || remote.contains(['\\', '?', '#'])
    {
        return None;
    }
    let (host, path) = if let Some((scheme, rest)) = remote.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        if scheme.eq_ignore_ascii_case("https") {
            // Credentials from the local remote must never reach the browser or cache.
            let host = authority
                .split_once('@')
                .map_or(authority, |(_, host)| host);
            (host.strip_suffix(":443").unwrap_or(host), path)
        } else if scheme.eq_ignore_ascii_case("ssh") {
            let host = authority.strip_prefix("git@").unwrap_or(authority);
            let host = if host.eq_ignore_ascii_case("ssh.github.com:443") {
                "github.com"
            } else {
                host.strip_suffix(":22").unwrap_or(host)
            };
            (host, path)
        } else {
            return None;
        }
    } else {
        remote.strip_prefix("git@")?.split_once(':')?
    };
    let host = host.to_ascii_lowercase();
    let nested = match host.as_str() {
        "github.com" | "bitbucket.org" | "codeberg.org" => false,
        "gitlab.com" => true,
        _ => return None,
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    if path.ends_with(".git") {
        return None;
    }
    let (owner, rest) = path.split_once('/')?;
    if !nested && rest.contains('/') {
        return None;
    }
    if matches!(
        owner.to_ascii_lowercase().as_str(),
        "-" | "admin"
            | "api"
            | "apps"
            | "auth"
            | "dashboard"
            | "explore"
            | "groups"
            | "login"
            | "logout"
            | "oauth"
            | "orgs"
            | "organizations"
            | "projects"
            | "search"
            | "sessions"
            | "settings"
            | "users"
            | "workspace"
    ) {
        return None;
    }
    for part in path.split('/') {
        if part.len() > 255
            || !part.bytes().any(|b| b.is_ascii_alphanumeric())
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return None;
        }
    }
    Url::parse(&format!("https://{host}/{path}")).ok()
}
