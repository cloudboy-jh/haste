use super::learning::{MAX_SEQUENCES, MAX_SIGHTINGS};
use super::{Book, MAX_SKILLS, MAX_STEPS, MAX_STEP_BYTES};
use crate::error::{Error, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

const FILE: &str = "skills.json";
const MAX_BYTES: u64 = 1024 * 1024;

fn io_error(e: io::Error) -> Error {
    Error::new(format!("could not access local skills: {e}"))
}

fn invalid() -> Error {
    Error::new("invalid or oversized local skills file")
}

fn bounded(commands: &[String]) -> bool {
    (1..=MAX_STEPS).contains(&commands.len()) && commands.iter().all(|s| s.len() <= MAX_STEP_BYTES)
}

pub(super) fn read(dir: &Path) -> Result<Book> {
    let file = match File::open(dir.join(FILE)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Book::default()),
        Err(e) => return Err(io_error(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid());
    }
    let book: Book = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if book.skills.len() > MAX_SKILLS
        || book.observations.len() > MAX_SEQUENCES
        || book
            .skills
            .iter()
            .any(|s| s.name.chars().count() > 48 || !bounded(&s.commands))
        || book
            .observations
            .iter()
            .any(|o| !bounded(&o.commands) || !(1..=MAX_SIGHTINGS).contains(&o.times.len()))
    {
        return Err(invalid());
    }
    Ok(book)
}

fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Serialize CLI and desktop read-modify-writes on a stable file, not on the
/// snapshot replaced by rename. Readers always see a complete snapshot.
pub(super) fn update<T>(
    dir: &Path,
    change: impl FnOnce(&mut Book) -> Result<(T, bool)>,
) -> Result<T> {
    fs::create_dir_all(dir).map_err(io_error)?;
    let lock = private_file()
        .create(true)
        .truncate(false)
        .open(dir.join("skills.lock"))
        .map_err(io_error)?;
    lock.lock().map_err(io_error)?;
    let mut book = read(dir)?;
    let (result, changed) = change(&mut book)?;
    if changed {
        let bytes = serde_json::to_vec(&book).map_err(|_| invalid())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid());
        }
        let temp = dir.join("skills.tmp");
        // The exclusive lock makes a leftover temporary file a stale write.
        if let Err(e) = fs::remove_file(&temp) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(io_error(e));
            }
        }
        let mut file = private_file()
            .create_new(true)
            .open(&temp)
            .map_err(io_error)?;
        let write = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(e) = write.and_then(|()| fs::rename(&temp, dir.join(FILE))) {
            let _ = fs::remove_file(temp);
            return Err(io_error(e));
        }
    }
    Ok(result)
}
