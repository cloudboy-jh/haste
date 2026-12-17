//! Read-only discovery of compatible speech weights. Only an explicit locate,
//! reset or download can write anything, and only inside Haste's data directory.

mod download;
mod verify;

pub use download::ensure_model_downloaded;

use super::{ModelStatus, MODEL_DISPLAY_NAME, MODEL_FILENAME, MODEL_ID};
use crate::error::{Error, Result};
use crate::storage::{data_dir, HistoryEntry};
use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use verify::{Stamp, Verifier, BYTES, MISSING, SHA256};

const HF_REPO: &str = "models--handy-computer--parakeet-unified-en-0.6b-gguf";
const SELECTED: &str = "Selected local file";
const RECOVERY: &str =
    "locate NVIDIA Parakeet Unified English (0.6B Q8_0) in Settings or run `haste model download`";

// Serialize verification and selection changes, but never hold the UI snapshot
// lock over filesystem access, a hash, the native loader or a network request.
static VERIFIER: Mutex<Verifier> = Mutex::new(Verifier::new(BYTES, SHA256));
static STATUS: Mutex<Option<(PathBuf, ModelStatus)>> = Mutex::new(None);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ModelKey {
    pub path: PathBuf,
    stamp: Stamp,
}

impl ModelKey {
    pub fn bytes(&self) -> u64 {
        self.stamp.bytes
    }
}

struct Selection {
    path: PathBuf,
    source: &'static str,
    checked: Result<(File, Stamp), &'static str>,
}

impl Selection {
    fn status(&self) -> ModelStatus {
        let (source, size_bytes) = match &self.checked {
            Ok((_, stamp)) => (self.source, Some(stamp.bytes)),
            Err(problem) => (*problem, self.path.metadata().ok().map(|m| m.len())),
        };
        ModelStatus {
            id: MODEL_ID.into(),
            name: MODEL_DISPLAY_NAME.into(),
            installed: self.checked.is_ok(),
            path: self.path.display().to_string(),
            size_bytes,
            source: source.into(),
        }
    }

    fn error(&self, problem: &str) -> Error {
        Error::with_fix(
            format!("Haste Voice: {problem} at {}", self.path.display()),
            RECOVERY,
        )
    }

    fn into_model(self) -> Result<(ModelKey, File)> {
        match self.checked {
            Ok((file, stamp)) => Ok((
                ModelKey {
                    path: self.path,
                    stamp,
                },
                file,
            )),
            Err(problem) => Err(self.error(problem)),
        }
    }
}

struct Locations {
    data: PathBuf,
    hex: Option<PathBuf>,
    hubs: Vec<PathBuf>,
}

impl Locations {
    fn current() -> Self {
        let dir = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let local = dir("LOCALAPPDATA");
        let hubs = [
            dir("HF_HUB_CACHE"),
            dir("HUGGINGFACE_HUB_CACHE"),
            dir("HF_HOME").map(|p| p.join("hub")),
            dir("XDG_CACHE_HOME").map(|p| p.join("huggingface/hub")),
            env::home_dir().map(|p| p.join(".cache/huggingface/hub")),
            local.as_ref().map(|p| p.join("huggingface/hub")),
        ]
        .into_iter()
        .flatten()
        .collect();
        Self {
            data: data_dir(),
            hex: local.map(|p| p.join("hex/models")),
            hubs,
        }
    }

    fn preference(&self) -> PathBuf {
        self.data.join("voice-model.json")
    }

    fn destination(&self) -> PathBuf {
        self.data.join("models").join(MODEL_FILENAME)
    }

    fn candidates(&self) -> impl Iterator<Item = (PathBuf, &'static str)> + '_ {
        let selected = fs::read(self.preference())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<PathBuf>(&bytes).ok())
            .filter(|p| p.is_absolute());
        selected
            .into_iter()
            .map(|path| (path, SELECTED))
            .chain(local_files(self.data.join("models")).map(|p| (p, "Haste models")))
            .chain(
                self.hex
                    .iter()
                    .flat_map(|dir| local_files(dir.clone()))
                    .map(|p| (p, "Hex models")),
            )
            .chain(self.hubs.iter().flat_map(|hub| {
                let repo = hub.join(HF_REPO);
                // HF uses content-addressed blobs, or independent snapshot
                // files on Windows installations without symlink support.
                std::iter::once(repo.join("blobs").join(SHA256))
                    .chain(entries(repo.join("snapshots")).map(|p| p.join(MODEL_FILENAME)))
                    .map(|p| (p, "Hugging Face cache"))
            }))
    }

