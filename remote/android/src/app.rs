use android_activity::AndroidApp;
use anyhow::{bail, Context, Result};
use eframe::egui::{self, Color32, RichText, Vec2};
use jni::{
    objects::{JObject, JString, JValue},
    JNIEnv, JavaVM,
};
use rtc_remote_core::cache::{merge_history, PhoneCache, MAX_HISTORY};
use rtc_remote_core::enrollment::ConnectionCode;
use rtc_remote_core::presence::{
    dur, network_phase, presence, schedule_label, sleep_entry, sleeping_until, NetworkPhase,
    NETWORK_STARTING,
};
use rtc_remote_core::{tailnet::TailNode, *};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

static INPUT: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static ACTIVITY: OnceLock<Mutex<Option<AndroidApp>>> = OnceLock::new();
#[cfg(debug_assertions)]
static NETWORK_TEST_STATE: OnceLock<Mutex<String>> = OnceLock::new();
#[cfg(debug_assertions)]
static CONNECTION_TEST_STATE: OnceLock<Mutex<String>> = OnceLock::new();
#[cfg(debug_assertions)]
static TEST_NODE: OnceLock<Mutex<Option<Arc<TailNode>>>> = OnceLock::new();

#[cfg(debug_assertions)]
#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeConnectionTestState(
    env: JNIEnv,
    _: JObject,
) -> jni::sys::jstring {
    let state = CONNECTION_TEST_STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    env.new_string(state.as_str()).unwrap().into_raw()
}

#[cfg(debug_assertions)]
#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeDialDeadlineTest(
    env: JNIEnv,
    _: JObject,
) -> jni::sys::jstring {
    let node = TEST_NODE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let started = Instant::now();
    let error = node
        .context("No test node")
        .and_then(|n| n.dial_timeout("100.127.255.254:48187", Duration::from_millis(200)))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    env.new_string(json!({"elapsed_ms":started.elapsed().as_millis(),"error":error}).to_string())
        .unwrap()
        .into_raw()
}

#[cfg(debug_assertions)]
#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeNetworkTestState(
    env: JNIEnv,
    _: JObject,
) -> jni::sys::jstring {
    let state = NETWORK_TEST_STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    env.new_string(state.as_str())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn activity() -> Result<AndroidApp> {
    ACTIVITY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .context("Activity unavailable")
}

#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeScan(
    mut env: JNIEnv,
    _: JObject,
    value: JString,
) {
    if let Ok(s) = env.get_string(&value) {
        INPUT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(s.into());
    }
}

