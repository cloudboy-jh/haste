//! Prove the specific loopback listener and then the accepted TCP connection
//! belong to the same installed browser in the caller's Windows logon.
use super::{wire::Endpoint, Browser};
use crate::error::{Error, Result};
use std::ffi::OsString;
use std::mem::size_of;
use std::net::Ipv4Addr;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::ptr::null_mut;
use tokio::net::TcpStream;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, MAX_PATH};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN,
    TCP_TABLE_OWNER_PID_ALL,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Shell::{
    SHGetFolderPathW, CSIDL_LOCAL_APPDATA, CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86,
};

fn folder(id: u32) -> Option<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize];
    if unsafe { SHGetFolderPathW(null_mut(), id as i32, null_mut(), 0, buf.as_mut_ptr()) } != 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0)?;
    Some(OsString::from_wide(&buf[..len]).into())
}

fn unverified() -> Error {
    Error::new("Could not verify that the existing browser owns its local debugging connection.")
}

pub(super) fn discover(browser: Browser) -> Result<(Endpoint, Owner)> {
    let (dir, _, settings) = installation(browser);
    let profile = folder(CSIDL_LOCAL_APPDATA)
        .ok_or_else(unverified)?
        .join(dir)
        .join("User Data");
    let endpoint = Endpoint::read(&profile).ok_or_else(|| Error::new(format!(
        "No existing {} debugging session. Enable remote debugging in {settings}, then connect again, or use the Haste extension.", browser.name()
    )))?;
    let owner = Owner::listener(endpoint.port)?;
    owner.verify_browser(browser)?;
    Ok((endpoint, owner))
}

fn installation(browser: Browser) -> (&'static str, &'static str, &'static str) {
    match browser {
        Browser::Brave => (
            r"BraveSoftware\Brave-Browser",
            "brave.exe",
            "brave://inspect/#remote-debugging",
        ),
        Browser::Chrome => (
            r"Google\Chrome",
            "chrome.exe",
            "chrome://inspect/#remote-debugging",
        ),
    }
}

fn logon(process: HANDLE) -> Result<(i32, u32)> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(unverified());
    }
    // OpenProcessToken returned a new owned handle on success.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut stats = TOKEN_STATISTICS::default();
    let mut bytes = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenStatistics,
            (&mut stats as *mut TOKEN_STATISTICS).cast(),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(unverified());
    }
    Ok((
        stats.AuthenticationId.HighPart,
        stats.AuthenticationId.LowPart,
    ))
}

pub(super) struct Owner {
    pid: u32,
    process: OwnedHandle,
}

impl Owner {
    pub fn listener(port: u16) -> Result<Self> {
        Self::from_pid(owner_pid(port, None)?)
    }

    pub(super) fn from_pid(pid: u32) -> Result<Self> {
        Self::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)
    }

    fn open(pid: u32, access: u32) -> Result<Self> {
        let process = unsafe { OpenProcess(access, 0, pid) };
        if process.is_null() {
            return Err(unverified());
        }
        // Hold a reference to this process across connect; don't trust a reused PID.
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        if logon(process.as_raw_handle())? != logon(unsafe { GetCurrentProcess() })? {
            return Err(unverified());
        }
        Ok(Self { pid, process })
    }

    pub(super) fn verify_browser(&self, browser: Browser) -> Result<()> {
        let (dir, exe, _) = installation(browser);
        let image = self.image()?;
        let installed = [
            CSIDL_PROGRAM_FILES,
            CSIDL_PROGRAM_FILESX86,
            CSIDL_LOCAL_APPDATA,
        ]
        .into_iter()
        .filter_map(folder)
        .any(|root| {
            let path = root.join(dir).join("Application").join(exe);
            path.as_os_str().eq_ignore_ascii_case(image.as_os_str())
        });
        installed.then_some(()).ok_or_else(unverified)
    }

    pub(super) fn verify_haste(pid: u32) -> Result<OwnedHandle> {
        let peer = Self::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)?;
        let exe = std::env::current_exe().map_err(|_| unverified())?;
        peer.image()?
            .as_os_str()
            .eq_ignore_ascii_case(exe.as_os_str())
            .then_some(peer.process)
            .ok_or_else(unverified)
    }

    fn image(&self) -> Result<PathBuf> {
        let mut buf = [0u16; MAX_PATH as usize];
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(
                self.process.as_raw_handle(),
                PROCESS_NAME_WIN32,
                buf.as_mut_ptr(),
                &mut len,
            )
        } == 0
        {
            return Err(unverified());
        }
        Ok(OsString::from_wide(&buf[..len as usize]).into())
    }

    #[cfg(test)]
    pub fn matches_child(&self, pid: u32, bin: &Path) -> bool {
        self.pid == pid
            && self
                .image()
                .is_ok_and(|path| path.as_os_str().eq_ignore_ascii_case(bin.as_os_str()))
    }

    pub fn check_connection(&self, stream: &TcpStream) -> Result<()> {
        let local = stream.local_addr().map_err(|_| unverified())?;
        let peer = stream.peer_addr().map_err(|_| unverified())?;
        if local.ip() != Ipv4Addr::LOCALHOST
            || peer.ip() != Ipv4Addr::LOCALHOST
            || owner_pid(peer.port(), Some(local.port()))? != self.pid
        {
            return Err(unverified());
        }
        Ok(())
    }
}

