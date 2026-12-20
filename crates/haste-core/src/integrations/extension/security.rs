//! A pipe name is not authentication. Only this user can open the server, and
//! clients check its owner before disclosing even the requested URL.
use super::{Error, Result};
use std::ffi::c_void;
use std::mem::{size_of, size_of_val};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{addr_of_mut, null_mut};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenSessionId, TokenUser, OWNER_SECURITY_INFORMATION,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn security_error() -> Error {
    Error::new("could not verify the local Haste tab bridge identity")
}

fn sid_text(sid: *mut c_void) -> Result<String> {
    // SAFETY: the SID comes from a live Windows token or security descriptor.
    unsafe {
        let mut text = null_mut();
        if sid.is_null() || ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(security_error());
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        sid.map_err(|_| security_error())
    }
}

pub(super) struct Identity {
    sid: String,
    session: u32,
}

impl Identity {
    pub(super) fn current() -> Result<Self> {
        // SAFETY: TOKEN_USER includes a pointer to a SID in the same aligned
        // buffer. Keep both it and the token alive through the conversion.
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(security_error());
            }
            let token = OwnedHandle::from_raw_handle(token);
            let mut user = [0usize; 32];
            let mut session = 0u32;
            let mut written = 0;
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                user.as_mut_ptr().cast(),
                size_of_val(&user) as u32,
                &mut written,
            ) == 0
                || GetTokenInformation(
                    token.as_raw_handle(),
                    TokenSessionId,
                    addr_of_mut!(session).cast(),
                    size_of::<u32>() as u32,
                    &mut written,
                ) == 0
            {
                return Err(security_error());
            }
            let sid = sid_text((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid)?;
            Ok(Self { sid, session })
        }
    }

    pub(super) fn pipe_name(&self, browser: &str, id: &str) -> String {
        format!(
            r"\\.\pipe\haste-tabs-v2-{}-{}-{browser}-{id}",
            self.sid, self.session
        )
    }

    pub(super) fn listen(&self, name: &str) -> Result<NamedPipeServer> {
        let sddl: Vec<u16> = format!("O:{0}D:P(A;;GA;;;{0})", self.sid)
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: CreateNamedPipe copies the protected descriptor before returning.
        unsafe {
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(security_error());
            }
            let mut attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .max_instances(1)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(name, addr_of_mut!(attributes).cast());
            LocalFree(descriptor);
            server.map_err(|err| Error::new(format!("could not start the local tab bridge: {err}")))
        }
    }

    pub(super) fn verify_client(server: &NamedPipeServer) -> Result<()> {
        let mut pid = 0;
        if unsafe { GetNamedPipeClientProcessId(server.as_raw_handle(), &mut pid) } == 0 {
            return Err(security_error());
        }
        crate::integrations::browser::verify_bridge_process(pid).map_err(|_| security_error())
    }

    pub(super) fn verify(&self, client: &NamedPipeClient) -> Result<()> {
        // SAFETY: owner points into descriptor until it is released below.
        let mut pid = 0;
        if unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &mut pid) } == 0 {
            return Err(security_error());
        }
        crate::integrations::browser::verify_bridge_process(pid).map_err(|_| security_error())?;
        unsafe {
            let mut owner = null_mut();
            let mut descriptor = null_mut();
            if GetSecurityInfo(
                client.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            ) != 0
            {
                return Err(security_error());
            }
            let actual = sid_text(owner);
            LocalFree(descriptor);
            if actual? != self.sid {
                return Err(security_error());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn local_pipe_verifies_both_peers_and_allows_only_one_profile() {
    use tokio::net::windows::named_pipe::ClientOptions;

    let identity = Identity::current().unwrap();
    let name = identity.pipe_name("test", &getrandom::u64().unwrap().to_string());
    let server = identity.listen(&name).unwrap();
    assert!(identity.listen(&name).is_err());
    let client = ClientOptions::new().open(&name).unwrap();
    server.connect().await.unwrap();
    identity.verify(&client).unwrap();
    Identity::verify_client(&server).unwrap();
}
