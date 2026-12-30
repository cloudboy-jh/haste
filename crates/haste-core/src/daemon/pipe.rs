//! One local host per Windows user, session and Haste profile.
use crate::error::{Error, Result};
use crate::integrations::extension::security::Identity;
use crate::storage;
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};

fn profile_name(identity: &Identity, dir: &Path, service: &str) -> Result<String> {
    let dir = dir
        .canonicalize()
        .map_err(|err| Error::new(format!("could not resolve the Haste data directory: {err}")))?;
    // Keep paths out of the pipe namespace. The service comes from the
    // environment (no NULs); hash the exact Windows path without lossy UTF-8.
    let mut hash = Sha256::new();
    hash.update(service.as_bytes());
    hash.update([0]);
    for unit in dir.as_os_str().encode_wide() {
        hash.update(unit.to_le_bytes());
    }
    let mut digest = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(digest, "{byte:02x}").unwrap();
    }
    Ok(identity.scoped_name("host-v1", digest))
}

pub(super) fn endpoint() -> Result<(Identity, String)> {
    let identity = Identity::current()?;
    let name = profile_name(
        &identity,
        &storage::data_dir(),
        &storage::keychain_service(),
    )?;
    Ok((identity, name))
}

pub(super) fn listen() -> Result<NamedPipeServer> {
    let (identity, name) = endpoint()?;
    identity.listen(&name)
}

pub(super) fn connect() -> Result<Option<NamedPipeClient>> {
    let (identity, name) = endpoint()?;
    connect_to(&identity, &name)
}

pub(super) fn connect_to(identity: &Identity, name: &str) -> Result<Option<NamedPipeClient>> {
    let client = match ClientOptions::new().open(name) {
        Ok(client) => client,
        Err(err) if err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => return Ok(None),
        Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
            return Err(Error::new("The local Haste host is busy."));
        }
        Err(err) => {
            return Err(Error::new(format!(
                "could not connect to the local Haste host: {err}"
            )));
        }
    };
    identity.verify(&client)?;
    Ok(Some(client))
}

pub(super) fn verify_client(server: &NamedPipeServer) -> Result<()> {
    Identity::verify_client(server)
}

#[cfg(test)]
#[tokio::test]
async fn host_is_exclusive_per_canonical_profile_and_busy_is_not_absent() {
    let identity = Identity::current().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let name = profile_name(&identity, dir.path(), "haste").unwrap();
    let alias = profile_name(&identity, &dir.path().join("."), "haste").unwrap();
    assert!(connect_to(&identity, &name).unwrap().is_none());
    let server = identity.listen(&name).unwrap();
    assert!(identity.listen(&alias).is_err());
    for isolated in [
        profile_name(&identity, other_dir.path(), "haste").unwrap(),
        profile_name(&identity, dir.path(), "haste.dev").unwrap(),
    ] {
        assert!(connect_to(&identity, &isolated).unwrap().is_none());
    }
    let _client = connect_to(&identity, &alias).unwrap().unwrap();
    server.connect().await.unwrap();
    verify_client(&server).unwrap();
    assert!(connect_to(&identity, &name).is_err());
}
