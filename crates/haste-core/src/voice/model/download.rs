use super::{write_error, Locations, Pending, Verifier, BYTES, VERIFIER};
use crate::error::{Error, Result};
use crate::voice::MODEL_DOWNLOAD_URL;
use futures_util::StreamExt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

/// Explicit download only. Return the existing verified file (including a
/// shared one) without creating a client or writing a local copy if possible.
pub async fn ensure_model_downloaded(
    mut on_progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    static DOWNLOAD: Mutex<()> = Mutex::const_new(());
    let _download = DOWNLOAD.lock().await;
    let locations = Locations::current();
    let dest = locations.destination();
    let existing = tokio::task::spawn_blocking(|| super::resolve(None))
        .await
        .map_err(|e| Error::new(format!("model lookup failed: {e}")))?;
    if let Ok((key, _)) = existing {
        return Ok(key.path);
    }
    guard_destination(&locations, &dest)?;
    let (pending, file) = Pending::create(&dest)?;
    let mut file = tokio::fs::File::from_std(file);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Error::new(format!("http client: {e}")))?;
    let response = client
        .get(MODEL_DOWNLOAD_URL)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| {
            Error::with_fix(
                format!("Haste Voice model download failed: {}", e.without_url()),
                "check your internet connection and retry",
            )
        })?;
    if response.content_length().is_some_and(|n| n != BYTES) {
        return Err(Error::new("Unexpected Haste Voice model download size"));
    }
    let mut stream = response.bytes_stream();
    let mut downloaded = 0;
    let mut last_report = Instant::now();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|e| Error::new(format!("model download interrupted: {}", e.without_url())))?;
        downloaded += chunk.len() as u64;
        if downloaded > BYTES {
            return Err(Error::new("Haste Voice model download is too large"));
        }
        file.write_all(&chunk).await.map_err(write_error)?;
        if downloaded < BYTES && last_report.elapsed() >= Duration::from_millis(120) {
            on_progress(downloaded, Some(BYTES));
            last_report = Instant::now();
        }
    }
    file.flush().await.map_err(write_error)?;
    drop(file);
    let path = tokio::task::spawn_blocking(move || {
        let mut verifier = VERIFIER.lock().unwrap();
        publish(&locations, &pending.0, &mut verifier)?;
        let selection = locations.discover(&mut verifier);
        locations.remember(&selection);
        selection.into_model().map(|(key, _)| key.path)
    })
    .await
    .map_err(|e| Error::new(format!("model verification failed: {e}")))??;
    on_progress(downloaded, Some(BYTES));
    Ok(path)
}

fn guard_destination(locations: &Locations, dest: &Path) -> Result<()> {
    let dir = dest.parent().unwrap();
    let linked = |path: &Path| {
        path.symlink_metadata().is_ok_and(|meta| {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            }
            #[cfg(not(windows))]
            meta.is_symlink()
        })
    };
    // HASTE_DATA_DIR itself may point through a junction to another app.
    let resolved = dir.canonicalize().ok();
    let shared = locations.hex.iter().chain(&locations.hubs).any(|root| {
        dir.starts_with(root)
            || resolved.as_ref().is_some_and(|actual| {
                root.canonicalize()
                    .is_ok_and(|shared| actual.starts_with(shared))
            })
    });
    if linked(dir) || linked(dest) || shared {
        return Err(Error::with_fix(
            "Haste Voice cannot replace a shared model location",
            "choose a local model or use a separate Haste data directory",
        ));
    }
    Ok(())
}

pub(super) fn publish(
    locations: &Locations,
    pending: &Path,
    verifier: &mut Verifier,
) -> Result<()> {
    let dest = locations.destination();
    guard_destination(locations, &dest)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    let mut file = options.open(pending).map_err(write_error)?;
    verifier.verify(&mut file).map_err(|e| {
        Error::with_fix(
            format!("Downloaded model failed verification: {e}"),
            "check the connection and retry the download",
        )
    })?;
    // Another process or a manual selection may have supplied a valid file
    // during the download. Never replace it.
    if locations.discover(verifier).checked.is_err() {
        fs::rename(pending, dest).map_err(write_error)?;
        verifier.renamed(&file);
    }
    Ok(())
}
