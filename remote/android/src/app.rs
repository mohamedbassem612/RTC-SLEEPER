use crate::laptops::{cache_filename, decode, same_laptop};
use android_activity::AndroidApp;
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText, Vec2};
use jni::{
    objects::{JObject, JString, JValue},
    JNIEnv, JavaVM,
};
use rtc_remote_core::cache::{merge_history, PhoneCache, MAX_HISTORY};
use rtc_remote_core::presence::{
    dur, network_phase, presence, schedule_label, sleep_entry, sleeping_until, NetworkPhase,
    NETWORK_STARTING,
};
use rtc_remote_core::{tailnet::TailNode, *};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

#[path = "connection.rs"]
mod connection;
use connection::{is_demo_address, Connector, Route, RPC_TIMEOUT};

static INPUT: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static ACTIVITY: OnceLock<Mutex<Option<AndroidApp>>> = OnceLock::new();
static WINDOW_INSETS: Mutex<[i32; 4]> = Mutex::new([0; 4]);
static CONNECTION_CHANGES: AtomicU64 = AtomicU64::new(0);
static BACK_PRESSED: AtomicU64 = AtomicU64::new(0);
static REPAINT_CTX: OnceLock<egui::Context> = OnceLock::new();
/// Layout is designed for this shortest-side width in dp; the UI scales relative to it.
const REFERENCE_DP: f32 = 390.;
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
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeLocalWifiTest(
    mut env: JNIEnv,
    _: JObject,
    value: JString,
) -> jni::sys::jstring {
    let result = (|| -> Result<Value> {
        let address: String = env.get_string(&value)?.into();
        connection::test_local_wifi(&address)
    })()
    .unwrap_or_else(|error| json!({"error": error.to_string()}));
    env.new_string(result.to_string()).unwrap().into_raw()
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
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeConnectionChanged(
    _: JNIEnv,
    _: JObject,
) {
    CONNECTION_CHANGES.fetch_add(1, Ordering::Relaxed);
}

#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeBackPressed(
    _: JNIEnv,
    _: JObject,
) {
    BACK_PRESSED.fetch_add(1, Ordering::Relaxed);
    if let Some(ctx) = REPAINT_CTX.get() {
        ctx.request_repaint();
    }
}