fn owner_pid(port: u16, client: Option<u16>) -> Result<u32> {
    let mut bytes = 0u32;
    let query = |data, bytes| unsafe {
        GetExtendedTcpTable(data, bytes, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0)
    };
    if query(null_mut(), &mut bytes) != ERROR_INSUFFICIENT_BUFFER {
        return Err(unverified());
    }
    // DWORD-aligned storage for the count followed by MIB_TCPROW_OWNER_PIDs.
    // Allow for connections arriving between the sizing and snapshot calls.
    let mut table = vec![0u32; (bytes as usize).div_ceil(size_of::<u32>()) + 96];
    bytes = std::mem::size_of_val(table.as_slice()) as u32;
    if query(table.as_mut_ptr().cast(), &mut bytes) != 0 {
        return Err(unverified());
    }
    let count = table[0] as usize;
    if count > std::mem::size_of_val(&table[1..]) / size_of::<MIB_TCPROW_OWNER_PID>() {
        return Err(unverified());
    }
    // Each IPv4 owner row consists of six DWORDs; the count above bounds the slice.
    let rows = unsafe {
        std::slice::from_raw_parts(table[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(), count)
    };
    let mut matches = rows.iter().filter(|row| matches_socket(row, port, client));
    let pid = matches.next().ok_or_else(unverified)?.dwOwningPid;
    if pid == 0 || matches.next().is_some() {
        return Err(unverified());
    }
    Ok(pid)
}

fn matches_socket(row: &MIB_TCPROW_OWNER_PID, port: u16, client: Option<u16>) -> bool {
    let localhost = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    row.dwLocalAddr == localhost
        && u16::from_be(row.dwLocalPort as u16) == port
        && match client {
            Some(client) => {
                row.dwState == MIB_TCP_STATE_ESTAB as u32
                    && row.dwRemoteAddr == localhost
                    && u16::from_be(row.dwRemotePort as u16) == client
            }
            None => row.dwState == MIB_TCP_STATE_LISTEN as u32,
        }
}

#[cfg(test)]
#[test]
fn peer_verification_rejects_wildcard_listeners_and_other_clients() {
    let mut row = MIB_TCPROW_OWNER_PID {
        dwLocalPort: 12345u16.to_be() as u32,
        dwState: MIB_TCP_STATE_LISTEN as u32,
        ..Default::default()
    };
    assert!(!matches_socket(&row, 12345, None));
    row.dwLocalAddr = u32::from_ne_bytes([127, 0, 0, 1]);
    assert!(matches_socket(&row, 12345, None));
    assert!(!matches_socket(&row, 12345, Some(56789)));
    row.dwRemoteAddr = row.dwLocalAddr;
    row.dwState = MIB_TCP_STATE_ESTAB as u32;
    row.dwRemotePort = 56789u16.to_be() as u32;
    assert!(matches_socket(&row, 12345, Some(56789)));
    assert!(!matches_socket(&row, 12345, Some(56788)));
    assert!(!matches_socket(&row, 12345, None));
}
