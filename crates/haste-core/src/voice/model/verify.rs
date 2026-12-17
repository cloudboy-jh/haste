use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::time::SystemTime;

// Git LFS object at MODEL_DOWNLOAD_URL's pinned revision. Identity covers the
// GGUF header, architecture, quantization, vocabulary and all tensor data.
pub(super) const BYTES: u64 = 731_357_568;
pub(super) const SHA256: &str = "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stamp {
    pub bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u32, u32, u32, i64),
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self {
            bytes: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
            },
            #[cfg(windows)]
            identity: {
                use std::os::windows::io::AsRawHandle;
                use windows_sys::Win32::Storage::FileSystem::{
                    FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
                    BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
                };
                let mut id = BY_HANDLE_FILE_INFORMATION::default();
                let mut times = FILE_BASIC_INFO::default();
                let handle = file.as_raw_handle();
                // SAFETY: the borrowed file owns the handle for both calls; each
                // output buffer has the Windows type and size the API expects.
                unsafe {
                    if GetFileInformationByHandle(handle, &mut id) == 0
                        || GetFileInformationByHandleEx(
                            handle,
                            FileBasicInfo,
                            std::ptr::from_mut(&mut times).cast(),
                            size_of::<FILE_BASIC_INFO>() as u32,
                        ) == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
                (
                    id.dwVolumeSerialNumber,
                    id.nFileIndexHigh,
                    id.nFileIndexLow,
                    times.ChangeTime,
                )
            },
        })
    }
}

pub(super) const MISSING: &str = "Model not found";
const INVALID: &str = "Incompatible or damaged model";
const UNREADABLE: &str = "Cannot read model";

pub(super) struct Verifier {
    bytes: u64,
    sha256: &'static str,
    // Cache both outcomes, including a corrupt file ahead of a valid shared
    // one. Never trust a persisted digest or a path, size or mtime alone.
    checked: BTreeMap<Stamp, bool>,
}

impl Verifier {
    pub const fn new(bytes: u64, sha256: &'static str) -> Self {
        Self {
            bytes,
            sha256,
            checked: BTreeMap::new(),
        }
    }

    pub fn open(&mut self, path: &Path) -> Result<(File, Stamp), &'static str> {
        let meta = fs::metadata(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => MISSING,
            _ => UNREADABLE,
        })?;
        if !meta.is_file() || meta.len() != self.bytes {
            return Err(INVALID);
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
            options.share_mode(FILE_SHARE_READ);
        }
        let mut file = options.open(path).map_err(|_| UNREADABLE)?;
        let stamp = self.verify(&mut file)?;
        Ok((file, stamp))
    }

    pub fn verify(&mut self, file: &mut File) -> Result<Stamp, &'static str> {
        let stamp = Stamp::read(file).map_err(|_| UNREADABLE)?;
        if stamp.bytes != self.bytes {
            return Err(INVALID);
        }
        if let Some(valid) = self.checked.get(&stamp) {
            return valid.then_some(stamp).ok_or(INVALID);
        }
        let mut hash = Sha256::new();
        let mut buf = vec![0; 256 * 1024];
        loop {
            let count = file.read(&mut buf).map_err(|_| UNREADABLE)?;
            if count == 0 {
                break;
            }
            hash.update(&buf[..count]);
        }
        if Stamp::read(file).map_err(|_| UNREADABLE)? != stamp {
            return Err("Model changed during verification");
        }
        let mut digest = String::with_capacity(64);
        for byte in hash.finalize() {
            write!(digest, "{byte:02x}").unwrap();
        }
        let valid = digest == self.sha256;
        self.checked.insert(stamp, valid);
        valid.then_some(stamp).ok_or(INVALID)
    }

    // Renaming a verified download changes its change time, not its contents.
    // Read the new stamp from the same open file, never the destination path.
    pub fn renamed(&mut self, file: &File) {
        if let Ok(stamp) = Stamp::read(file) {
            self.checked.insert(stamp, true);
        }
    }
}