#[no_mangle]
pub extern "system" fn Java_com_mohamedbassem_rtcsleeper_MainActivity_nativeSetInsets(
    _: JNIEnv,
    _: JObject,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    *WINDOW_INSETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = [left, top, right, bottom];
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
    /// Result, request sequence number, background poll, logs operation.
    Reply(Result<(Value, Route)>, u64, bool, bool),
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

#[derive(Default)]
struct BackgroundReads {
    network: bool,
    status: Option<u64>,
    superseded: Option<u64>,
}

impl BackgroundReads {
    fn running(&self) -> bool {
        self.network || self.status.is_some()
    }

    // Let a new route be tried while one obsolete read drains. This bounds
    // concurrency even if the network flaps repeatedly.
    fn supersede_status(&mut self) {
        if self.superseded.is_none() {
            self.superseded = self.status.take();
        }
    }

    fn finish_status(&mut self, seq: u64) -> bool {
        if self.status == Some(seq) {
            self.status = None;
            true
        } else {
            if self.superseded == Some(seq) {
                self.superseded = None;
            }
            false
        }
    }
}

struct Mobile {
    node: Option<Arc<TailNode>>,
    connector: Arc<Connector>,
    session: Option<Session>,
    laptops: Vec<Session>,
    state: Value,
    network: Value,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    /// A user-started action (pairing, apply, pause...) is running. Shows the spinner.
    busy: bool,
    background: BackgroundReads,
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
    page_transition: ui::PageTransition,
    sleep_sheet: bool,
    sleep_sheet_drag: f32,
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
    last_route: Option<Route>,
    network_generation: u64,
    refresh_requested: bool,
    demo: bool,
}
impl Mobile {
    fn new(ctx: &egui::Context) -> Self {
        let _ = REPAINT_CTX.set(ctx.clone());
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
        let (mut laptops, legacy) = decode(&java_string("loadSession", None).unwrap_or_default());
        laptops.retain(|s| tail_ip(s.ip) || cfg!(debug_assertions) && is_demo_address(s.ip));
        let session = laptops.first().cloned();
        let demo =
            cfg!(debug_assertions) && session.as_ref().is_some_and(|s| is_demo_address(s.ip));
        let mut app = Self {
            node: None,
            connector: Arc::new(Connector::default()),
            session,
            laptops,
            state: json!({}),
            network: json!({}),
            tx,
            rx,
            busy: false,
            background: BackgroundReads::default(),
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
            page_transition: ui::PageTransition::default(),
            sleep_sheet: false,
            sleep_sheet_drag: 0.,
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
            last_route: None,
            network_generation: CONNECTION_CHANGES.load(Ordering::Relaxed),
            refresh_requested: true,
            demo,
        };
        if let Some(path) = app.cache_path() {
            if legacy && !path.exists() {
                let _ = std::fs::rename(path.with_file_name("phone-cache.json"), &path);
            }
            app.load_cache();
        }
        app.repeat_enabled = app.days.iter().any(|d| *d);
        app.last_form = app.form_value();
        app
    }
    fn cache_path(&self) -> Option<PathBuf> {
        let session = self.session.as_ref()?;
        activity()
            .ok()?
            .internal_data_path()
            .map(|d| d.join(cache_filename(session)))
    }
    fn form_value(&self) -> Value {
        json!({"sh":self.sh,"sm":self.sm,"sp":self.sp,"wh":self.wh,"wm":self.wm,"wp":self.wp,
               "now":self.now,"days":self.days})
    }
    fn load_cache(&mut self) {
        let Some(c) = self
            .cache_path()
            .and_then(|p| PhoneCache::read(&p).ok().flatten())
        else {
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
        if let Some(path) = self.cache_path() {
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
        if let Some(path) = self.cache_path() {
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
    fn adding_laptop(&self) -> bool {
        self.screen == ui::Screen::Settings && self.settings_section == ui::ADD_LAPTOP
    }
    fn select_laptop(&mut self, index: usize) {
        let mut laptops = self.laptops.clone();
        let selected = laptops.remove(index);
        laptops.insert(0, selected);
        self.store_laptops(laptops);
    }
    fn forget_laptop(&mut self) {
        let Some(current) = self.session.as_ref() else {
            return;
        };
        let path = self.cache_path();
        let mut laptops = self.laptops.clone();
        laptops.retain(|s| !same_laptop(s, current));
        if self.store_laptops(laptops) {
            if let Some(path) = path {
                PhoneCache::clear(&path);
            }
        }
    }
    fn store_laptops(&mut self, laptops: Vec<Session>) -> bool {
        let stored = serde_json::to_string(&laptops)
            .ok()
            .and_then(|s| java_string("storeSession", Some(&s)).ok());
        if stored.is_none() {
            self.error = "Cannot securely save the laptop list".into();
            self.error_from_poll = false;
            return false;
        }
        self.laptops = laptops;
        self.activate_laptop(self.laptops.first().cloned());
        true
    }
    fn activate_laptop(&mut self, session: Option<Session>) {
        if self.cache_dirty {
            self.save_cache();
        }
        self.connector = Arc::new(self.connector.for_another_laptop());
        self.demo =
            cfg!(debug_assertions) && session.as_ref().is_some_and(|s| is_demo_address(s.ip));
        self.session = session;
        self.state = json!({});
        self.logs.clear();
        self.history.clear();
        self.data_epoch = None;
        self.from_saved = false;
        self.seen_resume = None;
        self.last_ok = None;
        self.last_route = None;
        self.lost = false;
        self.probed = false;
        self.started = Instant::now();
        self.banner = None;
        self.error.clear();
        self.error_from_poll = false;
        self.details_open = false;
        self.sleep_sheet = false;
        self.sleep_sheet_drag = 0.;
        self.history_filter = 0;
        self.schedule_enabled = true;
        self.draft_backup = None;
        self.open_when_ready = false;
        self.confirm = None;
        self.phrase.clear();
        self.alternative_pairing = false;
        self.now = false;
        (self.sh, self.sm, self.sp) = (11, 0, true);
        (self.wh, self.wm, self.wp) = (7, 0, false);
        self.days = [false; 7];
        self.load_cache();
        self.repeat_enabled = self.days.iter().any(|d| *d);
        self.last_form = self.form_value();
        self.applied = self.seq + 1;
        self.background.supersede_status();
        self.refresh_requested = true;
        self.screen = ui::Screen::Home;
        self.settings_section = 0;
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
        #[cfg(debug_assertions)]
        {
            *NETWORK_TEST_STATE
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                v["BackendState"].as_str().unwrap_or("").into();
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
        self.read_network(false);
    }
    fn read_network(&mut self, background: bool) {
        if self.busy || self.background.running() {
            return;
        }
        if background {
            self.background.network = true;
        } else {
            self.busy = true;
        }
        let tx = self.tx.clone();
        let connector = self.connector.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match connector.network_status(&tx) {
                Ok(v) if background => Message::Network(v),
                Ok(v) => Message::NetworkOp(v),
                Err(e) => Message::Error(format!("{e:#}"), transient(&e), background),
            });
        });
    }
    fn pair(&mut self) {
        if self.busy {
            return;
        }
        let ticket = match PairTicket::parse(&self.phrase, cfg!(debug_assertions)) {
            Ok(t) => t,
            Err(e) => {
                self.error = e.to_string();
                return;
            }
        };
        let demo = cfg!(debug_assertions) && is_demo_address(ticket.ip);
        let temp = Session {
            token: String::new(),
            device: "Android".into(),
            ip: ticket.ip,
            port: ticket.port,
        };
        if self.laptops.iter().any(|laptop| same_laptop(laptop, &temp)) {
            self.error = "This laptop is already in My Devices".into();
            self.error_from_poll = false;
            return;
        }
        let name = java_string("deviceName", None).unwrap_or_else(|_| "Android phone".into());
        let r = json!({"op":"pair","code":self.phrase,"device":name});
        let connector = self.connector.clone();
        let tx = self.tx.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let result = connector
                .call(&temp, &r, demo, RPC_TIMEOUT, &tx)
                .and_then(|(v, _)| {
                    let session: Session = serde_json::from_value(v)?;
                    anyhow::ensure!(
                        same_laptop(&session, &temp),
                        "Pairing returned a different laptop address"
                    );
                    Ok(session)
                });
            let _ = tx.send(match result {
                Ok(session) => Message::Paired(session),
                Err(e) => Message::Error(e.to_string(), transient(&e), false),
            });
        });
    }
    /// User-started command: always allowed, even while a silent refresh is in flight.
    fn command(&mut self, op: &str, payload: Value) {
        if op == "status" {
            self.connector.retry_lan();
        }
        self.dispatch(op, payload, false, RPC_TIMEOUT);
    }
    /// Silent refresh: skipped while anything else is running.
    fn poll(&mut self, urgent: bool) {
        let timeout = if urgent || !self.probed {
            Duration::from_secs(3)
        } else {
            RPC_TIMEOUT
        };
        self.dispatch("status", json!({}), true, timeout);
    }
    fn dispatch(&mut self, op: &str, payload: Value, background: bool, timeout: Duration) {
        if self.busy || (background && self.background.running()) {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        self.seq += 1;
        let seq = self.seq;
        let r = session.request(op, payload);
        let connector = self.connector.clone();
        let tx = self.tx.clone();
        let demo = self.demo;
        let logs = op == "logs";
        if background {
            self.background.status = Some(seq);
        } else {
            self.busy = true;
            self.error.clear();
            self.error_from_poll = false;
        }
        std::thread::spawn(move || {
            let result = connector.call(&session, &r, demo, timeout, &tx);
            let _ = tx.send(Message::Reply(result, seq, background, logs));
        });
    }
    fn configuration(&self) -> Value {
        let time = |h, m, pm| format!("{:02}:{:02}", h % 12 + if pm { 12 } else { 0 }, m);
        json!({"sleep_time":time(self.sh,self.sm,self.sp),"wake_time":time(self.wh,self.wm,self.wp),"now":self.now,"days":if self.now{Vec::new()}else{self.days.iter().enumerate().filter_map(|(i,on)|on.then_some(i)).collect::<Vec<_>>()}})
    }
    fn messages(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            if let Message::NetworkInfo(v) = message {
                self.apply_network(v);
                continue;
            }
            match message {
                Message::Node(node) => {
                    #[cfg(debug_assertions)]
                    {
                        *TEST_NODE
                            .get_or_init(Default::default)
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(node.clone());
                    }
                    self.node = Some(node);
                }
                Message::Network(v) => {
                    self.last_poll = Instant::now();
                    self.background.network = false;
                    self.apply_network(v);
                    if self.error_from_poll {
                        self.error.clear();
                        self.error_from_poll = false;
                    }
                }
                Message::NetworkOp(v) => {
                    self.busy = false;
                    self.error.clear();
                    self.apply_network(v);
                    self.refresh_requested = true;
                }
                Message::Paired(session) => {
                    self.busy = false;
                    let mut laptops = self.laptops.clone();
                    laptops.insert(0, session);
                    self.store_laptops(laptops);
                }
                Message::Reply(result, seq, background, logs) => {
                    if background {
                        if !self.background.finish_status(seq) {
                            continue;
                        }
                    } else {
                        self.busy = false;
                    }
                    // A refresh that was started before a later command must not overwrite
                    // that command's newer result.
                    if seq < self.applied {
                        continue;
                    }
                    self.last_poll = Instant::now();
                    self.applied = seq;
                    match result {
                        Ok((v, route)) => {
                            if logs {
                                self.logs = serde_json::to_string_pretty(&v).unwrap_or_default();
                            } else {
                                self.apply_laptop_status(v);
                            }
                            self.cache_dirty = true;
                            self.last_ok = Some(Instant::now());
                            self.last_route = Some(route);
                            if !background || self.error_from_poll {
                                self.error.clear();
                                self.error_from_poll = false;
                            }
                        }
                        Err(error) => {
                            self.connection_error(error.to_string(), transient(&error), background);
                        }
                    }
                }
                Message::Error(e, is_transient, background) => {
                    self.last_poll = Instant::now();
                    if background {
                        self.background.network = false;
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
                    self.connection_error(e, is_transient, background);
                }
                Message::NetworkInfo(_) => unreachable!(),
            }
        }
    }

    fn apply_laptop_status(&mut self, status: Value) {
        let new_resume = status["last_resume"].as_u64();
        let had_status = self.last_ok.is_some() || self.from_saved;
        let was_lost = std::mem::take(&mut self.lost);
        let by_system = status["history"]
            .as_array()
            .and_then(|h| h.last())
            .is_some_and(|r| r["source"] == "system");
        if had_status {
            if new_resume.is_some_and(|n| self.seen_resume.is_none_or(|o| n > o)) {
                let banner = if by_system {
                    "Laptop woke up and is back online. It was put to sleep from the system, not by RTC Sleeper."
                } else {
                    "Laptop woke up and is back online"
                };
                self.banner = Some((banner.into(), Instant::now()));
            } else if was_lost {
                self.banner = Some(("Laptop is back online".into(), Instant::now()));
            }
        }
        if new_resume.is_some() {
            self.seen_resume = new_resume;
        }
        if let Some(incoming) = status["history"].as_array() {
            merge_history(&mut self.history, incoming, MAX_HISTORY);
        }
        self.state = status;
        self.probed = true;
        self.data_epoch = Some(now());
        self.from_saved = false;
    }

    fn connection_error(&mut self, error: String, is_transient: bool, background: bool) {
        if error != NETWORK_STARTING {
            self.probed = true;
        } else if background {
            // Saved Tailscale credentials may still be restoring. The next poll follows promptly.
            return;
        }
        if background && self.last_ok.is_some() {
            self.lost = true;
        }
        if background && is_transient {
            // Keep the last verified state during brief failures; automatic polling continues.
            return;
        }
        self.error = if is_transient {
            if sleeping_until(&self.state, false, now()).is_some() {
                "No answer. The laptop is probably asleep.".into()
            } else {
                "Laptop connection timed out or was interrupted. Check status before sending another command.".into()
            }
        } else {
            error
        };
        self.error_from_poll = background;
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
impl Mobile {
    /// Scales the whole UI with the screen's shortest side (in dp), so small phones and
    /// tablets keep the same proportions as the reference phone.
    fn apply_screen_scale(&self, ctx: &egui::Context) {
        let native = ctx
            .input(|i| i.viewport().native_pixels_per_point)
            .unwrap_or(1.)
            .max(0.1);
        let size = ctx.viewport_rect().size() * ctx.pixels_per_point();
        let short_dp = size.x.min(size.y) / native;
        if short_dp < 100. {
            return;
        }
        let zoom = ((short_dp / REFERENCE_DP).clamp(0.8, 1.6) * 20.).round() / 20.;
        if (ctx.zoom_factor() - zoom).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }
    }
}
impl eframe::App for Mobile {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // NativeActivity's winit input queue consumes Back before Java can receive it.
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: egui::Key::BrowserBack,
                pressed,
                ..
            } = event
            {
                if !pressed {
                    BACK_PRESSED.fetch_add(1, Ordering::Relaxed);
                }
                false
            } else {
                true
            }
        });
        let [left, top, right, bottom] = *WINDOW_INSETS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let scale = input.viewport().native_pixels_per_point.unwrap_or(1.) * ctx.zoom_factor();
        input.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
            left: left as f32 / scale,
            top: top as f32 / scale,
            right: right as f32 / scale,
            bottom: bottom as f32 / scale,
        }));
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.messages();
        self.apply_screen_scale(ctx);
        let back = BACK_PRESSED.swap(0, Ordering::Relaxed);
        if back > 0 && !self.handle_back() {
            // Nothing left to close: behave like a normal launcher app.
            let _ = java_string("exitApp", None);
        }
        let generation = CONNECTION_CHANGES.load(Ordering::Relaxed);
        if generation != self.network_generation {
            self.network_generation = generation;
            self.refresh_requested = true;
            self.connector.retry_lan();
        }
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
                        if !self.busy && is_demo_address(session.ip) {
                            self.activate_laptop(Some(session));
                        }
                    }
                }
            } else if let Some(code) = code.strip_prefix("demo:") {
                if cfg!(debug_assertions) {
                    self.phrase = code.into();
                }
            } else {
                self.phrase = code;
            }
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
        let phase = network_phase(self.network["BackendState"].as_str().unwrap_or("Starting"));
        let interval = if reachable && !self.lost {
            Duration::from_secs(5)
        } else if !self.demo
            && (phase == NetworkPhase::Connecting && self.error.is_empty()
                || (phase == NetworkPhase::SignedOut && self.session.is_some()
                    && self.started.elapsed() < Duration::from_secs(8)))
        {
            Duration::from_millis(400)
        } else if self.session.is_none() || (!self.demo && phase == NetworkPhase::SignedOut) {
            Duration::from_secs(5)
        } else if lost_for < Duration::from_secs(90) {
            Duration::from_millis(1500)
        } else {
            Duration::from_secs(15)
        };
        if self.refresh_requested && !self.busy && self.confirm.is_none() {
            self.background.supersede_status();
        }
        if (self.refresh_requested || !asleep || self.adding_laptop())
            && !self.busy
            && !self.background.running()
            && self.confirm.is_none()
            && (self.refresh_requested || self.last_poll.elapsed() >= interval)
        {
            let urgent = std::mem::take(&mut self.refresh_requested);
            self.last_poll = Instant::now();
            if self.session.is_some() && !self.adding_laptop() {
                self.poll(urgent);
            } else {
                self.read_network(true);
            }
        }
        self.render(ctx);
        #[cfg(debug_assertions)]
        {
            *CONNECTION_TEST_STATE
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                json!({"busy":self.busy,"polling":self.background.running(),"status":self.state["status"],
                       "error":self.error,"lost":self.lost,"generation":self.network_generation,
                       "route":self.last_route.map(|route| format!("{route:?}"))})
                    .to_string();
        }
        let repaint = if self.background.running() || self.busy { 100 } else { 250 };
        ctx.request_repaint_after(Duration::from_millis(repaint));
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
