use super::{activity, java_string, Message, CONNECTION_CHANGES};
use anyhow::{bail, Context, Result};
use rtc_remote_core::{
    exchange,
    lan::{is_local_address, LanKey, SecureStream, DISCOVERY_WINDOW, PORT},
    presence::{network_phase, NetworkPhase, NETWORK_STARTING},
    tailnet::TailNode,
    Session,
};
use serde_json::Value;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashSet,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    os::fd::AsRawFd,
    path::PathBuf,
    sync::{atomic::Ordering, mpsc::Sender, Arc, Mutex},
    time::{Duration, Instant},
};

const LAN_CONNECT_BUDGET: Duration = Duration::from_millis(280);
const CACHED_LAN_BUDGET: Duration = Duration::from_millis(120);
const LAN_REDISCOVERY: Duration = Duration::from_secs(15);
pub(super) const RPC_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Lan,
    Tailscale,
    Demo,
}

#[derive(Default)]
struct LocalEndpoints {
    verified: Option<(u64, SocketAddrV4)>,
    unavailable: Option<(u64, Instant)>,
}

#[derive(Default)]
pub(super) struct Connector {
    node: Arc<Mutex<Option<Arc<TailNode>>>>,
    local: Mutex<LocalEndpoints>,
}

impl Connector {
    pub(super) fn for_another_laptop(&self) -> Self {
        Self {
            node: self.node.clone(),
            local: Mutex::default(),
        }
    }

    pub(super) fn retry_lan(&self) {
        self.local
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unavailable = None;
    }

    pub(super) fn start_node(&self, tx: &Sender<Message>) -> Result<Arc<TailNode>> {
        let mut node = self
            .node
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(node) = node.as_ref() {
            return Ok(node.clone());
        }
        let app = activity()?;
        let private_dir = app
            .internal_data_path()
            .context("Private app storage unavailable")?;
        let library = PathBuf::from(java_string("libraryDirectory", None)?).join("libtailscale.so");
        let snapshot = java_string("networkSnapshot", None)?;
        let started = TailNode::new_android(
            &library,
            &private_dir.join("tailnet"),
            "rtc-sleeper-android",
            &snapshot,
        )?;
        *node = Some(started.clone());
        let _ = tx.send(Message::Node(started.clone()));
        Ok(started)
    }

    pub(super) fn network_status(&self, tx: &Sender<Message>) -> Result<Value> {
        let node = self.start_node(tx)?;
        node.update_android_network(&java_string("networkSnapshot", None)?)?;
        node.status()
    }

    /// Safe to call for a mutation. Only failures before sending the request choose another path.
    pub(super) fn call(
        &self,
        session: &Session,
        request: &Value,
        demo: bool,
        timeout: Duration,
        tx: &Sender<Message>,
    ) -> Result<(Value, Route)> {
        if demo && cfg!(debug_assertions) && is_demo_address(session.ip) {
            let address = SocketAddr::V4(SocketAddrV4::new(session.ip, session.port));
            let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
            socket.set_read_timeout(Some(Duration::from_secs(3)))?;
            socket.set_write_timeout(Some(Duration::from_secs(3)))?;
            return Ok((exchange(&mut socket, request)?, Route::Demo));
        }
        if request["op"] != "pair" {
            if let Some(mut stream) = self.connect_lan(session) {
                stream.set_deadline(Instant::now() + timeout);
                return Ok((exchange(&mut stream, request)?, Route::Lan));
            }
        }
        let node = self.ready_node(tx)?;
        let endpoint = format!("{}:{}", session.ip, session.port);
        let mut stream = node.dial_timeout(&endpoint, timeout)?;
        Ok((exchange(&mut stream, request)?, Route::Tailscale))
    }

    fn ready_node(&self, tx: &Sender<Message>) -> Result<Arc<TailNode>> {
        let node = self.start_node(tx)?;
        node.update_android_network(&java_string("networkSnapshot", None)?)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut reported = None;
        loop {
            let status = node.status()?;
            let phase = network_phase(status["BackendState"].as_str().unwrap_or("Starting"));
            if reported != Some(phase) {
                let _ = tx.send(Message::NetworkInfo(status));
                reported = Some(phase);
            }
            match phase {
                NetworkPhase::Running => return Ok(node),
                NetworkPhase::SignedOut => {
                    bail!("Private network is signed out. Open Settings to sign in.")
                }
                NetworkPhase::Connecting if Instant::now() >= deadline => bail!(NETWORK_STARTING),
                NetworkPhase::Connecting => std::thread::sleep(Duration::from_millis(150)),
            }
        }
    }

