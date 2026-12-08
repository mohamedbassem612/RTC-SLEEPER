use super::{lock, reply_request, serve_remote, Laptop, Permit, Server, Unused};
use anyhow::{ensure, Result};
use if_addrs::{IfAddr, Interface};
use mdns_sd::{IfKind, IfPredicate, ServiceDaemon, ServiceInfo};
use rtc_remote_core::{
    lan::{is_local_address, LanKey, SecureStream, PORT, SERVICE_TYPE},
    random_hex, same,
};
use std::{
    collections::BTreeMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::{atomic::AtomicUsize, Arc, Mutex},
    time::{Duration, Instant},
};

// Untrusted LAN connections cannot use up the Tailscale or local control socket budgets.
static LAN_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
const ADDRESS_CHECK: Duration = Duration::from_secs(2);

pub(super) fn start(
    server: Arc<Mutex<Server<Unused>>>,
    laptop: Arc<Mutex<Laptop>>,
    store_path: PathBuf,
) {
    std::thread::spawn(move || {
        if let Err(error) = serve(&server, &laptop, &store_path) {
            eprintln!("LAN discovery unavailable: {error}");
        }
    });
}

fn eligible(interface: &Interface) -> bool {
    !interface.is_p2p()
        && matches!(&interface.addr, IfAddr::V4(addr) if is_local_address(addr.ip) && addr.prefixlen > 0)
}

struct Listener {
    socket: TcpListener,
    netmask: Ipv4Addr,
}