fn java_string(method: &str, arg: Option<&str>) -> Result<String> {
    let app = activity()?;
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let result = if let Some(arg) = arg {
        let s = env.new_string(arg)?;
        env.call_method(
            &activity,
            method,
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&s)],
        )
    } else {
        env.call_method(&activity, method, "()Ljava/lang/String;", &[])
    };
    let value = match result {
        Ok(value) => value,
        Err(error) => {
            let _ = env.exception_clear();
            return Err(error.into());
        }
    };
    let obj = value.l()?;
    if obj.is_null() {
        return Ok(String::new());
    }
    let string = JString::from(obj);
    let result = env.get_string(&string)?.into();
    Ok(result)
}
enum Message {
    Node(Arc<TailNode>),
    Network(Value),
    /// Result of a user-started sign in / sign out.
    NetworkOp(Value),
    NetworkInfo(Value),
    Paired(Session),
    /// value, request sequence number, started by the background poller
    Status(Value, u64, bool),
    Logs(Value),
    /// text, transient network hiccup, started by the background poller
    Error(String, bool, bool),
}
/// Typed check instead of matching error text.
fn transient(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::*;
    e.chain().any(|cause| {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return matches!(
                io.kind(),
                TimedOut
                    | WouldBlock
                    | ConnectionReset
                    | ConnectionAborted
                    | BrokenPipe
                    | UnexpectedEof
                    | Interrupted
            ) || io.raw_os_error() == Some(11);
        }
        if let Some(j) = cause.downcast_ref::<serde_json::Error>() {
            return j.is_eof();
        }
        false
    }) || {
        // The embedded Go network layer reports its own timeouts as plain text only.
        let text = e.to_string();
        text.contains("deadline") || text.contains("timed out") || text.contains("i/o timeout")
    }
}
/// Longest gap between two answers before the laptop counts as unreachable. A poll can take up to
/// 12 s plus the 5 s pause, so anything shorter flips between awake and lost on slow links.
const ONLINE_WINDOW: Duration = Duration::from_secs(30);
struct Mobile {
    node: Option<Arc<TailNode>>,
    session: Option<Session>,
    state: Value,
    network: Value,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    /// A user-started action (pairing, apply, pause...) is running. Shows the spinner.
    busy: bool,
    /// A silent background refresh is running. Never changes the layout or disables controls.
    polling: bool,
    seq: u64,
    applied: u64,
    error_from_poll: bool,
    seen_resume: Option<u64>,
    /// A refresh failed after we had already heard from the laptop. Cleared by the next success.
    lost: bool,
    /// The first refresh after opening the app has finished (it always runs, even if the saved
    /// data says the laptop sleeps, because it may have woken while the app was closed).
    probed: bool,
    started: Instant,
    banner: Option<(String, Instant)>,
    screen: ui::Screen,
    settings_section: usize,
    history_filter: usize,
    alternative_pairing: bool,
    details_open: bool,
    repeat_enabled: bool,
    schedule_enabled: bool,
    draft_backup: Option<Value>,
    open_when_ready: bool,
    /// Unix time of the newest laptop data held here (live or restored from the saved copy).
    data_epoch: Option<u64>,
    /// True while the numbers on screen came only from the saved copy.
    from_saved: bool,
    cache_dirty: bool,
    /// Every sleep the laptop reported, kept on the phone (viewed in Settings).
    history: Vec<Value>,
    last_saved: Instant,
    last_form: Value,
    phrase: String,
    pending_pair: bool,
    error: String,
    logs: String,
    now: bool,
    sh: i32,
    sm: i32,
    sp: bool,
    wh: i32,
    wm: i32,
    wp: bool,
    days: [bool; 7],
    confirm: Option<(String, Value)>,
    last_poll: Instant,
    last_ok: Option<Instant>,
    demo: bool,
}
fn call(node: Option<Arc<TailNode>>, session: &Session, r: &Value, demo: bool) -> Result<Value> {
    if demo
        && cfg!(debug_assertions)
        && (session.ip.is_loopback() || session.ip == std::net::Ipv4Addr::new(10, 0, 2, 2))
    {
        let mut stream = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::new(session.ip.into(), session.port),
            Duration::from_secs(5),
        )?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        exchange(&mut stream, r)
    } else {
        let node = node.context("Connect to the private network first")?;
        let mut stream = node.dial(&format!("{}:{}", session.ip, session.port))?;
        exchange(&mut stream, r)
    }
}
fn prepare_network(node: &Option<Arc<TailNode>>, demo: bool, tx: &Sender<Message>) -> Result<()> {
    if demo && cfg!(debug_assertions) {
        return Ok(());
    }
    let node = node
        .as_ref()
        .context("Private network is still starting. Try again shortly.")?;
    node.update_android_network(&java_string("networkSnapshot", None)?)?;
    let status = node.status()?;
    let state = status["BackendState"]
        .as_str()
        .unwrap_or("Starting")
        .to_string();
    let _ = tx.send(Message::NetworkInfo(status));
    match network_phase(&state) {
        NetworkPhase::Running => Ok(()),
        NetworkPhase::Connecting => bail!(NETWORK_STARTING),
        NetworkPhase::SignedOut => {
            bail!("Private network is signed out. Open Settings to sign in.")
        }
    }
}
impl Mobile {
    fn new(ctx: &egui::Context) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::BLACK;
        visuals.window_fill = Color32::BLACK;
        visuals.override_text_color = Some(Color32::from_gray(240));
        visuals.selection.bg_fill = Color32::from_gray(100);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(25, 23, 31);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(45, 36, 62);
        visuals.widgets.active.bg_fill = Color32::from_rgb(115, 72, 210);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(18, 18, 22);
        ctx.set_visuals(visuals);
        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10., 14.);
        style.spacing.button_padding = Vec2::new(18., 12.);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(17.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(17.));
        ctx.set_style(style);
        let (tx, rx) = mpsc::channel();
        let session = java_string("loadSession", None)
            .ok()
            .and_then(|s| serde_json::from_str::<Session>(&s).ok());
        let demo = cfg!(debug_assertions)
            && session.as_ref().is_some_and(|s| {
                s.ip.is_loopback() || s.ip == std::net::Ipv4Addr::new(10, 0, 2, 2)
            });
        let mut app = Self {
            node: None,
            session,
            state: json!({}),
            network: json!({}),
            tx,
            rx,
            busy: false,
            polling: false,
            seq: 0,
            applied: 0,
            error_from_poll: false,
            seen_resume: None,
            lost: false,
            probed: false,
            started: Instant::now(),
            banner: None,
            screen: ui::Screen::Home,
            settings_section: 0,
            history_filter: 0,
            alternative_pairing: false,
            details_open: false,
            repeat_enabled: false,
            schedule_enabled: true,
            draft_backup: None,
            open_when_ready: false,
            data_epoch: None,
            from_saved: false,
            cache_dirty: false,
            history: vec![],
            last_saved: Instant::now(),
            last_form: json!(null),
            phrase: String::new(),
            pending_pair: false,
            error: String::new(),
            logs: String::new(),
            now: false,
            sh: 11,
            sm: 0,
            sp: true,
            wh: 7,
            wm: 0,
            wp: false,
            days: [false; 7],
            confirm: None,
            last_poll: Instant::now(),
            last_ok: None,
            demo,
        };
        if app.session.is_some() {
            app.load_cache();
        }
        app.repeat_enabled = app.days.iter().any(|d| *d);
        app.last_form = app.form_value();
        app.start_network();
        app
    }
    fn cache_path() -> Option<PathBuf> {
        activity()
            .ok()?
            .internal_data_path()
            .map(|d| d.join("phone-cache.json"))
    }
    fn form_value(&self) -> Value {
        json!({"sh":self.sh,"sm":self.sm,"sp":self.sp,"wh":self.wh,"wm":self.wm,"wp":self.wp,
               "now":self.now,"days":self.days})
    }
    fn load_cache(&mut self) {
        let Some(c) = Self::cache_path().and_then(|p| PhoneCache::read(&p).ok().flatten()) else {
            return;
        };
        let f = &c.form;
        let int =
            |k: &str, lo: i64, hi: i64, d: i32| f[k].as_i64().map_or(d, |v| v.clamp(lo, hi) as i32);
        self.sh = int("sh", 1, 12, self.sh);
        self.sm = int("sm", 0, 59, self.sm);
        self.wh = int("wh", 1, 12, self.wh);
        self.wm = int("wm", 0, 59, self.wm);
        self.sp = f["sp"].as_bool().unwrap_or(self.sp);
        self.wp = f["wp"].as_bool().unwrap_or(self.wp);
        self.now = f["now"].as_bool().unwrap_or(false);
        if let Some(days) = f["days"].as_array() {
            for (i, d) in days.iter().take(7).enumerate() {
                self.days[i] = d.as_bool().unwrap_or(false);
            }
        }
        if c.state.is_object() && c.saved > 0 {
            self.seen_resume = c.state["last_resume"].as_u64();
            self.state = c.state;
            self.data_epoch = Some(c.saved);
            self.from_saved = true;
        }
        self.logs = c.logs;
        self.history = c.history;
        let incoming = self.state["history"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        merge_history(&mut self.history, &incoming, MAX_HISTORY);
    }
    fn save_cache(&mut self) {
        self.cache_dirty = false;
        self.last_saved = Instant::now();
        if self.session.is_none() {
            return;
        }
        if let Some(path) = Self::cache_path() {
            let _ = PhoneCache {
                saved: self.data_epoch.unwrap_or(0),
                form: self
                    .draft_backup
                    .clone()
                    .unwrap_or_else(|| self.form_value()),
                state: self.state.clone(),
                logs: self.logs.clone(),
                history: self.history.clone(),
            }
            .write(&path);
        }
    }
    fn clear_saved(&mut self) {
        if let Some(path) = Self::cache_path() {
            PhoneCache::clear(&path);
        }
        self.state = json!({});
        self.logs.clear();
        self.history.clear();
        self.data_epoch = None;
        self.from_saved = false;
        self.seen_resume = None;
        self.cache_dirty = false;
    }
    fn forget_laptop(&mut self) {
        let _ = java_string("storeSession", Some(""));
        self.clear_saved();
        self.session = None;
        self.last_ok = None;
    }
    fn apply_network(&mut self, v: Value) {
        if self.open_when_ready {
            if let Some(url) = v["AuthURL"]
                .as_str()
                .filter(|u| u.starts_with("https://login.tailscale.com/"))
            {
                self.open_when_ready = false;
                let _ = java_string("openBrowser", Some(url));
            }
        }
        self.network = v;
    }
    /// Sign in or out of Tailscale on this phone (runs off the UI thread).
    fn network_account(&mut self, sign_out: bool) {
        let Some(node) = self.node.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        self.open_when_ready = !sign_out;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Value> {
                if sign_out {
                    node.logout()?;
                } else {
                    node.login()?;
                }
                std::thread::sleep(Duration::from_millis(600));
                node.status()
            })();
            let _ = tx.send(match result {
                Ok(v) => Message::NetworkOp(v),
                Err(e) => Message::Error(e.to_string(), transient(&e), false),
            });
        });
    }
    fn start_network(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result: Result<Arc<TailNode>> = (|| {
                let app = activity()?;
                let dir = app
                    .internal_data_path()
                    .context("Private app storage unavailable")?;
                let library =
                    PathBuf::from(java_string("libraryDirectory", None)?).join("libtailscale.so");
                let snapshot = java_string("networkSnapshot", None)?;
                let node = TailNode::new_android(
                    &library,
                    &dir.join("tailnet"),
                    "rtc-sleeper-android",
                    &snapshot,
                )?;
                // tsnet restores saved credentials and starts login only if needed.
                Ok(node)
            })();
            let _ = tx.send(match result {
                Ok(node) => Message::Node(node),
                Err(e) => Message::Error(format!("{e:#}"), transient(&e), false),
            });
        });
    }
    fn network_status(&mut self) {
        if self.busy || self.polling {
            return;
        }
        if let Some(node) = self.node.clone() {
            self.polling = true;
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let result = java_string("networkSnapshot", None)
                    .and_then(|snapshot| node.update_android_network(&snapshot))
                    .and_then(|_| node.status());
                let _ = tx.send(match result {
                    Ok(s) => Message::Network(s),
                    Err(e) => Message::Error(e.to_string(), transient(&e), true),
                });
            });
        }
    }
    fn pair(&mut self) {
        if self.busy {
            return;
        }
        let code = match ConnectionCode::parse(&self.phrase, cfg!(debug_assertions)) {
            Ok(t) => t,
            Err(e) => {
                self.error = e.to_string();
                return;
            }
        };
        let ticket = &code.pairing;
        self.demo = cfg!(debug_assertions)
            && (ticket.ip.is_loopback() || ticket.ip == std::net::Ipv4Addr::new(10, 0, 2, 2));
        let temp = Session {
            token: String::new(),
            device: "Android".into(),
            ip: ticket.ip,
            port: ticket.port,
        };
        let name = java_string("deviceName", None).unwrap_or_else(|_| "Android phone".into());
        // Do not send the Tailscale enrollment key in the application pairing RPC.
        let pairing_uri = match ticket.uri() {
            Ok(uri) => uri,
            Err(_) => {
                self.error = "Invalid pairing code".into();
                return;
            }
        };
        let r = json!({"op":"pair","code":pairing_uri,"device":name});
        let node = self.node.clone();
        let demo = self.demo;
        let tx = self.tx.clone();
        self.busy = true;
        self.error.clear();
        self.open_when_ready = false;
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                if code.auth_key.is_some() && !demo {
                    let n = node
                        .as_ref()
                        .context("Private network is still starting; try again shortly")?;
                    n.update_android_network(&java_string("networkSnapshot", None)?)?;
                    n.enroll_and_wait(
                        code.auth_key.as_deref(),
                        Duration::from_secs(55),
                        |status| {
                            let _ = tx.send(Message::NetworkInfo(status));
                        },
                    )?;
                }
                prepare_network(&node, demo, &tx)
            })()
            .and_then(|_| call(node, &temp, &r, demo))
            .and_then(|v| Ok(serde_json::from_value(v)?));
            let _ = tx.send(match result {
                Ok(session) => Message::Paired(session),
                Err(e) => Message::Error(e.to_string(), transient(&e), false),
            });
        });
    }
    /// User-started command: always allowed, even while a silent refresh is in flight.
    fn command(&mut self, op: &str, payload: Value) {
        self.dispatch(op, payload, false);
    }
    /// Silent refresh: skipped while anything else is running.
    fn poll(&mut self) {
        self.dispatch("status", json!({}), true);
    }
    fn dispatch(&mut self, op: &str, payload: Value, background: bool) {
        if self.busy || (background && self.polling) {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        self.seq += 1;
        let seq = self.seq;
        let r = session.request(op, payload);
        let node = self.node.clone();
        let tx = self.tx.clone();
        let demo = self.demo;
        let op = op.to_string();
        if background {
            self.polling = true;
        } else {
            self.busy = true;
            self.error.clear();
            self.error_from_poll = false;
        }
        std::thread::spawn(move || {
            let result =
                prepare_network(&node, demo, &tx).and_then(|_| call(node, &session, &r, demo));
            let _ = tx.send(match result {
                Ok(v) if op == "logs" => Message::Logs(v),
                Ok(v) => Message::Status(v, seq, background),
                Err(e) => Message::Error(e.to_string(), transient(&e), background),
            });
        });
    }
    fn configuration(&self) -> Value {
        let time = |h, m, pm| format!("{:02}:{:02}", h % 12 + if pm { 12 } else { 0 }, m);
        json!({"sleep_time":time(self.sh,self.sm,self.sp),"wake_time":time(self.wh,self.wm,self.wp),"now":self.now,"days":if self.now{Vec::new()}else{self.days.iter().enumerate().filter_map(|(i,on)|on.then_some(i)).collect::<Vec<_>>()}})
    }
    fn messages(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            if let Message::NetworkInfo(v) = message {
                self.network = v;
                continue;
            }
            self.last_poll = Instant::now();
            match message {
                Message::Node(node) => {
                    self.busy = false;
                    #[cfg(debug_assertions)]
                    {
                        *TEST_NODE
                            .get_or_init(Default::default)
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(node.clone());
                    }
                    self.node = Some(node);
                    self.error.clear();
                    self.last_poll = Instant::now() - Duration::from_secs(5);
                }
                Message::Network(v) => {
                    self.polling = false;
                    #[cfg(debug_assertions)]
                    {
                        *NETWORK_TEST_STATE
                            .get_or_init(Default::default)
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            v["BackendState"].as_str().unwrap_or("").into();
                    }
                    self.apply_network(v);
                }
                Message::NetworkOp(v) => {
                    self.busy = false;
                    self.polling = false;
                    self.error.clear();
                    self.apply_network(v);
                }
                Message::Paired(session) => {
                    self.busy = false;
                    self.pending_pair = false;
                    match serde_json::to_string(&session)
                        .ok()
                        .and_then(|s| java_string("storeSession", Some(&s)).ok())
                    {
                        Some(_) => {
                            self.session = Some(session);
                            self.phrase.clear();
                            self.error.clear();
                            self.last_poll = Instant::now() - Duration::from_secs(5);
                        }
                        None => self.error = "Cannot securely store this device pairing".into(),
                    }
                }
                Message::Status(v, seq, background) => {
                    self.probed = true;
                    if background {
                        self.polling = false;
                    } else {
                        self.busy = false;
                    }
                    // A refresh that was started before a later command must not overwrite
                    // that command's newer result.
                    if seq >= self.applied {
                        self.applied = seq;
                        let new_resume = v["last_resume"].as_u64();
                        let had_status = self.last_ok.is_some() || self.from_saved;
                        let was_lost = std::mem::take(&mut self.lost);
                        let by_system = v["history"]
                            .as_array()
                            .and_then(|h| h.last())
                            .is_some_and(|r| r["source"] == "system");
                        if had_status {
                            if new_resume.is_some_and(|n| self.seen_resume.is_none_or(|o| n > o)) {
                                self.banner = Some((
                                    if by_system {
                                        "Laptop woke up and is back online. It was put to sleep from the system, not by RTC Sleeper."
                                    } else {
                                        "Laptop woke up and is back online"
                                    }
                                    .into(),
                                    Instant::now(),
                                ));
                            } else if was_lost {
                                self.banner =
                                    Some(("Laptop is back online".into(), Instant::now()));
                            }
                        }
                        if new_resume.is_some() {
                            self.seen_resume = new_resume;
                        }
                        self.state = v;
                        let incoming = self.state["history"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default();
                        merge_history(&mut self.history, &incoming, MAX_HISTORY);
                        self.data_epoch = Some(now());
                        self.from_saved = false;
                        self.cache_dirty = true;
                        self.last_ok = Some(Instant::now());
                        if !background || self.error_from_poll {
                            self.error.clear();
                            self.error_from_poll = false;
                        }
                    }
                }
                Message::Logs(v) => {
                    self.busy = false;
                    self.logs = serde_json::to_string_pretty(&v).unwrap_or_default();
                    self.cache_dirty = true;
                    self.last_ok = Some(Instant::now());
                }
                Message::Error(e, is_transient, background) => {
                    if e != NETWORK_STARTING {
                        self.probed = true;
                    }
                    if background {
                        self.polling = false;
                    } else {
                        self.busy = false;
                    }
                    #[cfg(debug_assertions)]
                    {
                        *NETWORK_TEST_STATE
                            .get_or_init(Default::default)
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            format!("error: {e}");
                    }
                    if background && e == NETWORK_STARTING {
                        // Normal while the saved login is restored right after the app opens.
                        continue;
                    }
                    if background && self.last_ok.is_some() {
                        self.lost = true;
                    }
                    if background && is_transient {
                        // A passing hiccup during a silent refresh: keep the last known status.
                        // "Connection lost" appears by itself if it lasts.
                        continue;
                    }
                    self.error = if is_transient {
                        if sleeping_until(&self.state, false, now()).is_some() {
                            "No answer. The laptop is probably asleep.".into()
                        } else {
                            "Laptop connection timed out or was interrupted. Refresh status to retry. No action was automatically repeated.".into()
                        }
                    } else {
                        e
                    };
                    self.error_from_poll = background;
                }
                Message::NetworkInfo(_) => unreachable!(),
            }
        }
    }
}