    fn connect_lan(&self, session: &Session) -> Option<SecureStream> {
        // An empty handle means there is no usable Wi-Fi, so there is no discovery wait.
        let mut generation = CONNECTION_CHANGES.load(Ordering::Relaxed);
        let handle = java_string("wifiNetworkHandle", None).ok()?;
        let wifi = handle.parse::<u64>().ok().filter(|id| *id != 0)?;
        let key = LanKey::from_token(&session.token).ok()?;
        let deadline = Instant::now() + DISCOVERY_WINDOW;
        let verified = {
            let local = self
                .local
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if local
                .unavailable
                .is_some_and(|(id, until)| id == wifi && Instant::now() < until)
            {
                return None;
            }
            local
                .verified
                .filter(|(id, _)| *id == wifi)
                .map(|(_, addr)| addr)
        };
        let mut attempted = HashSet::new();
        if let Some(address) = verified {
            attempted.insert(address);
            let cached_deadline = deadline.min(Instant::now() + CACHED_LAN_BUDGET);
            if let Ok(stream) = connect(wifi, address, &key, cached_deadline) {
                return Some(stream);
            }
        }
        java_string("startLanDiscovery", Some(&handle)).ok()?;
        while Instant::now() < deadline {
            let observed = CONNECTION_CHANGES.load(Ordering::Relaxed);
            if observed != generation {
                if java_string("wifiNetworkHandle", None).ok()? != handle {
                    return None;
                }
                generation = observed;
            }
            let endpoints = java_string("lanEndpoints", Some(&handle)).ok()?;
            for address in endpoints.split(',').filter_map(parse_local_endpoint) {
                if Instant::now() >= deadline {
                    break;
                }
                if attempted.insert(address) {
                    if let Ok(stream) = connect(wifi, address, &key, deadline) {
                        let mut local = self
                            .local
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        local.verified = Some((wifi, address));
                        local.unavailable = None;
                        return Some(stream);
                    }
                }
            }
            std::thread::sleep(
                Duration::from_millis(20).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
        self.local
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unavailable = Some((wifi, Instant::now() + LAN_REDISCOVERY));
        None
    }
}

pub(super) fn is_demo_address(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip == Ipv4Addr::new(10, 0, 2, 2)
}

fn parse_local_endpoint(value: &str) -> Option<SocketAddrV4> {
    let endpoint = value.parse::<SocketAddrV4>().ok()?;
    (endpoint.port() == PORT && is_local_address(*endpoint.ip())).then_some(endpoint)
}

fn connect(
    wifi: u64,
    address: SocketAddrV4,
    key: &LanKey,
    deadline: Instant,
) -> Result<SecureStream> {
    #[link(name = "android")]
    extern "C" {
        fn android_setsocknetwork(network: u64, fd: i32) -> i32;
    }

    let deadline = deadline.min(Instant::now() + LAN_CONNECT_BUDGET);
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    // Bind just this socket so the default route remains available to Tailscale.
    if unsafe { android_setsocknetwork(wifi, socket.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    socket.connect_timeout(&SocketAddr::V4(address).into(), remaining)?;
    SecureStream::connect(socket.into(), key, deadline)
}

/// Uses the emulator's own Wi-Fi address and a read-only fake service.
#[cfg(debug_assertions)]
pub(super) fn test_local_wifi(address: &str) -> Result<Value> {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    let session = Session {
        token: "a1".repeat(32),
        device: "LAN instrumentation fixture".into(),
        ip: Ipv4Addr::new(100, 80, 1, 2),
        port: rtc_remote_core::PORT,
    };
    let connector = Connector::default();
    if address.is_empty() {
        let start = Instant::now();
        anyhow::ensure!(
            connector.connect_lan(&session).is_none(),
            "Unexpected LAN route"
        );
        return Ok(json!({"bypass_ms": start.elapsed().as_millis()}));
    }
    let address: Ipv4Addr = address.parse()?;
    anyhow::ensure!(
        address == Ipv4Addr::new(10, 0, 2, 16),
        "Requires emulator Wi-Fi"
    );
    let listener = TcpListener::bind((address, PORT))?;
    listener.set_nonblocking(true)?;
    let token = session.token.clone();
    std::thread::scope(|scope| {
        let server = scope.spawn(move || -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(4);
            for _ in 0..2 {
                let socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error)
                            if error.kind() == io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => return Err(error.into()),
                    }
                };
                let (mut stream, _) =
                    SecureStream::accept(socket, deadline, |_| Some(token.clone()))?;
                let mut line = String::new();
                BufReader::new(&mut stream).read_line(&mut line)?;
                let request: Value = serde_json::from_str(&line)?;
                anyhow::ensure!(request["op"] == "status", "Fixture only accepts status");
                writeln!(stream, "{}", json!({"ok":true,"result":{"status":"idle"}}))?;
            }
            Ok(())
        });
        let mut elapsed = [0; 2];
        for ms in &mut elapsed {
            let start = Instant::now();
            let mut stream = connector
                .connect_lan(&session)
                .context("Wi-Fi lookup found no authenticated peer")?;
            *ms = start.elapsed().as_millis();
            stream.set_deadline(Instant::now() + Duration::from_secs(1));
            let response = exchange(&mut stream, &session.request("status", json!({})))?;
            anyhow::ensure!(response["status"] == "idle", "Invalid fixture response");
        }
        server.join().expect("LAN fixture panicked")?;
        let start = Instant::now();
        anyhow::ensure!(
            connector.connect_lan(&session).is_none(),
            "Closed fixture must fall back"
        );
        Ok(json!({"discovery_ms": elapsed[0], "cached_ms": elapsed[1],
                  "miss_ms": start.elapsed().as_millis()}))
    })
}
