use super::{application, Entry, Event};
use crate::error::{Error, Result};
use crate::storage::{now_unix_ms, Settings};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const DAY_MS: u64 = 86_400_000;
pub(super) const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub(super) struct Store {
    dir: PathBuf,
}

impl Store {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    // Lock a stable sidecar, not the file being atomically replaced. Every
    // process (including the CLI) acquires a fresh handle for each operation.
    fn locked<T>(&self, operation: impl FnOnce(&Path) -> io::Result<T>) -> Result<T> {
        let run = || {
            fs::create_dir_all(&self.dir)?;
            let lock = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.dir.join("events.lock"))?;
            lock.lock()?;
            let path = self.dir.join("events.jsonl");
            // A crash during compaction can leave a second copy of old data.
            remove(&path.with_extension("tmp"))?;
            operation(&path)
        };
        run().map_err(|e| Error::new(format!("could not access local statistics: {e}")))
    }

    pub(super) fn clear(&self) -> Result<()> {
        self.locked(remove)
    }

    pub(super) fn load(&self, settings: &Settings) -> Result<Vec<Entry<'static>>> {
        self.locked(|path| read_retained(path, settings, now_unix_ms(), MAX_BYTES))
    }

    pub(super) fn append(&self, settings: &Settings, event: Event<'_>) -> Result<()> {
        if settings.retention_days == 0 {
            return self.clear();
        }
        if !settings.statistics {
            return Ok(());
        }
        self.locked(|path| {
            let now = now_unix_ms();
            let mut line =
                serde_json::to_vec(&Entry { at_ms: now, event }).map_err(io::Error::other)?;
            line.push(b'\n');
            let size = line.len() as u64;
            if size > MAX_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "task statistics exceed storage limit",
                ));
            }
            // Normal appends only inspect the oldest entry and the final byte.
            // Compact in batches near the cap, not once per new dictation.
            let limit = MAX_BYTES - size;
            if !can_append(path, settings, now, limit)? {
                read_retained(path, settings, now, limit.min(MAX_BYTES * 3 / 4))?;
            }
            File::options()
                .create(true)
                .append(true)
                .open(path)?
                .write_all(&line)
        })
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn retained(entry: &Entry<'_>, settings: &Settings, now: u64) -> bool {
    entry.at_ms <= now && now - entry.at_ms < u64::from(settings.retention_days) * DAY_MS
}

fn can_append(path: &Path, settings: &Settings, now: u64, limit: u64) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        result => result?,
    };
    let size = file.metadata()?.len();
    if size == 0 || size > limit {
        return Ok(size == 0);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    if last != [b'\n'] {
        return Ok(false);
    }
    file.rewind()?;
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line)?;
    Ok(serde_json::from_slice::<Entry>(&line).is_ok_and(|first| retained(&first, settings, now)))
}

fn read_retained(
    path: &Path,
    settings: &Settings,
    now: u64,
    limit: u64,
) -> io::Result<Vec<Entry<'static>>> {
    if settings.retention_days == 0 || limit == 0 {
        remove(path)?;
        return Ok(Vec::new());
    }
    let mut file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let size = file.metadata()?.len();
    let mut changed = size > limit;
    if changed {
        file.seek(SeekFrom::Start(size - limit - 1))?;
    }
    let mut reader = BufReader::new(file);
    if changed {
        reader.skip_until(b'\n')?;
    }
    let mut entries = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let Ok(mut entry) = serde_json::from_slice::<Entry>(&line) else {
            changed = true;
            continue;
        };
        if !retained(&entry, settings, now) {
            changed = true;
            continue;
        }
        changed |= !line.ends_with(b"\n");
        if let Event::Task { app, .. } = &mut entry.event {
            let clean = app.as_deref().and_then(|s| application(s, settings));
            if *app != clean {
                *app = clean;
                changed = true;
            }
        }
        entries.push(entry);
    }
    drop(reader);
    if changed {
        replace(path, &entries)?;
    }
    Ok(entries)
}

fn replace(path: &Path, entries: &[Entry<'_>]) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    let write = || {
        let mut writer = BufWriter::new(File::create_new(&temp)?);
        for entry in entries {
            serde_json::to_writer(&mut writer, entry).map_err(io::Error::other)?;
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
        drop(writer);
        fs::rename(&temp, path)
    };
    let result = write();
    if result.is_err() {
        let _ = remove(&temp);
    }
    result
}