#[path = "ui.rs"]
mod ui;

fn toggle(ui: &mut egui::Ui, value: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        let (size, response) = ui.allocate_exact_size(Vec2::new(54., 30.), egui::Sense::click());
        if response.clicked() {
            *value = !*value;
        }
        let t = ui.ctx().animate_bool(response.id, *value);
        let color = if *value {
            ui::ACCENT
        } else {
            Color32::from_gray(45)
        };
        ui.painter().rect_filled(size, 15., color);
        let center = egui::pos2(
            egui::lerp((size.left() + 15.)..=(size.right() - 15.), t),
            size.center().y,
        );
        ui.painter().circle_filled(
            center,
            11.,
            if *value {
                Color32::BLACK
            } else {
                Color32::WHITE
            },
        );
    });
}
fn time_fields(ui: &mut egui::Ui, name: &str, h: &mut i32, m: &mut i32, pm: &mut bool) {
    ui.label(RichText::new(name).strong());
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(h)
                .range(1..=12)
                .speed(0.15)
                .custom_formatter(|v, _| format!("{v:02.0}")),
        );
        ui.label(":");
        ui.add(
            egui::DragValue::new(m)
                .range(0..=59)
                .speed(0.2)
                .custom_formatter(|v, _| format!("{v:02.0}")),
        );
        if ui.button(if *pm { "PM" } else { "AM" }).clicked() {
            *pm = !*pm;
        }
    });
}
impl eframe::App for Mobile {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.messages();
        let inputs = INPUT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
            .collect::<Vec<_>>();
        for code in inputs {
            if let Some(saved) = code.strip_prefix("session:") {
                if cfg!(debug_assertions) {
                    if let Ok(session) = serde_json::from_str::<Session>(saved) {
                        if session.ip.is_loopback()
                            || session.ip == std::net::Ipv4Addr::new(10, 0, 2, 2)
                        {
                            self.demo = true;
                            self.session = Some(session);
                            self.last_poll = Instant::now() - Duration::from_secs(5);
                        }
                    }
                }
            } else if let Some(code) = code.strip_prefix("demo:") {
                if cfg!(debug_assertions) {
                    self.demo = true;
                    self.phrase = code.into();
                }
            } else {
                self.phrase = code;
                self.pending_pair = !self.phrase.trim().is_empty();
            }
        }
        if self.pending_pair && !self.busy && self.node.is_some() {
            self.pending_pair = false;
            self.pair();
        }
        // Silent refresh: never while an action is running or a confirmation is open.
        let form = self.form_value();
        if form != self.last_form {
            self.last_form = form;
            self.cache_dirty = true;
        }
        if self.cache_dirty && self.last_saved.elapsed() > Duration::from_secs(2) {
            self.save_cache();
        }
        let reachable = self.last_ok.is_some_and(|t| t.elapsed() < ONLINE_WINDOW);
        // Believed asleep: do not knock until the wake time (or the user presses Refresh).
        let asleep = self.probed && sleeping_until(&self.state, reachable, now()).is_some();
        let lost_for = self.last_ok.map_or(self.started.elapsed(), |t| t.elapsed());
        let interval = if reachable {
            5
        } else if lost_for < Duration::from_secs(90) {
            3
        } else {
            15 // unreachable for a while: stop draining the battery with 3 s retries
        };
        if !asleep
            && !self.busy
            && !self.polling
            && self.confirm.is_none()
            && self.last_poll.elapsed() > Duration::from_secs(interval)
        {
            self.last_poll = Instant::now();
            if self.session.is_some() {
                self.poll();
            } else {
                self.network_status();
            }
        }
        self.render(ctx);
        #[cfg(debug_assertions)]
        {
            *CONNECTION_TEST_STATE
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                json!({"busy":self.busy,"status":self.state["status"],"error":self.error})
                    .to_string();
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
#[no_mangle]
pub fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Warn),
    );
    *ACTIVITY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(app.clone());
    let options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "RTC Sleeper",
        options,
        Box::new(|cc| Ok(Box::new(Mobile::new(&cc.egui_ctx)))),
    ) {
        log::error!("UI startup failed: {e}");
    }
}