fn update_listeners(listeners: &mut BTreeMap<Ipv4Addr, Listener>) -> io::Result<bool> {
    let addresses: BTreeMap<_, _> = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|intf| eligible(intf) && intf.is_oper_up())
        .filter_map(|intf| match intf.addr {
            IfAddr::V4(addr) => Some((addr.ip, addr.netmask)),
            _ => None,
        })
        .collect();
    let count = listeners.len();
    listeners.retain(|ip, listener| {
        if let Some(netmask) = addresses.get(ip) {
            listener.netmask = *netmask;
            true
        } else {
            false
        }
    });
    let mut changed = count != listeners.len();
    for (ip, netmask) in addresses {
        if let std::collections::btree_map::Entry::Vacant(entry) = listeners.entry(ip) {
            // A local port conflict leaves this address available over Tailscale.
            if let Ok(socket) = TcpListener::bind((ip, PORT)) {
                socket.set_nonblocking(true)?;
                entry.insert(Listener { socket, netmask });
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn serve(
    server: &Arc<Mutex<Server<Unused>>>,
    laptop: &Arc<Mutex<Laptop>>,
    store_path: &Path,
) -> Result<()> {
    let mdns = ServiceDaemon::new()?;
    mdns.disable_interface(IfKind::All)?;
    let interfaces = IfKind::Predicate(IfPredicate::new(eligible));
    mdns.enable_interface(interfaces.clone())?;
    mdns.set_ip_check_interval(ADDRESS_CHECK.as_secs() as u32)?;
    let suffix = random_hex(6);
    let instance = format!("RTC Sleeper {suffix}");
    let host = format!("rtc-sleeper-{suffix}.local.");
    let mut announcement: Option<String> = None;
    let mut listeners = BTreeMap::new();
    let mut check_at = Instant::now();
    loop {
        if Instant::now() >= check_at {
            if update_listeners(&mut listeners)? {
                if listeners.is_empty() {
                    if let Some(name) = announcement.take() {
                        let _ = mdns.unregister(&name)?;
                    }
                } else {
                    let addresses = listeners
                        .keys()
                        .copied()
                        .map(IpAddr::V4)
                        .collect::<Vec<_>>();
                    let mut service = ServiceInfo::new(
                        SERVICE_TYPE,
                        &instance,
                        &host,
                        addresses.as_slice(),
                        PORT,
                        Vec::<mdns_sd::TxtProperty>::new(),
                    )?;
                    service.set_interfaces(vec![interfaces.clone()]);
                    announcement = Some(service.get_fullname().to_owned());
                    mdns.register(service)?;
                }
            }
            check_at = Instant::now() + ADDRESS_CHECK;
        }
        let mut pollfds: Vec<_> = listeners
            .values()
            .map(|listener| libc::pollfd {
                fd: listener.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let timeout = check_at
            .saturating_duration_since(Instant::now())
            .as_millis() as i32
            + 1;
        // Each descriptor stays open and unchanged until poll returns.
        if unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, timeout) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        for (descriptor, (&local, listener)) in pollfds.iter().zip(&listeners) {
            if descriptor.revents & libc::POLLIN == 0 {
                continue;
            }
            let Ok((socket, SocketAddr::V4(peer))) = listener.socket.accept() else {
                continue;
            };
            let mask = u32::from(listener.netmask);
            if is_local_address(*peer.ip())
                && (u32::from(*peer.ip()) & mask) == (u32::from(local) & mask)
            {
                handle(socket, server, laptop, store_path);
            }
        }
    }
}

fn handle(
    socket: TcpStream,
    server: &Arc<Mutex<Server<Unused>>>,
    laptop: &Arc<Mutex<Laptop>>,
    store_path: &Path,
) {
    let Some(permit) = Permit::acquire(&LAN_CONNECTIONS, 16) else {
        return;
    };
    let (server, laptop, store_path) = (server.clone(), laptop.clone(), store_path.to_path_buf());
    std::thread::spawn(move || {
        let _permit = permit;
        let _ = respond(socket, &server, &laptop, &store_path);
    });
}

fn respond(
    socket: TcpStream,
    server: &Mutex<Server<Unused>>,
    laptop: &Mutex<Laptop>,
    store_path: &Path,
) -> Result<()> {
    let (mut stream, token) = SecureStream::accept(
        socket,
        Instant::now() + Duration::from_secs(2),
        |lookup_id| {
            lock(server)
                .store
                .sessions
                .iter()
                .find(|session| {
                    LanKey::from_token(&session.token)
                        .is_ok_and(|key| &key.lookup_id() == lookup_id)
                })
                .map(|session| session.token.clone())
        },
    )?;
    stream.set_deadline(Instant::now() + Duration::from_secs(12));
    reply_request(stream, None, |request, _peer_key| {
        ensure!(
            request["op"] != "pair"
                && request["token"]
                    .as_str()
                    .is_some_and(|value| same(value, &token)),
            "LAN connection requires this phone's existing pairing"
        );
        serve_remote(server, laptop, store_path, request, None)
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtc_remote_core::{device_id, exchange, Session, Store};
    use serde_json::json;

    #[test]
    fn existing_pairing_and_remote_access_are_enforced_on_lan() {
        let session = Session {
            token: random_hex(32),
            device: "Loopback test phone".into(),
            address: "test-address".into(),
            port: rtc_remote_core::PORT,
            peer_key: String::new(),
        };
        let server = Mutex::new(Server {
            store: Store {
                sessions: vec![session.clone()],
                blocked: vec![device_id(&session)],
                ..Default::default()
            },
            backend: Unused,
            allow_demo: false,
        });
        let laptop = Mutex::new(Laptop {
            mock: true,
            dry_run: false,
            state: json!({"status": "idle"}),
            commands: vec![],
            dry_run_sleep: None,
        });
        let call = |request: serde_json::Value| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let endpoint = listener.local_addr().unwrap();
            let path = std::env::temp_dir().join(format!("rtc-lan-test-{}", random_hex(8)));
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let (socket, _) = listener.accept().unwrap();
                    respond(socket, &server, &laptop, &path).unwrap();
                });
                let key = LanKey::from_token(&session.token).unwrap();
                let mut client = SecureStream::connect(
                    TcpStream::connect(endpoint).unwrap(),
                    &key,
                    Instant::now() + Duration::from_secs(2),
                )
                .unwrap();
                exchange(&mut client, &request)
            })
        };
        assert!(call(session.request("status", json!({})))
            .unwrap_err()
            .to_string()
            .contains("approval"));
        lock(&server).store.blocked.clear();
        assert_eq!(
            call(session.request("status", json!({}))).unwrap()["status"],
            "idle"
        );
        assert!(call(session.request("pair", json!({}))).is_err());
        lock(&server).store.remote_disabled = true;
        assert!(call(session.request("status", json!({})))
            .unwrap_err()
            .to_string()
            .contains("disabled"));
        assert_eq!(lock(&laptop).commands, ["status"]);
    }
}
