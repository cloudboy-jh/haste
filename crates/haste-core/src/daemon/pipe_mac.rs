//! Private Mac host transport. Only the holder of daemon.lock publishes or
//! removes a socket; discovery never changes another process's endpoint.
use crate::error::{Error, Result};
use crate::storage;
use core_foundation::{
    base::{CFType, TCFType},
    data::CFData,
    dictionary::CFDictionary,
    string::CFString,
};
use core_foundation_sys::{base::CFTypeRef, dictionary::CFDictionaryRef, string::CFStringRef};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fmt::Write;
use std::fs::{self, File, Metadata, TryLockError};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::ptr;
use tokio::net::{UnixListener, UnixStream};

// mach/message.h: audit_token_t is eight unsigned ints. Keep its contents
// opaque; both libproc and Security can check the process incarnation for us.
#[repr(C, align(4))]
struct AuditToken([u8; 32]);

#[link(name = "System")]
extern "C" {
    fn proc_pidpath_audittoken(token: *mut AuditToken, buffer: *mut u8, size: u32) -> i32;
}

#[link(name = "Security", kind = "framework")]
extern "C" {
    static kSecGuestAttributeAudit: CFStringRef;
    fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> i32;
    fn SecCodeCopyGuestWithAttributes(
        host: CFTypeRef,
        attributes: CFDictionaryRef,
        flags: u32,
        guest: *mut CFTypeRef,
    ) -> i32;
    fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> i32;
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

type FileId = (u64, u64);

fn id(meta: &Metadata) -> FileId {
    (meta.dev(), meta.ino())
}

fn verified(stream: &UnixStream, executable: FileId) -> bool {
    if !stream.peer_cred().is_ok_and(|cred| cred.uid() == uid()) {
        return false;
    }
    let mut token = AuditToken([0; 32]);
    let mut len = size_of_val(&token) as libc::socklen_t;
    let mut path = [0; 4096];
    // SAFETY: both calls write to sized, live buffers. Never resolve a bare
    // PID, which could have been reused between the two calls.
    let n = unsafe {
        if libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERTOKEN,
            (&mut token as *mut AuditToken).cast(),
            &mut len,
        ) != 0
            || len as usize != size_of_val(&token)
        {
            return false;
        }
        proc_pidpath_audittoken(&mut token, path.as_mut_ptr(), path.len() as u32)
    };
    if n <= 0
        || !fs::metadata(OsStr::from_bytes(&path[..n as usize])).is_ok_and(|m| id(&m) == executable)
    {
        return false;
    }
    // A matching file on disk alone doesn't identify the running image after
    // a rename or update. Validate the guest against the kernel, then compare
    // the signed SecCode objects (CFEqual compares their CodeDirectory hashes).
    // SAFETY: successful Copy calls return owned CF references.
    unsafe {
        let key = CFString::wrap_under_get_rule(kSecGuestAttributeAudit);
        let attributes = CFDictionary::from_CFType_pairs(&[(key, CFData::from_buffer(&token.0))]);
        let mut guest = ptr::null();
        if SecCodeCopyGuestWithAttributes(
            ptr::null(),
            attributes.as_concrete_TypeRef(),
            0,
            &mut guest,
        ) != 0
        {
            return false;
        }
        let guest = CFType::wrap_under_create_rule(guest);
        let mut own = ptr::null();
        SecCodeCheckValidity(guest.as_CFTypeRef(), 0, ptr::null()) == 0
            && SecCodeCopySelf(0, &mut own) == 0
            && guest == CFType::wrap_under_create_rule(own)
    }
}

fn local(err: io::Error) -> Error {
    Error::new(format!("Could not access the local Haste host: {err}"))
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(local(e)),
    }
}

struct Endpoint {
    path: PathBuf,
    lock: PathBuf,
}

fn endpoint() -> io::Result<Endpoint> {
    // Even with a ten-digit UID this is 99 bytes, below sun_path[104].
    let root = PathBuf::from(format!("/private/tmp/haste-host-{}", uid()));
    Endpoint::new(root, &storage::data_dir(), &storage::keychain_service())
}

