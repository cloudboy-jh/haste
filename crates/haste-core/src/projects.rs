//! On-demand local project discovery. No Git process, network lookup or browser fallback.

use crate::error::{Error, Result};
use crate::storage::Settings;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::Url;

mod discovery;
mod remote;
#[cfg(test)]
mod tests;

pub use discovery::validate_root;
pub const MAX_ROOTS: usize = 16;

/// For comparing aliases in Settings. An invalid name has no key.
pub fn alias_key(name: &str) -> String {
    spoken_key(name).unwrap_or_default()
}

fn spoken_key(name: &str) -> Option<String> {
    if name.len() > 255
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
    {
        return None;
    }
    let key: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    (!key.is_empty()).then_some(key)
}

fn alias_page(raw: &str) -> Option<Url> {
    let url = raw.trim();
    // Unlike existing Git configs, user-entered aliases must not carry tokens.
    if url
        .split_once("://")
        .is_some_and(|(scheme, rest)| scheme.eq_ignore_ascii_case("https") && rest.contains('@'))
    {
        return None;
    }
    remote::project_page(url)
}

/// Return the credential-free HTTPS project page to persist, never the input remote.
pub fn validate_alias(name: &str, url: &str) -> Result<String> {
    spoken_key(name).ok_or_else(|| {
        Error::new("Use a repo name with letters or numbers, spaces, dots, hyphens or underscores.")
    })?;
    alias_page(url)
        .map(Into::into)
        .ok_or_else(|| {
            Error::new(
                "Use a GitHub, GitLab, Bitbucket or Codeberg project URL without credentials (HTTPS or Git SSH).",
            )
        })
}

#[derive(Default)]
struct Index {
    pages: Vec<Url>,
    // A collision remains ambiguous regardless of directory enumeration order.
    names: HashMap<String, Option<usize>>,
}

impl Index {
    fn add(&mut self, key: String, page: usize) {
        let entry = self.names.entry(key).or_insert(Some(page));
        if let Some(existing) = *entry {
            if existing != page
                && !self.pages[existing]
                    .as_str()
                    .eq_ignore_ascii_case(self.pages[page].as_str())
            {
                *entry = None;
            }
        }
    }

    fn repository(&mut self, folder: Option<&str>, page: Url) {
        let id = self.pages.len();
        self.pages.push(page);
        if let Some(key) = self.pages[id]
            .path_segments()
            .and_then(|mut s| s.next_back())
            .and_then(spoken_key)
        {
            self.add(key, id);
        }
        if let Some(key) = folder.and_then(spoken_key) {
            self.add(key, id);
        }
    }

    fn aliases(settings: &Settings) -> Self {
        let mut index = Self::default();
        for (name, url) in &settings.repo_aliases {
            let Some(key) = spoken_key(name) else {
                continue;
            };
            if let Some(page) = alias_page(url) {
                index.pages.push(page);
                index.add(key, index.pages.len() - 1);
            } else {
                // A broken explicit mapping must not fall through to a different repo.
                index.names.insert(key, None);
            }
        }
        index
    }

    fn lookup(&self, key: &str, name: &str) -> Result<Url> {
        match self.names.get(key) {
            Some(Some(i)) => Ok(self.pages[*i].clone()),
            Some(None) => Err(Error::with_fix(
                format!("“{name}” doesn't identify a single repo."),
                "Set a unique repo alias in Settings.",
            )),
            None => Err(Error::with_fix(
                format!("Couldn't find a repo for “{name}”."),
                "Add its project folder or a repo alias in Settings.",
            )),
        }
    }
}

struct Snapshot {
    refreshed: Instant,
    cwd: Option<PathBuf>,
    roots: Vec<String>,
    index: Index,
}

fn with_discovery<T>(settings: &Settings, use_index: impl FnOnce(&Index) -> T) -> T {
    static CACHE: Mutex<Option<Snapshot>> = Mutex::new(None);
    let roots = &settings.project_roots[..settings.project_roots.len().min(MAX_ROOTS)];
    let cwd = std::env::current_dir().ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(snapshot) = cache.as_ref() {
        if snapshot.cwd == cwd
            && snapshot.roots == roots
            && snapshot.refreshed.elapsed() < Duration::from_secs(30)
        {
            return use_index(&snapshot.index);
        }
    }
    let index = discovery::discover(cwd.as_deref(), roots);
    let snapshot = cache.insert(Snapshot {
        refreshed: Instant::now(),
        cwd,
        roots: roots.to_vec(),
        index,
    });
    use_index(&snapshot.index)
}

/// Resolve every name before opening any tabs. Explicit aliases take precedence.
pub fn resolve(names: &[String], settings: &Settings) -> Result<Vec<Url>> {
    if names.is_empty() {
        return Err(Error::new("Name a repo to open."));
    }
    let aliases = Index::aliases(settings);
    let keys = names
        .iter()
        .map(|name| spoken_key(name).ok_or_else(|| Error::new("Invalid spoken repo name.")))
        .collect::<Result<Vec<_>>>()?;
    let resolve_all = |projects: &Index| {
        keys.iter()
            .zip(names)
            .map(|(key, name)| {
                let source = if aliases.names.contains_key(key) {
                    &aliases
                } else {
                    projects
                };
                source.lookup(key, name)
            })
            .collect()
    };
    if keys.iter().all(|k| aliases.names.contains_key(k)) {
        resolve_all(&aliases)
    } else {
        with_discovery(settings, resolve_all)
    }
}

/// Number of distinct project pages, not the number of ways to say their names.
pub fn count(settings: &Settings) -> usize {
    let aliases = Index::aliases(settings);
    with_discovery(settings, |projects| {
        projects
            .pages
            .iter()
            .chain(&aliases.pages)
            .collect::<HashSet<_>>()
            .len()
    })
}
