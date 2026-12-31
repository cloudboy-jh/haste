use super::{store::Identity, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use socket2::{Domain, Socket, TcpKeepalive, Type};
use std::ffi::CStr;
#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_void};
#[cfg(target_os = "macos")]
use std::ptr::{null, null_mut};
use std::time::Duration;
#[cfg(target_os = "macos")]
use tokio::io::{unix::AsyncFd, Interest};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::{rustls, server::TlsStream, TlsAcceptor};

const LIMIT: usize = 8192;
pub(super) const REPLY_LIMIT: usize = 64 * 1024;
const VERSION: u32 = 1;
const LISTEN_ERROR: &str = "Could not listen for iPhones on the local network.";
const TLS_ERROR: &str = "Could not start a secure connection for iPhone.";

#[derive(Deserialize)]
struct Frame {
    version: u32,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Request {
    Pair {
        name: String,
        model: String,
        nonce: String,
    },
    Confirm,
    Auth {
        token: String,
    },
    Command {
        id: String,
        text: String,
        #[serde(default)]
        automatic: bool,
    },
    #[cfg(target_os = "macos")]
    Prepare {
        id: String,
    },
    #[cfg(target_os = "macos")]
    Discard {
        id: String,
    },
    #[cfg(target_os = "macos")]
    Dictate {
        id: String,
        text: String,
    },
    Lookup {
        id: String,
    },
    #[cfg(target_os = "macos")]
    WatchTabs,
    #[cfg(target_os = "macos")]
    Push {
        #[serde(rename = "pushVersion")]
        version: u32,
        token: String,
        #[serde(default, rename = "liveIDs")]
        live_ids: Vec<String>,
    },
    #[cfg(target_os = "macos")]
    #[serde(rename = "work_live")]
    WorkLive {
        #[serde(rename = "liveVersion")]
        version: u32,
        id: String,
        token: String,
        work: Option<String>,
        revision: Option<String>,
    },
    #[cfg(target_os = "macos")]
    #[serde(rename = "watch_workers")]
    WatchWorkers {
        #[serde(rename = "pushVersion")]
        version: u32,
        work: String,
        revision: String,
    },
    #[serde(rename = "watch_activity")]
    WatchActivity {
        #[serde(rename = "activityVersion")]
        version: u32,
    },
    #[serde(rename = "unwatch_activity")]
    UnwatchActivity {
        #[serde(rename = "activityVersion")]
        version: u32,
        id: Option<String>,
    },
    #[serde(rename = "read_answer")]
    ReadAnswer {
        #[serde(rename = "activityVersion")]
        version: u32,
        #[serde(flatten)]
        target: super::activity::AnswerTarget,
    },
    #[serde(rename = "direct_work")]
    DirectWork {
        id: String,
        #[serde(flatten)]
        direction: super::activity::Direction,
    },
    #[cfg(target_os = "macos")]
    Profile {
        id: String,
    },
    #[cfg(target_os = "macos")]
    Speakers {
        id: String,
        volume: Option<u8>,
        muted: Option<bool>,
    },
    #[cfg(target_os = "macos")]
    Snapshot {
        #[serde(default)]
        read_speakers: bool,
        icons: Option<Vec<u32>>,
        #[serde(default)]
        players: std::collections::HashMap<String, String>,
    },
    Forget,
}

pub(super) struct Endpoint {
    #[cfg(windows)]
    listener: tokio::net::TcpListener,
    #[cfg(target_os = "macos")]
    listener: AsyncFd<Socket>,
    pub tls: TlsAcceptor,
    cert: Sha256,
    _network: Option<Registration>,
    #[cfg(target_os = "macos")]
    _simulator: Option<Registration>,
}

impl Endpoint {
    pub fn new(identity: Identity, socket: Socket) -> Result<Self> {
        // SAFETY: AsyncFd owns the socket and we never replace it or close its
        // descriptor while registered. Accept only borrows the listener.
        #[cfg(target_os = "macos")]
        let listener = unsafe { AsyncFd::register_with_interest(socket, Interest::READABLE) }
            .map_err(|_| LISTEN_ERROR)?;
        #[cfg(windows)]
        let listener =
            tokio::net::TcpListener::from_std(socket.into()).map_err(|_| LISTEN_ERROR)?;
        let cert = Sha256::new().chain_update(&identity.cert);
        let config = rustls::ServerConfig::builder_with_provider(
            rustls::crypto::aws_lc_rs::default_provider().into(),
        )
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| TLS_ERROR)?
        .with_no_client_auth()
        .with_single_cert(
            vec![identity.cert.into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(identity.key).into(),
        )
        .map_err(|_| TLS_ERROR)?;
        Ok(Self {
            listener,
            tls: TlsAcceptor::from(std::sync::Arc::new(config)),
            cert,
            _network: None,
            #[cfg(target_os = "macos")]
            _simulator: None,
        })
    }

    pub fn publish(identity: Identity, simulator: Option<&CStr>) -> Result<Self> {
        let listen = || -> std::io::Result<Socket> {
            let socket = Socket::new(Domain::IPV6, Type::STREAM, None)?;
            socket.set_only_v6(false)?;
            socket.set_nonblocking(true)?;
            #[cfg(target_os = "macos")]
            socket.set_tcp_keepalive(&TcpKeepalive::new().with_time(Duration::from_secs(30)))?;
            // Bonjour advertises the actual port. Prefer a stable one for a
            // paired phone on a private network, without a second listener.
            let dev = simulator.is_some()
                || (cfg!(windows) && std::env::var_os("HASTE_INSTANCE").is_some());
            let port = if dev { 48979 } else { 48978 };
            let bind = |port| socket.bind(&std::net::SocketAddr::from(([0u16; 8], port)).into());
            if let Err(error) = bind(port) {
                if error.kind() != std::io::ErrorKind::AddrInUse {
                    return Err(error);
                }
                bind(0)?;
            }
            socket.listen(32)?;
            Ok(socket)
        };
        let mut endpoint = Self::new(identity, listen().map_err(|_| LISTEN_ERROR)?)?;
        let port = endpoint.local_addr()?.port();
        #[cfg(windows)]
        {
            endpoint._network = Some(Registration::publish(port, &endpoint.cert)?);
        }
        #[cfg(target_os = "macos")]
        {
            endpoint._network = Some(Registration::new(port, None)?);
            // Simulator shares the Mac's loopback interface. Give it a local-only
            // Bonjour entry even when the firewall blocks incoming LAN connections.
            if let Some(name) = simulator {
                endpoint._simulator = Some(Registration::new(port, Some(name))?);
            }
        }
        Ok(endpoint)
    }

    #[cfg(windows)]
    pub fn local_addr(&self) -> Result<std::net::SocketAddr> {
        self.listener.local_addr().map_err(|_| LISTEN_ERROR)
    }

    #[cfg(target_os = "macos")]
    pub fn local_addr(&self) -> Result<std::net::SocketAddr> {
        self.listener
            .get_ref()
            .local_addr()
            .map_err(|_| LISTEN_ERROR)?
            .as_socket()
            .ok_or(LISTEN_ERROR)
    }

    #[cfg(windows)]
    pub async fn accept(&mut self) -> std::io::Result<TcpStream> {
        let (stream, _) = self.listener.accept().await?;
        socket2::SockRef::from(&stream)
            .set_tcp_keepalive(&TcpKeepalive::new().with_time(Duration::from_secs(30)))?;
        Ok(stream)
    }

    #[cfg(target_os = "macos")]
    // macOS can supply a non-IP peer address for local Network.framework
    // connections. Keep the accepted socket; authenticate by TLS and token,
    // not by converting the address to a Rust IP SocketAddr.
    pub async fn accept(&mut self) -> std::io::Result<TcpStream> {
        let (socket, _) = self
            .listener
            .async_io(Interest::READABLE, Socket::accept)
            .await?;
        socket.set_nonblocking(true)?;
        TcpStream::from_std(socket.into())
    }

    pub fn code(&self, nonce: &str) -> String {
        let digest = self.cert.clone().chain_update(nonce.as_bytes()).finalize();
        format!(
            "{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
        )
    }
}

pub(super) struct Peer {
    stream: BufReader<TlsStream<TcpStream>>,
    line: Vec<u8>,
}

impl Peer {
    // Never let an idle TCP connection monopolize the pairing window or a
    // connected phone. Only completed TLS handshakes reach the server actor.
    pub async fn hello(tls: TlsAcceptor, stream: TcpStream) -> Option<(Self, Request)> {
        timeout(Duration::from_secs(10), async {
            let stream = BufReader::new(tls.accept(stream).await.ok()?);
            let mut peer = Self {
                stream,
                line: Vec::new(),
            };
            let request = peer.read().await?;
            Some((peer, request))
        })
        .await
        .ok()?
    }

    // read_until preserves a partial frame across select! cancellation. Never
    // accept EOF as a delimiter, even if the preceding bytes are valid JSON.
    pub async fn read(&mut self) -> Option<Request> {
        let remaining = LIMIT + 1 - self.line.len();
        let n = (&mut self.stream)
            .take(remaining as u64)
            .read_until(b'\n', &mut self.line)
            .await
            .ok()?;
        if n == 0 || self.line.last() != Some(&b'\n') {
            return None;
        }
        let frame = serde_json::from_slice::<Frame>(&self.line);
        self.line.clear();
        match frame {
            Ok(Frame {
                version: VERSION,
                request,
            }) => Some(request),
            _ => {
                self.reject("Invalid request or unsupported Haste version.")
                    .await;
                None
            }
        }
    }

    pub(super) fn encode(mut frame: Value) -> Option<Vec<u8>> {
        frame["version"] = VERSION.into();
        let mut bytes = serde_json::to_vec(&frame).ok()?;
        // Incoming commands stay limited to 8 KiB. A desktop inventory can
        // include many visible windows and needs a larger reply budget.
        if bytes.len() > REPLY_LIMIT {
            // Escaping control characters can expand even a bounded answer.
            // Don't force a reconnect loop looking up the same oversized result.
            if frame["type"] == "agent_answer" {
                frame["text"] = Value::Null;
                return serde_json::to_vec(&frame).ok();
            }
            if frame["type"] != "result" {
                return None;
            }
            bytes = json!({"version":VERSION, "type":"result", "id":frame["id"],
                "status":"unknown", "message":"The response is too long to display. Check your computer."})
                .to_string().into_bytes();
        }
        Some(bytes)
    }

    pub async fn reply(&mut self, frame: Value) -> bool {
        let Some(bytes) = Self::encode(frame) else {
            return false;
        };
        self.send(bytes).await
    }

    pub(super) async fn send(&mut self, mut bytes: Vec<u8>) -> bool {
        bytes.push(b'\n');
        let stream = self.stream.get_mut();
        let write = async {
            stream.write_all(&bytes).await?;
            stream.flush().await
        };
        matches!(timeout(Duration::from_secs(2), write).await, Ok(Ok(())))
    }

    pub async fn reject(&mut self, message: &str) {
        self.reply(json!({"type":"error", "message":message})).await;
    }
}

#[cfg(windows)]
struct Registration {
    daemon: mdns_sd::ServiceDaemon,
    name: String,
}

#[cfg(windows)]
impl Registration {
    fn publish(port: u16, cert: &Sha256) -> Result<Self> {
        use mdns_sd::{ServiceDaemon, ServiceInfo};
        use windows_sys::Win32::System::SystemInformation::{
            ComputerNameDnsHostname, GetComputerNameExW,
        };
        const ERROR: &str = "Could not advertise this PC on the local network.";
        let mut buffer = [0u16; 256];
        let mut len = buffer.len() as u32;
        // SAFETY: len is the capacity in UTF-16 code units; success excludes the terminator.
        if unsafe { GetComputerNameExW(ComputerNameDnsHostname, buffer.as_mut_ptr(), &mut len) }
            == 0
        {
            return Err(ERROR);
        }
        let computer = String::from_utf16(&buffer[..len as usize]).map_err(|_| ERROR)?;
        // MachineFleet reconnects by service instance name, then verifies the pin.
        // Keep parallel dev checkouts distinct even when the port changes.
        let hash = cert.clone().finalize();
        let suffix = format!("{:02x}{:02x}{:02x}", hash[0], hash[1], hash[2]);
        let kind = if std::env::var_os("HASTE_INSTANCE").is_some() {
            "Dev"
        } else {
            "PC"
        };
        let label = &computer[..computer.floor_char_boundary(50)];
        let service = ServiceInfo::new(
            "_haste._tcp.local.",
            &format!("{label} ({kind} {suffix})"),
            &format!("haste-{suffix}.local."),
            "",
            port,
            None,
        )
        .map_err(|_| ERROR)?
        .enable_addr_auto();
        let name = service.get_fullname().to_owned();
        let daemon = ServiceDaemon::new().map_err(|_| ERROR)?;
        let registration = Self { daemon, name };
        registration.daemon.register(service).map_err(|_| ERROR)?;
        Ok(registration)
    }
}

#[cfg(windows)]
impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.name);
        let _ = self.daemon.shutdown();
    }
}