impl Endpoint {
    fn new(mut root: PathBuf, profile: &Path, service: &str) -> io::Result<Self> {
        let mut profile = profile.canonicalize()?;
        let mut hash = Sha256::new();
        hash.update(service.as_bytes());
        hash.update([0]);
        hash.update(profile.as_os_str().as_bytes());
        let mut name = String::with_capacity(64);
        for byte in hash.finalize() {
            write!(name, "{byte:02x}").unwrap();
        }
        root.push(name);
        profile.push("daemon.lock");
        Ok(Self {
            path: root,
            lock: profile,
        })
    }

    fn directory(&self) -> &Path {
        self.path.parent().unwrap()
    }

    fn check_directory(&self) -> io::Result<()> {
        let dir = self.directory().symlink_metadata()?;
        if !dir.is_dir() || dir.uid() != uid() || dir.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "the host folder is not private to this user",
            ));
        }
        Ok(())
    }

    fn socket_id(&self) -> io::Result<FileId> {
        let meta = self.path.symlink_metadata()?;
        if !meta.file_type().is_socket() || meta.uid() != uid() {
            return Err(io::Error::other("unexpected file at the host socket path"));
        }
        Ok(id(&meta))
    }

    fn listen(self) -> Result<Listener> {
        let executable = std::env::current_exe().map_err(local)?;
        let executable_id = id(&executable.metadata().map_err(local)?);
        match fs::DirBuilder::new().mode(0o700).create(self.directory()) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(local(e)),
        }
        self.check_directory().map_err(local)?;
        if let Some(stale) = optional(self.socket_id())? {
            // The host already owns daemon.lock. Still refuse to displace a
            // responding listener, a symlink, or anything that changed here.
            match std::os::unix::net::UnixStream::connect(&self.path) {
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => (),
                Err(e) => return Err(local(e)),
                Ok(_) => return Err(Error::new("The local Haste host is already running.")),
            }
            if self.socket_id().map_err(local)? != stale {
                return Err(Error::new("The local Haste socket changed."));
            }
            fs::remove_file(&self.path).map_err(local)?;
        }
        let socket = UnixListener::bind(&self.path).map_err(local)?;
        let listener = Listener {
            socket,
            socket_id: self.socket_id().map_err(local)?,
            endpoint: self,
            executable,
            executable_id,
        };
        fs::set_permissions(&listener.endpoint.path, fs::Permissions::from_mode(0o600))
            .map_err(local)?;
        Ok(listener)
    }

    async fn connect(&self) -> Result<Option<UnixStream>> {
        if optional(self.check_directory().and_then(|()| self.socket_id()))?.is_none() {
            return Ok(None);
        }
        let stream = match UnixStream::connect(&self.path).await {
            Ok(stream) => stream,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                // Darwin also returns ECONNREFUSED for a full listen queue.
                // Only a free profile lease makes a refused socket stale.
                let Some(lock) = optional(File::open(&self.lock))? else {
                    return Ok(None);
                };
                return match lock.try_lock_shared() {
                    Ok(()) => Ok(None),
                    Err(TryLockError::WouldBlock) => {
                        Err(Error::new("The local Haste host is busy."))
                    }
                    Err(TryLockError::Error(e)) => Err(local(e)),
                };
            }
            Err(e) => return Err(local(e)),
        };
        let executable = std::env::current_exe()
            .and_then(fs::metadata)
            .map_err(local)?;
        if !verified(&stream, id(&executable)) {
            return Err(Error::new(
                "Could not verify that the local host is running this copy of Haste.",
            ));
        }
        Ok(Some(stream))
    }
}

pub(super) struct Listener {
    socket: UnixListener,
    endpoint: Endpoint,
    socket_id: FileId,
    executable: PathBuf,
    executable_id: FileId,
}

impl Drop for Listener {
    fn drop(&mut self) {
        if self.endpoint.socket_id().ok() == Some(self.socket_id) {
            let _ = fs::remove_file(&self.endpoint.path);
        }
    }
}

impl Listener {
    pub(super) fn replaced(&self) -> bool {
        match self.executable.metadata() {
            Ok(meta) => id(&meta) != self.executable_id,
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        }
    }

