use anyhow::{bail, ensure, Context, Result};
use base64::Engine as _;
use rtc_remote_core::*;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpListener,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use rtc_remote_core::tailcat::TailNode;

mod battery;
mod lan;

struct Laptop {
    mock: bool,
    dry_run: bool,
    state: Value,
    commands: Vec<String>,
    // Test mode only: the one simulated sleep, (started, wake, history record).
    dry_run_sleep: Option<(u64, u64, Value)>,
}
// Same wall-clock text the engine sends, so the phone never shows a raw epoch in test mode.
fn clock_text(epoch: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep",
        "Oct", "Nov", "Dec"];
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = epoch as libc::time_t;
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return epoch.to_string();
    }
    let (h, ap) = match tm.tm_hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!(
        "{} {} {}, {}:{:02} {}",
        DAYS[tm.tm_wday.clamp(0, 6) as usize],
        tm.tm_mday,
        MONTHS[tm.tm_mon.clamp(0, 11) as usize],
        h,
        tm.tm_min,
        ap
    )
}
impl Laptop {
    // Start the only sleep this test mode ever produces. In memory only: no store write,
    // no alarm, no scheduler, nothing privileged.
    fn start_simulated_sleep(&mut self, wake_in: u64) -> Result<Value> {
        ensure!(self.dry_run, "simulate-sleep is only available with serve --dry-run");
        let started = now();
        let wake = started + wake_in;
        let by = json!({"kind": "user", "name": "User", "source": "cli"});
        let record = json!({
            "at": started,
            "at_text": clock_text(started),
            "source": "scheduler",
            "by": by,
            "expected_wake": wake,
            "expected_wake_text": clock_text(wake),
            "woke_at": null,
            "woke_text": null,
            "wake": null
        });
        self.dry_run_sleep = Some((started, wake, record));
        Ok(self.dry_run_state())
    }
    fn simulate_sleep(&mut self, wake_in: u64) -> Result<Value> {
        self.start_simulated_sleep(wake_in)
    }
    // The state the phone reads: it advances on its own at the wake time, so the phone's
    // timeline is real even though the laptop never suspended.
    fn dry_run_state(&self) -> Value {
        let mut state = match self.dry_run_sleep.clone() {
            None => json!({
                "version": 2, "status": "idle", "message": "",
                "updated": now(), "config": null, "actual_alarm": null,
                "expected_alarm": null, "next_sleep": null, "next_wake": null,
                "last_sleep_at": null, "last_resume": null, "trigger": null,
                "history": [], "engine_running": true, "dry_run": true
            }),
            Some((started, wake, mut record)) => {
                if now() < wake {
                    json!({
                        "version": 2, "status": "sleeping", "message": "",
                        "updated": now(), "config": null, "actual_alarm": null,
                        "expected_alarm": null, "next_sleep": started, "next_wake": wake,
                        "last_sleep_at": started, "last_resume": null,
                        "trigger": {"created_by": record["by"], "executed_by": record["by"],
                                    "at": started},
                        "history": [record], "engine_running": true, "dry_run": true
                    })
                } else {
                    record["woke_at"] = json!(wake);
                    record["woke_text"] = json!(clock_text(wake));
                    record["wake"] = json!("alarm");
                    json!({
                        "version": 2, "status": "idle", "message": "",
                        "updated": now(), "config": null, "actual_alarm": null,
                        "expected_alarm": null, "next_sleep": null, "next_wake": null,
                        "last_sleep_at": started, "last_resume": wake, "trigger": null,
                        "history": [record], "engine_running": true, "dry_run": true
                    })
                }
            }
        };
        state["battery"] = json!({"percent": 68, "charging": true, "plugged_in": true});
        state
    }
}
impl Backend for Laptop {
    fn execute(&mut self, op: &str, p: &Value, device: &str) -> Result<Value> {
        validate_operation(op, p)?;
        if self.mock {
            self.commands.push(op.into());
            match op {
                "status" => {}
                "logs" => return Ok(json!(self.commands)),
                "schedule" => {
                    self.state = json!({"status":"scheduled","config":p,"actual_alarm":now()+7200,"expected_alarm":now()+7200,"next_sleep":now()+3600,"next_wake":now()+7200,"engine_running":true});
                }
                "sleep-now" => {
                    ensure!(self.state["status"] == "idle",
                        "Remove the existing schedule before sleeping without a wake time.");
                    self.state = json!({"status":"scheduled","without_wake":true,"config":null,
                        "actual_alarm":null,"expected_alarm":null,"next_sleep":now()+5,
                        "next_wake":null,"engine_running":true});
                }
                "pause" => {
                    ensure!(self.state["without_wake"] != true, "Cancel Sleep Now instead of pausing it.");
                    self.state["status"] = json!("paused");
                }
                "resume" => self.state["status"] = json!("scheduled"),
                "cancel" => self.state = json!({"status":"idle","config":null,"actual_alarm":null}),
                _ => bail!("Unsupported"),
            };
            let mut state = self.state.clone();
            state["battery"] = json!({"percent":68,"charging":true,"plugged_in":true});
            return Ok(state);
        }
        if self.dry_run {
            // Real Tailcat transport, simulated laptop. The phone's own request is answered
            // from memory so the whole path runs, and nothing below this branch is reachable:
            // no scheduler is started, no alarm is armed and the machine cannot suspend.
            return match op {
                "status" => Ok(self.dry_run_state()),
                "logs" => Ok(json!([])),
                "sleep-now" => self.start_simulated_sleep(120),
                "cancel" => {
                    self.dry_run_sleep = None;
                    Ok(self.dry_run_state())
                }
                _ => bail!(
                    "Dry-run simulates Sleep Now only; a scheduled sleep is not simulated. \
                     Use `rtc-sleeper-remote simulate-sleep [--wake-in SECONDS]`."
                ),
            };
        }
        let mut args = vec![
            "--actor".to_string(),
            "user".into(),
            "--agent-name".into(),
            format!("Android: {device}"),
            op.into(),
        ];
        if op == "schedule" {
            if p["now"] == true {
                args.push("--now".into());
            } else {
                args.extend([
                    "--sleep-at".into(),
                    p["sleep_time"].as_str().unwrap().into(),
                ]);
            }
            args.extend(["--wake-at".into(), p["wake_time"].as_str().unwrap().into()]);
            let names = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
            let days = p["days"].as_array().unwrap();
            if !days.is_empty() {
                args.extend([
                    "--repeat".into(),
                    days.iter()
                        .map(|d| names[d.as_u64().unwrap() as usize])
                        .collect::<Vec<_>>()
                        .join(","),
                ]);
            }
        } else if op == "logs" {
            args.extend([
                "--limit".into(),
                p["limit"].as_u64().unwrap_or(50).to_string(),
            ]);
        }
        if self.dry_run {
            // Unreachable above, kept as the second gate: Qt's option parser rejects an
            // unknown option, so even an accidental engine call cannot suspend the machine.
            args.push("--dry-run".into());
        }
        let mut child = Command::new("/usr/local/bin/sleep-scheduler")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?;
        // Drain both pipes while the child runs, including large log responses.
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            stdout.take(1_048_577).read_to_end(&mut out).map(|_| out)
        });
        let errors = std::thread::spawn(move || {
            let mut out = Vec::new();
            stderr.take(65536).read_to_end(&mut out).map(|_| out)
        });
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            if child.try_wait()?.is_some() {
                break;
            }
            if Instant::now() > deadline {
                // Kill the whole group: sudo and the root helper are grandchildren.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                child.wait()?;
                bail!("Command timed out; refresh status before another action");
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        child.wait()?;
        let output = reader
            .join()
            .map_err(|_| anyhow::anyhow!("Output reader failed"))??;
        let _ = errors.join();
        ensure!(
            output.len() <= 1_048_576,
            "Log response too large; choose a smaller limit"
        );
        let reply: Value = serde_json::from_slice(&output)?;
        ensure!(
            reply["ok"] == true,
            "{}",
            reply["error"]
                .as_str()
                .unwrap_or("Scheduler rejected the command")
        );
        let mut result = reply["result"].clone();
        if let Some(state) = result.as_object_mut() {
            if let Some(reading) = battery::read(Path::new("/sys/class/power_supply")) {
                state.insert("battery".into(), reading);
            }
        }
        Ok(result)
    }
}
fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&temp, path)?;
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}
/// A panic in one handler must not make every later request fail.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn persist(path: &Path, store: &Store, before: &[u8]) -> Result<()> {
    let after = serde_json::to_vec(store)?;
    if after != before {
        private_write(path, &after)?;
    }
    Ok(())
}
/// Reads one request line with a hard size limit and a hard total deadline,
/// so a peer that trickles bytes cannot hold a connection slot.
fn read_request(stream: &mut impl Read) -> Result<Vec<u8>> {
    const LIMIT: usize = 16384;
    const TOTAL: Duration = Duration::from_secs(5);
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        if let Some(i) = bytes.iter().position(|b| *b == b'\n') {
            bytes.truncate(i);
            break;
        }
        ensure!(bytes.len() <= LIMIT, "Request too large");
        ensure!(start.elapsed() < TOTAL, "Request timed out");
    }
    ensure!(bytes.len() <= LIMIT, "Request too large");
    Ok(bytes)
}
// Separate budgets: a flood from the network can never lock out the local CLI/GUI.
static REMOTE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
static LOCAL_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
struct Permit(&'static AtomicUsize);
impl Permit {
    fn acquire(counter: &'static AtomicUsize, cap: usize) -> Option<Self> {
        if counter.fetch_add(1, Ordering::SeqCst) >= cap {
            counter.fetch_sub(1, Ordering::SeqCst);
            None
        } else {
            Some(Self(counter))
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
fn reply(
    stream: impl Read + Write,
    counter: &'static AtomicUsize,
    cap: usize,
    peer_key: Option<String>,
    body: impl FnOnce(Value, Option<&str>) -> Result<Value>,
) {
    if let Some(_permit) = Permit::acquire(counter, cap) {
        reply_request(stream, peer_key, body);
    }
}

fn reply_request(
    mut stream: impl Read + Write,
    peer_key: Option<String>,
    body: impl FnOnce(Value, Option<&str>) -> Result<Value>,
) {
    let result = (|| {
        let bytes = read_request(&mut stream)?;
        body(
            serde_json::from_slice(&bytes)?,
            peer_key.as_deref(),
        )
    })();

    let out = match result {
        Ok(v) => json!({"ok":true,"result":v}),
        Err(e) => json!({"ok":false,"error":e.to_string()}),
    };

    let _ = writeln!(stream, "{out}");
}
/// Placeholder: commands run through `Laptop` outside the server lock.
struct Unused;
impl Backend for Unused {
    fn execute(&mut self, _: &str, _: &Value, _: &str) -> Result<Value> {
        bail!("Commands are executed outside the server lock")
    }
}
fn serve_remote(
    server: &Mutex<Server<Unused>>,
    laptop: &Mutex<Laptop>,
    store_path: &Path,
    r: Value,
    peer_key: Option<&str>,
) -> Result<Value> {
    // Authorization and pairing hold the lock only briefly.
    let authorized = {
        let mut s = lock(server);
        let before = serde_json::to_vec(&s.store)?;
        let result = s.authorize(&r, peer_key);
        persist(store_path, &s.store, &before)?;
        result?
    };

    // The slow part (up to 45 s) runs without the server lock, so blocking a
    // device, disabling access or revoking works even while a command hangs.
    match authorized {
        Authorized::Done(v) => Ok(v),
        Authorized::Run {
            op,
            payload,
            device,
        } => lock(laptop).execute(&op, &payload, &device),
    }
}
fn root() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".config"))
        .join("rtc-sleeper-remote")
}
fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let dir = root();
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let socket = dir.join("control.sock");
    if args.first().map(String::as_str) != Some("serve") {
        let op = args.first().map(String::as_str).unwrap_or("status");

        ensure!(
            [
                "status",
                "pair",
                "regenerate",
                "rotate-identity",
                "revoke",
                "devices",
                "block",
                "allow",
                "remove",
                "enable",
                "disable",
                "simulate-sleep"
            ]
            .contains(&op),
            "Use serve | status | pair | regenerate | rotate-identity | revoke | devices | block ID | allow ID | remove ID | enable | disable | simulate-sleep [--wake-in SECONDS]"
        );

        if op == "rotate-identity" {
            ensure!(
                UnixStream::connect(&socket).is_err(),
                "Stop rtc-sleeper-remote before rotating its Tailcat identity"
            );

            let identity_dir = dir.join("tailcat");
            if identity_dir.exists() {
                std::fs::remove_dir_all(&identity_dir)
                    .context("Could not remove the persisted Tailcat identity")?;
            }

            println!(
                "Tailcat identity removed. Start rtc-sleeper-remote to create a new identity."
            );
            return Ok(());
        }

        let mut request = json!({"op":op,"id":args.get(1)});
        if op == "simulate-sleep" {
            // Test mode only: the service refuses this unless it runs with serve --dry-run.
            let mut seconds = 120u64;
            let mut rest = args.iter().skip(1);
            while let Some(arg) = rest.next() {
                ensure!(arg == "--wake-in", "simulate-sleep takes only --wake-in SECONDS");
                seconds = rest
                    .next()
                    .context("--wake-in needs a number of seconds")?
                    .parse::<u64>()
                    .context("--wake-in must be a whole number of seconds")?;
            }
            request["wake_in"] = json!(seconds.clamp(1, 3600));
        }
        let mut stream = UnixStream::connect(&socket)
            .context("Remote service is not running. Start rtc-sleeper-remote serve")?;
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        let out = exchange(&mut stream, &request)?;
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let mock = args.iter().any(|s| s == "--mock");
    // Test mode: real Tailcat transport, simulated sleep. Never implied by anything else.
    let dry_run = args.iter().any(|s| s == "--dry-run");
    ensure!(
        !(mock && dry_run),
        "--mock and --dry-run cannot be used together"
    );
    let port = if mock {
        std::env::var("RTC_MOCK_PORT")
            .ok()
            .map(|v| v.parse::<u16>())
            .transpose()?
            .unwrap_or(48188)
    } else {
        PORT
    };
    let store_path = dir.join(if mock {
        "mock-sessions.json"
    } else {
        "sessions.json"
    });
    let mut store = if store_path.exists() {
        match std::fs::read(&store_path)
            .map_err(anyhow::Error::from)
            .and_then(|b| Ok(serde_json::from_slice::<Store>(&b)?))
        {
            Ok(store) => store,
            Err(e) => {
                // Do not crash-loop on a damaged file: keep it aside and start clean.
                let backup = store_path.with_extension(format!("corrupt-{}", now()));
                eprintln!("Stored pairings unreadable ({e}); moved to {backup:?}. Pair phones again.");
                std::fs::rename(&store_path, &backup)?;
                Store::default()
            }
        }
    } else {
        Store::default()
    };
    // Pairing codes from older versions never expired. Drop them.
    if store.pairing.as_ref().is_some_and(|t| t.expires > now() + PAIR_TTL + 60) {
        store.pairing = None;
    }
    let server = Arc::new(Mutex::new(Server {
        store,
        backend: Unused,
        allow_demo: mock,
    }));
    let laptop = Arc::new(Mutex::new(Laptop {
        mock,
        dry_run,
        state: json!({"status":"idle","config":null,"actual_alarm":null,"engine_running":true,
            "dry_run":dry_run}),
        commands: vec![],
        dry_run_sleep: None,
    }));
    if dry_run {
        eprintln!(
            "RTC-SLEEPER DRY-RUN: real Tailcat transport, simulated sleep only. \
             No scheduler, alarm or privileged helper will be started."
        );
    }
    let library = std::env::current_exe()?
        .parent()
        .context("Could not locate the remote executable directory")?
        .join("libtailcat.so");

    let identity_dir = dir.join("tailcat");

    let node = if mock {
        None
    } else {
        Some(TailNode::new_server(
            &library,
            &identity_dir,
            port,
        )?)
    };

    if let Some(node) = &node {
        let mut s = lock(&server);

        // Restore the authenticated clients that were approved before restart.
        // Copy first: the loop holds the session list mutably.
        let peer_keys = s.store.peer_keys.clone();
        let blocked = s.store.blocked.clone();

        for session in &mut s.store.sessions {
            if let Some(key) = peer_keys.get(&session.token) {
                session.peer_key = key.clone();

                if !blocked.contains(&device_id(session)) {
                    node.allow_client(key)?;
                }
            }
        }
    }
    if socket.exists() {
        ensure!(
            UnixStream::connect(&socket).is_err(),
            "Remote service already running"
        );
        std::fs::remove_file(&socket)?;
    }
    let local = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    {
        let server = server.clone();
        let node = node.clone();
        let store_path = store_path.clone();
        let laptop = laptop.clone();
        std::thread::spawn(move || {
            for stream in local.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let server = server.clone();
                let node = node.clone();
                let store_path = store_path.clone();
                let laptop = laptop.clone();
                std::thread::spawn(move || {
                    reply(stream, &LOCAL_CONNECTIONS, 8, None, |r, _peer_key| {
                        let op = r["op"].as_str().unwrap_or("").to_string();
                        let status = || -> Result<Value> {
                            Ok(if let Some(node) = &node {
                                json!({
                                    "address": node.address()?,
                                    "public_key": node.public_key()?,
                                    "pairing_window": lock(&server)
                                        .store
                                        .pairing
                                        .as_ref()
                                        .is_some_and(|ticket| ticket.expires > now()),
                                    "status_fields_unavailable": [
                                        "BackendState",
                                        "TailscaleIPs",
                                        "Tailscale account login state"
                                    ]
                                })
                            } else {
                                json!({
                                    "address": "127.0.0.1",
                                    "public_key": null,
                                    "pairing_window": lock(&server)
                                        .store
                                        .pairing
                                        .as_ref()
                                        .is_some_and(|ticket| ticket.expires > now()),
                                    "demo": true
                                })
                            })
                        };
                        match op.as_str() {
                            "status" => status(),
                            // Test mode only. Changes memory and nothing else; the service
                            // refuses it unless it was started with serve --dry-run.
                            "simulate-sleep" => {
                                let wake_in = r["wake_in"].as_u64().unwrap_or(120).clamp(1, 3600);
                                lock(&laptop).simulate_sleep(wake_in)
                            }
                            "devices" => {
                                let s = lock(&server);
                                Ok(
                                    json!({"enabled":!s.store.remote_disabled,"devices":s.store.sessions.iter().map(|v|json!({"id":device_id(v),"name":v.device,"allowed":!s.store.blocked.contains(&device_id(v))})).collect::<Vec<_>>()}),
                                )
                            }
                            "enable" | "disable" | "block" | "allow" | "remove" => {
                                let mut s = lock(&server);
                                let before = serde_json::to_vec(&s.store)?;

                                if op == "enable" || op == "disable" {
                                    s.store.remote_disabled = op == "disable";
                                } else {
                                    let id = r["id"]
                                        .as_str()
                                        .context("Provide a device ID")?;

                                    let session = s.store.sessions
                                        .iter()
                                        .find(|v| device_id(v) == id)
                                        .context("Unknown device")?;

                                    let token = session.token.clone();
                                    let key = s.store.peer_keys
                                        .get(&token)
                                        .cloned()
                                        .context("Device has no stored Tailcat identity")?;

                                    s.store.blocked.retain(|v| v != id);

                                    if op == "block" {
                                        s.store.blocked.push(id.into());
                                    }

                                    if op == "remove" {
                                        s.store.sessions.retain(|v| device_id(v) != id);
                                        s.store.peer_keys.remove(&token);
                                    }

                                    if op == "block" || op == "remove" {
                                        if let Some(node) = &node {
                                            node.remove_client(&key)?;
                                            let _ = node.disconnect_client(&key)?;
                                        }
                                    } else if op == "allow" {
                                        if let Some(node) = &node {
                                            node.allow_client(&key)?;
                                        }
                                    }
                                }

                                persist(&store_path, &s.store, &before)?;
                                Ok(json!({"updated":true}))
                            }
                            "revoke" => {
                                let mut s = lock(&server);
                                let before = serde_json::to_vec(&s.store)?;

                                if let Some(node) = &node {
                                    for key in s.store.peer_keys.values() {
                                        node.remove_client(key)?;
                                        let _ = node.disconnect_client(key)?;
                                    }
                                }

                                s.store.sessions.clear();
                                s.store.peer_keys.clear();
                                s.store.pairing = None;
                                s.store.blocked.clear();

                                persist(&store_path, &s.store, &before)?;
                                Ok(json!({"revoked":true}))
                            }
                            "pair" | "regenerate" => {
                                // Mock mode serves on loopback, so its ticket carries that
                                // address. Every other mode uses the Tailcat node's address.
                                let address = match &node {
                                    Some(node) => node.address()?,
                                    None => "127.0.0.1".to_string(),
                                };

                                let mut s = lock(&server);
                                let before = serde_json::to_vec(&s.store)?;
                                let t = now();

                                if op == "regenerate"
                                    || s.store.pairing.as_ref().is_none_or(|p| {
                                        p.address != address
                                            || p.port != port
                                            || p.expires <= t + 30
                                    })
                                {
                                    s.store.pairing =
                                        Some(PairTicket::new(address, port));
                                }

                                let ticket = s.store.pairing.as_ref().unwrap();

                                let out = json!({
                                    "uri": ticket.uri()?,
                                    "phrase": ticket.phrase()?,
                                    "expires": ticket.expires,
                                    "qr_png": base64::engine::general_purpose::STANDARD
                                        .encode(ticket.qr_png()?)
                                });

                                persist(&store_path, &s.store, &before)?;
                                Ok(out)
                            }
                            _ => bail!("Unknown local operation"),
                        }
                    })
                });
            }
        });
    }
    fn handle<S: Read + Write + Send + 'static>(
        stream: S,
        peer_key: Option<String>,
        server: &Arc<Mutex<Server<Unused>>>,
        laptop: &Arc<Mutex<Laptop>>,
        store_path: &Path,
    ) {
        let (server, laptop, store_path) = (
            server.clone(),
            laptop.clone(),
            store_path.to_path_buf(),
        );

        std::thread::spawn(move || {
            reply(
                stream,
                &REMOTE_CONNECTIONS,
                32,
                peer_key,
                |r, authenticated_key| {
                    serve_remote(
                        &server,
                        &laptop,
                        &store_path,
                        r,
                        authenticated_key,
                    )
                },
            )
        });
    }
    if let Some(node) = node {
        lan::start(server.clone(), laptop.clone(), store_path.clone());

        loop {
            match node.accept(Duration::from_secs(5)) {
                Ok((connection, peer_key)) => {
                    handle(
                        connection,
                        peer_key,
                        &server,
                        &laptop,
                        &store_path,
                    );
                }
                Err(e) => {
                    // The 5 s accept timeout is the normal idle case (Tailcat status 3).
                    if !e.to_string().contains("status 3") {
                        eprintln!("{e}");
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }
        }
    } else {
        for stream in TcpListener::bind(("127.0.0.1", port))?
            .incoming()
            .flatten()
        {
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            handle(
                stream,
                None,
                &server,
                &laptop,
                &store_path,
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod dry_run_tests {
    use super::*;

    fn laptop(dry_run: bool) -> Laptop {
        Laptop {
            mock: false,
            dry_run,
            state: json!({"status": "idle"}),
            commands: vec![],
            dry_run_sleep: None,
        }
    }

    #[test]
    fn simulate_sleep_is_refused_outside_dry_run() {
        assert!(laptop(false).simulate_sleep(60).is_err());
    }

    #[test]
    fn simulated_sleep_reads_sleeping_then_awake() {
        let mut l = laptop(true);
        let s = l.simulate_sleep(60).unwrap();
        assert_eq!(s["status"], "sleeping");
        assert_eq!(s["dry_run"], true);
        assert!(s["next_wake"].as_u64().unwrap() > now());
        assert!(s["history"][0]["at_text"].as_str().unwrap().contains(':'));

        // A wake time already in the past closes the record, as the engine would.
        let s = l.simulate_sleep(0).unwrap();
        assert_eq!(s["status"], "idle");
        assert_eq!(s["history"][0]["wake"], "alarm");
        assert!(s["last_resume"].as_u64().is_some());
        assert!(s["next_wake"].is_null());
    }

    #[test]
    fn dry_run_answers_from_memory_and_never_reaches_the_scheduler() {
        let mut l = laptop(true);
        assert_eq!(l.execute("status", &json!({}), "phone").unwrap()["dry_run"], true);
        let s = l.execute("sleep-now", &json!({}), "phone").unwrap();
        assert_eq!(s["status"], "sleeping");
        assert!(l.commands.is_empty());
        let schedule = json!({"sleep_time": "23:00", "wake_time": "07:00", "now": false, "days": []});
        assert!(l.execute("schedule", &schedule, "phone").is_err());
    }

    #[test]
    fn clock_text_is_local_wall_clock() {
        let t = clock_text(now());
        assert!(t.contains(':'));
        assert!(t.ends_with("AM") || t.ends_with("PM"));
    }
}