#[cfg(target_os = "macos")]
// DNS-SD owns the registration until deallocation. A null name uses the Mac’s
// computer name, with conflict handling by Bonjour; publish only in local.
#[link(name = "System")]
extern "C" {
    fn DNSServiceRegister(
        service: *mut *mut c_void,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16,
        len: u16,
        txt: *const c_void,
        callback: Option<
            unsafe extern "C" fn(
                *mut c_void,
                u32,
                i32,
                *const c_char,
                *const c_char,
                *const c_char,
                *mut c_void,
            ),
        >,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefDeallocate(service: *mut c_void);
}

#[cfg(target_os = "macos")]
struct Registration(*mut c_void);

// There are no callbacks or shared references; the sole owner can deregister
// on a different runtime thread from the one that registered the service.
#[cfg(target_os = "macos")]
unsafe impl Send for Registration {}

#[cfg(target_os = "macos")]
impl Registration {
    fn new(port: u16, simulator: Option<&CStr>) -> Result<Self> {
        let mut service = null_mut();
        const LOCAL_ONLY: u32 = u32::MAX; // kDNSServiceInterfaceIndexLocalOnly
        let (interface, name, host) = match simulator {
            Some(name) => (LOCAL_ONLY, name.as_ptr(), c"localhost.".as_ptr()),
            None => (0, null(), null()),
        };
        let err = unsafe {
            DNSServiceRegister(
                &mut service,
                0,
                interface,
                name,
                c"_haste._tcp".as_ptr(),
                c"local.".as_ptr(),
                host,
                port.to_be(),
                0,
                null(),
                None,
                null_mut(),
            )
        };
        if err != 0 {
            return Err("Could not advertise Haste. Allow Local Network access on this Mac.");
        }
        Ok(Self(service))
    }
}

#[cfg(target_os = "macos")]
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}