    pub(super) async fn accept(&self) -> Result<UnixStream> {
        loop {
            match self.socket.accept().await {
                Ok((stream, _)) if verified(&stream, self.executable_id) => return Ok(stream),
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => (),
                Err(e) => return Err(local(e)),
            }
        }
    }
}

/// Called after daemon::start acquires the exclusive profile lease.
pub(super) fn listen() -> Result<Listener> {
    endpoint().map_err(local)?.listen()
}

pub(super) async fn connect() -> Result<Option<UnixStream>> {
    match optional(endpoint())? {
        Some(endpoint) => endpoint.connect().await,
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn canonical_profiles_are_private_and_accept_concurrent_clients() {
        let temp = tempfile::tempdir_in("/private/tmp").unwrap();
        let profile = temp.path().join("long-profile".repeat(12));
        fs::create_dir(&profile).unwrap();
        let alias = temp.path().join("alias");
        symlink(&profile, &alias).unwrap();
        let endpoint =
            |dir: &Path, service| Endpoint::new(temp.path().join("ipc"), dir, service).unwrap();
        let client = endpoint(&alias, "haste");
        assert!(client.connect().await.unwrap().is_none());
        let lock = File::create(&client.lock).unwrap();
        lock.try_lock().unwrap();
        let host = endpoint(&profile, "haste").listen().unwrap();
        assert!(!host.replaced());
        assert_eq!(client.path.metadata().unwrap().mode() & 0o777, 0o600);
        for other in [
            endpoint(&profile, "haste.dev"),
            endpoint(temp.path(), "haste"),
        ] {
            assert!(other.connect().await.unwrap().is_none());
        }
        let (a, b) = tokio::join!(client.connect(), client.connect());
        let (_a, _b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
        for _ in 0..2 {
            let stream = timeout(Duration::from_secs(3), host.accept())
                .await
                .unwrap()
                .unwrap();
            assert!(!verified(&stream, id(&profile.metadata().unwrap())));
        }
        assert!(endpoint(&profile, "haste").listen().is_err());
        drop(host);
        assert!(!client.path.exists());
    }

    #[tokio::test]
    async fn only_the_lease_holder_recovers_a_dead_socket() {
        let temp = tempfile::tempdir_in("/private/tmp").unwrap();
        let endpoint = || Endpoint::new(temp.path().join("ipc"), temp.path(), "haste").unwrap();
        let client = endpoint();
        let lock = File::create(&client.lock).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(client.directory())
            .unwrap();
        drop(UnixListener::bind(&client.path).unwrap());
        let stale = client.socket_id().unwrap();
        assert!(client.connect().await.unwrap().is_none());
        lock.try_lock().unwrap();
        assert!(client.connect().await.is_err());
        assert_eq!(client.socket_id().unwrap(), stale);
        let host = endpoint().listen().unwrap();
        assert!(client.connect().await.unwrap().is_some());
        fs::remove_file(&client.path).unwrap();
        let _replacement = UnixListener::bind(&client.path).unwrap();
        drop(host);
        assert!(client.socket_id().is_ok());
    }

    #[tokio::test]
    async fn refuses_untrusted_directories_and_never_unlinks_non_sockets() {
        let temp = tempfile::tempdir_in("/private/tmp").unwrap();
        let endpoint = || Endpoint::new(temp.path().join("ipc"), temp.path(), "haste").unwrap();
        let client = endpoint();
        let lock = File::create(&client.lock).unwrap();
        lock.try_lock().unwrap();
        symlink(temp.path(), client.directory()).unwrap();
        assert!(client.connect().await.is_err());
        assert!(endpoint().listen().is_err());
        fs::remove_file(client.directory()).unwrap();
        fs::create_dir(client.directory()).unwrap();
        fs::set_permissions(client.directory(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(client.connect().await.is_err());
        assert!(endpoint().listen().is_err());
        fs::set_permissions(client.directory(), fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&client.lock, &client.path).unwrap();
        assert!(client.connect().await.is_err());
        assert!(endpoint().listen().is_err());
        assert!(client.path.is_symlink());
        fs::remove_file(&client.path).unwrap();
        fs::write(&client.path, b"keep").unwrap();
        assert!(endpoint().listen().is_err());
        assert_eq!(fs::read(&client.path).unwrap(), b"keep");
    }
}