    fn discover(&self, verifier: &mut Verifier) -> Selection {
        let mut issue = None;
        for (path, source) in self.candidates() {
            let checked = verifier.open(&path);
            let found = Selection {
                path,
                source,
                checked,
            };
            if found.checked.is_ok() {
                return found;
            }
            if issue.is_none() && (source == SELECTED || !matches!(found.checked, Err(MISSING))) {
                issue = Some(found);
            }
        }
        issue.unwrap_or_else(|| Selection {
            path: self.destination(),
            source: MISSING,
            checked: Err(MISSING),
        })
    }

    fn locate(&self, path: &Path, verifier: &mut Verifier) -> Result<Selection> {
        let path = std::path::absolute(path)
            .map_err(|e| Error::new(format!("invalid model location: {e}")))?;
        let path = if path.is_dir() {
            local_files(path)
                .find(|p| verifier.open(p).is_ok())
                .ok_or_else(|| Error::with_fix("No compatible model in this folder", RECOVERY))?
        } else {
            path
        };
        let selection = Selection {
            checked: verifier.open(&path),
            path,
            source: SELECTED,
        };
        if let Err(problem) = selection.checked {
            return Err(selection.error(problem));
        }
        let body = serde_json::to_vec(&selection.path)
            .map_err(|e| Error::new(format!("cannot save this model path: {e}")))?;
        let dest = self.preference();
        let (pending, mut file) = Pending::create(&dest)?;
        file.write_all(&body).map_err(write_error)?;
        drop(file);
        fs::rename(&pending.0, &dest).map_err(write_error)?;
        Ok(selection)
    }

    fn reset(&self, verifier: &mut Verifier) -> Result<Selection> {
        match fs::remove_file(self.preference()) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(write_error(e)),
        }
        Ok(self.discover(verifier))
    }

    fn remember(self, selection: &Selection) -> ModelStatus {
        let status = selection.status();
        *STATUS.lock().unwrap() = Some((self.data, status.clone()));
        status
    }
}

fn entries(dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    // Delay even opening a directory until higher-priority candidates miss.
    std::iter::once_with(move || fs::read_dir(dir))
        .flatten()
        .flatten()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
}

fn local_files(dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    std::iter::once(dir.join(MODEL_FILENAME)).chain(entries(dir).filter(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
            && p.file_name().is_some_and(|n| n != MODEL_FILENAME)
    }))
}

/// The last discovery result. Run the first lookup on a worker thread.
pub fn model_status() -> ModelStatus {
    let data = data_dir();
    if let Some((root, status)) = STATUS.lock().unwrap().as_ref() {
        if *root == data {
            return status.clone();
        }
    }
    refresh_model_status()
}

/// Recheck external changes on a worker. Unchanged files are not hashed again.
pub fn refresh_model_status() -> ModelStatus {
    let locations = Locations::current();
    let mut verifier = VERIFIER.lock().unwrap();
    let selection = locations.discover(&mut verifier);
    locations.remember(&selection)
}

/// Validate the selected file before replacing the saved preference.
pub fn locate_model(path: &Path) -> Result<ModelStatus> {
    let locations = Locations::current();
    let mut verifier = VERIFIER.lock().unwrap();
    let selection = locations.locate(path, &mut verifier)?;
    Ok(locations.remember(&selection))
}

/// Forget only the selection, never the selected model.
pub fn use_automatic_model() -> Result<ModelStatus> {
    let locations = Locations::current();
    let mut verifier = VERIFIER.lock().unwrap();
    let selection = locations.reset(&mut verifier)?;
    Ok(locations.remember(&selection))
}

pub fn model_file_ready(path: &Path) -> bool {
    VERIFIER.lock().unwrap().open(path).is_ok()
}

pub(super) fn resolve(explicit: Option<PathBuf>) -> Result<(ModelKey, File)> {
    let mut verifier = VERIFIER.lock().unwrap();
    if let Some(path) = explicit {
        return Selection {
            checked: verifier.open(&path),
            path,
            source: SELECTED,
        }
        .into_model();
    }
    let locations = Locations::current();
    let selection = locations.discover(&mut verifier);
    locations.remember(&selection);
    selection.into_model()
}

struct Pending(PathBuf);

impl Pending {
    fn create(dest: &Path) -> Result<(Self, File)> {
        fs::create_dir_all(dest.parent().unwrap()).map_err(write_error)?;
        let path = dest.with_extension(format!("{}.partial", HistoryEntry::new_id()));
        let file = File::create_new(&path).map_err(write_error)?;
        Ok((Self(path), file))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_error(e: io::Error) -> Error {
    Error::with_fix(
        format!("could not save the Haste Voice model or location: {e}"),
        "check available space and write permissions in Haste's data directory",
    )
}

#[cfg(test)]
mod tests;
