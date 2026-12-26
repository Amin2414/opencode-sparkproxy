//! Background engine: watches OpenCode, detects the free-limit error (SSE +
//! log tail) and performs the full recovery flow:
//!   limit hit -> mark current country used -> kill ALL OpenCode windows/processes
//!   -> switch/connect SparkProxy VPN to the next unused country
//!   -> relaunch OpenCode -> wait for the service + same session
//!   -> send "continue" to that chat.
//! It also handles tray requests (pause/stop, disconnect, exit) and
//! disconnects SparkProxy when OpenCode is closed manually.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
};

use crate::countries::{Country, COUNTRIES};
use crate::http::SseConn;
use crate::opencode::{self, Service};
use crate::spark;
use crate::state;
use crate::util;
use crate::log;

pub const QUIET_MS: i64 = 4000;
pub const MAX_PENDING_MS: i64 = 90_000;
/// If the free limit comes back this soon after `continue` was sent in the
/// country we just switched to, that country could not bypass the limit and
/// is remembered as not working (tried last from then on).
pub const QUICK_FAIL_MS: i64 = 20_000;
const CONTINUE_TEXT: &str = "continue";
const ALL_USED_TEXT: &str = "Bütün SparkProxy ölkələri bu gün üçün istifadə olunub ({used}/{total}).\n\nOpenCode-un pulsuz limiti hələ də doludur; bu gün üçün əlavə ölkə qalmadı.\nLimit 00:00 UTC-də (Bakı vaxtı ilə 04:00) sıfırlanır — sabah yenidən işləyəcək.\n\n«continue» göndərilmədi.";
const CONNECT_FAIL_TEXT: &str = "SparkProxy VPN-ə qoşulmaq alınmadı (ardıcıl 3 cəhd uğursuz).\n\nBu gün istifadə olunmuş ölkələr: {used}/{total}.\n«continue» göndərilmədi. SparkProxy pəncərəsini açıb vəziyyəti yoxlayın.";

// ------------------------------------------------------------------ tray snapshot
#[derive(Clone, Debug, Default)]
pub struct UiSnapshot {
    pub paused: bool,
    pub busy: Option<String>,
    pub oc_running: bool,
    pub service_found: bool,
    pub spark_connected: bool,
    pub spark_country: String,
    pub spark_selected: String,
    pub used: Vec<String>,
    pub bad: Vec<String>,
    pub last_event: String,
    pub error: bool,
}

pub struct SharedUi {
    pub snap: Mutex<UiSnapshot>,
    pub pause_toggle: AtomicBool,
    pub paused_flag: AtomicBool,
    pub disconnect_requested: AtomicBool,
    /// Set when the user explicitly asked to disconnect the VPN, so the
    /// engine does not auto-reconnect until automation is toggled or the app
    /// reconnects for a limit switch.
    pub vpn_manual_disconnect: AtomicBool,
    pub exit_requested: AtomicBool,
    pub engine_done: AtomicBool,
    pub update_check_requested: AtomicBool,
    pub update_status: Mutex<String>,
    /// An update installer is running (skip our own VPN/process cleanup so
    /// the installer can do its job).
    pub updating: AtomicBool,
}

impl SharedUi {
    pub fn new() -> Arc<Self> {
        Arc::new(SharedUi {
            snap: Mutex::new(UiSnapshot {
                last_event: "Başladılır…".into(),
                ..Default::default()
            }),
            pause_toggle: AtomicBool::new(false),
            paused_flag: AtomicBool::new(false),
            disconnect_requested: AtomicBool::new(false),
            vpn_manual_disconnect: AtomicBool::new(false),
            exit_requested: AtomicBool::new(false),
            engine_done: AtomicBool::new(false),
            update_check_requested: AtomicBool::new(false),
            update_status: Mutex::new(String::new()),
            updating: AtomicBool::new(false),
        })
    }

    pub fn set_update_status(&self, text: impl Into<String>) {
        let mut s = self.update_status.lock().unwrap_or_else(|e| e.into_inner());
        *s = text.into();
    }

    pub fn update_status(&self) -> String {
        self.update_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn snapshot(&self) -> UiSnapshot {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_busy(&self, busy: Option<&str>) {
        let mut s = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        s.busy = busy.map(|b| b.to_string());
    }

    pub fn set_event(&self, text: impl Into<String>, error: bool) {
        let mut s = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        s.last_event = text.into();
        s.error = error;
    }

    pub fn clear_error(&self) {
        let mut s = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        s.error = false;
    }
}

pub fn popup(text: &str) {
    let text = text.to_string();
    thread::spawn(move || {
        let wtext = util::wide(&text);
        let wtitle = util::wide("OpenCode — SparkProxy");
        unsafe {
            let _ = MessageBoxW(
                None,
                PCWSTR(wtext.as_ptr()),
                PCWSTR(wtitle.as_ptr()),
                MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
            );
        }
    });
}

fn all_used_text(used: usize) -> String {
    ALL_USED_TEXT
        .replace("{used}", &used.to_string())
        .replace("{total}", &COUNTRIES.len().to_string())
}

fn connect_fail_text(used: usize) -> String {
    CONNECT_FAIL_TEXT
        .replace("{used}", &used.to_string())
        .replace("{total}", &COUNTRIES.len().to_string())
}

// ------------------------------------------------------------------ limit handler
#[derive(Clone, Debug)]
struct Injected {
    sid: String,
    when: i64,
    source: String,
}

#[derive(Default)]
struct HandlerInner {
    pending: HashMap<String, i64>,
    floor: HashMap<String, i64>,
    floor_all: i64,
}

pub struct LimitHandler {
    port: u16,
    base: String,
    password: String,
    stop: Arc<AtomicBool>,
    shared: Arc<SharedUi>,
    restarting: Arc<AtomicBool>,
    queue: Mutex<VecDeque<Injected>>,
    q_cv: Condvar,
    inner: Mutex<HandlerInner>,
    done: Mutex<bool>,
    done_cv: Condvar,
}

struct RestartGuard {
    flag: Arc<AtomicBool>,
    shared: Arc<SharedUi>,
}

impl Drop for RestartGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
        self.shared.set_busy(None);
    }
}

impl LimitHandler {
    fn new(
        svc: &Service,
        stop: Arc<AtomicBool>,
        shared: Arc<SharedUi>,
        restarting: Arc<AtomicBool>,
    ) -> Self {
        LimitHandler {
            port: svc.port,
            base: svc.base.clone(),
            password: svc.password.clone(),
            stop,
            shared,
            restarting,
            queue: Mutex::new(VecDeque::new()),
            q_cv: Condvar::new(),
            inner: Mutex::new(HandlerInner::default()),
            done: Mutex::new(false),
            done_cv: Condvar::new(),
        }
    }

    pub fn inject(&self, sid: &str, when: i64, source: &str) {
        {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.push_back(Injected {
                sid: sid.to_string(),
                when,
                source: source.to_string(),
            });
        }
        self.q_cv.notify_all();
    }

    fn absorb(&self) {
        let items: Vec<Injected> = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.drain(..).collect()
        };
        if items.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for it in items {
            if it.sid.is_empty() {
                continue;
            }
            let floor = inner
                .floor
                .get(&it.sid)
                .copied()
                .unwrap_or(0)
                .max(inner.floor_all);
            if it.when <= floor {
                continue;
            }
            let entry = inner.pending.entry(it.sid.clone()).or_insert(0);
            if it.when > *entry {
                *entry = it.when;
            }
            log::info!("limit siqnalı: session={} mənbə={}", it.sid, it.source);
        }
    }

    fn session_active(&self, sid: &str) -> bool {
        let svc = Service {
            pid: 0,
            port: self.port,
            base: self.base.clone(),
            password: self.password.clone(),
        };
        opencode::session_active(&svc, sid)
    }

    fn bump_floor(&self, sid: &str, when: i64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let e = inner.floor.entry(sid.to_string()).or_insert(0);
        if when > *e {
            *e = when;
        }
        if when > inner.floor_all {
            inner.floor_all = when;
        }
        inner.pending.remove(sid);
    }

    fn mark_now(&self, sid: &str) -> i64 {
        let now = util::now_ms();
        self.bump_floor(sid, now);
        now
    }

    pub fn wait_done(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut d = self.done.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if *d {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, _) = self
                .done_cv
                .wait_timeout(d, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            d = guard;
        }
    }

    fn run_loop(&self) {
        while !self.stop.load(Ordering::SeqCst) && !self.shared.exit_requested.load(Ordering::SeqCst) {
            self.absorb();
            let now = util::now_ms();
            let candidate: Option<(String, i64)> = {
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let mut best: Option<(String, i64)> = None;
                for (sid, when) in inner.pending.iter() {
                    if now - *when < QUIET_MS {
                        continue;
                    }
                    match &best {
                        Some((_, bw)) if *bw <= *when => {}
                        _ => best = Some((sid.clone(), *when)),
                    }
                }
                best
            };
            let mut due: Option<(String, i64)> = None;
            if let Some((sid, when)) = candidate {
                let active = self.session_active(&sid);
                if active && now - when < MAX_PENDING_MS {
                    // still running, wait a bit more
                } else {
                    if active {
                        log::info!(
                            "session {} hələ aktivdir, maksimum gözləmə bitdi — davam edilir",
                            sid
                        );
                    }
                    due = Some((sid, when));
                }
            }
            if let Some((sid, when)) = due {
                let real_when = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.pending.remove(&sid).unwrap_or(when)
                };
                self.handle(sid.clone(), real_when);
                {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.pending.remove(&sid);
                }
                {
                    let mut d = self.done.lock().unwrap_or_else(|e| e.into_inner());
                    *d = true;
                }
                self.done_cv.notify_all();
            } else {
                let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                let _ = self
                    .q_cv
                    .wait_timeout(q, Duration::from_millis(250))
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    }

    fn handle(&self, sid: String, when: i64) {
        log::info!("=== FREE LİMİT AŞKARLANDI: session={} ===", sid);
        self.mark_now(&sid);
        self.restarting.store(true, Ordering::SeqCst);
        let _guard = RestartGuard {
            flag: self.restarting.clone(),
            shared: self.shared.clone(),
        };
        self.shared.clear_error();
        let cancel = || {
            self.stop.load(Ordering::SeqCst) || self.shared.exit_requested.load(Ordering::SeqCst)
        };

        // 0) Did the country we switched to for the previous limit actually
        //    bypass it? If the limit came right back after `continue`, that
        //    country does not work: remember it and try it last next time.
        let mut st = spark::spark_status();
        if let Some(ls) = state::take_last_switch() {
            if st.connected && st.conn_key.eq_ignore_ascii_case(&ls.code) {
                let elapsed_ms = when.saturating_sub(ls.at).max(0);
                if elapsed_ms <= QUICK_FAIL_MS {
                    log::warning!(
                        "{} [{}] limiti keçə bilmədi: 'continue'dan {} san sonra yenidən limit — işləməyən kimi yadda saxlanıldı",
                        crate::countries::name_of(&ls.code),
                        ls.code,
                        elapsed_ms / 1000
                    );
                    state::mark_bad(&ls.code);
                    self.shared.set_event(
                        format!("{} [{}] işləmədi — sıranın sonuna qoyuldu", ls.code, ls.code),
                        false,
                    );
                } else {
                    state::unmark_bad(&ls.code);
                }
            }
        }
        st = spark::spark_status();

        // 1) The currently connected country is considered spent.
        if st.connected && !st.conn_key.is_empty() {
            log::info!(
                "hazırkı qoşulma: {} (bu ölkə istifadə olunmuş sayılır)",
                st.conn_key
            );
            state::mark_used(&st.conn_key);
        }

        // 2) End ALL OpenCode sessions/windows (remember the exe path first).
        self.shared
            .set_busy(Some("Limit aşkarlandı — OpenCode sessiyaları bağlanır…"));
        let exe = opencode::find_opencode_exe();
        let killed = opencode::terminate_all_opencode();
        log::info!("bütün OpenCode sessiyaları bağlandı ({} proses)", killed);
        if !opencode::wait_all_opencode_gone(Duration::from_secs(8), &cancel) {
            log::warning!("bəzi OpenCode prosesləri hələ də işləyir");
        }

        // 3) Switch/connect SparkProxy VPN to the next unused country.
        let mut connected = false;
        let mut target: Option<Country> = None;
        let mut fails = 0u32;
        while !cancel() {
            let used = state::used_list();
            // Not-working countries (remembered from earlier failures) are
            // placed at the end of the sequence.
            let remaining = state::sequence(&used, &state::bad_list());
            if remaining.is_empty() || fails >= 3 {
                let text = if remaining.is_empty() {
                    all_used_text(used.len())
                } else {
                    connect_fail_text(used.len())
                };
                log::info!("POPUP: {}", text.replace('\n', " | "));
                popup(&text);
                self.mark_now(&sid);
                self.shared.set_event("Limit: uyğun ölkə tapılmadı", true);
                break;
            }
            let cand = remaining[0];
            state::mark_used(cand.code);
            log::info!(
                "növbəti ölkə: {} [{}] (bu gün istifadə olunub: {}/{}, qalan {})",
                cand.name,
                cand.code,
                used.len() + 1,
                COUNTRIES.len(),
                remaining.len().saturating_sub(1)
            );
            self.shared.set_busy(Some(&format!(
                "VPN dəyişdirilir: {} [{}]…",
                cand.name, cand.code
            )));
            let (ok, _switched) = spark::connect_or_switch(&cand, &cancel);
            if ok {
                connected = true;
                target = Some(cand);
                // A successful switch overrides an earlier manual disconnect.
                self.shared
                    .vpn_manual_disconnect
                    .store(false, Ordering::SeqCst);
                break;
            }
            if cancel() {
                break;
            }
            fails += 1;
            state::mark_bad(cand.code);
            log::warning!(
                "qoşulma alınmadı ({}/3): {} [{}] — növbəti ölkə sınanacaq",
                fails,
                cand.name,
                cand.code
            );
        }

        // 4) Relaunch OpenCode (we killed it, so always try to bring it back).
        let mut spawned = false;
        match &exe {
            Some(path) => {
                self.shared.set_busy(Some("OpenCode başladılır…"));
                spawned = opencode::spawn_opencode(path);
                if !spawned {
                    log::error!("OpenCode başladılmadı: {}", path);
                }
            }
            None => log::error!("OpenCode.exe yolu tapılmadı — yenidən başlatmaq mümkün deyil"),
        }

        if connected && target.is_some() {
            if spawned && !cancel() {
                self.shared
                    .set_busy(Some("OpenCode açılır — cari söhbət gözlənilir…"));
                let new_svc = opencode::wait_service_and_session(
                    &sid,
                    Duration::from_secs(90),
                    &cancel,
                );
                match new_svc {
                    Some(svc) => {
                        self.shared.set_busy(Some("'continue' göndərilir…"));
                        opencode::wait_idle(&svc, &sid, Duration::from_secs(15), &cancel);
                        self.mark_now(&sid);
                        if cancel() {
                            log::warning!("continue göndərilmədi (dayandırıldı)");
                            self.shared.set_event("Dayandırıldı", false);
                        } else {
                            let ok = opencode::send_prompt(&svc, &sid, CONTINUE_TEXT, &cancel);
                            if ok {
                                let code = target.unwrap().code;
                                // Remember which country was switched to and when its
                                // `continue` was sent; the next limit will tell whether
                                // this country actually bypassed the limit.
                                state::set_last_switch(code, util::now_ms());
                                log::info!(
                                    "=== 'continue' göndərildi: session={} (ölkə {}) ===",
                                    sid,
                                    code
                                );
                                self.shared.set_event(
                                    format!("'continue' göndərildi — {}", code),
                                    false,
                                );
                            } else {
                                log::error!("=== 'continue' GÖNDƏRİLMƏDİ: session={} ===", sid);
                                self.shared.set_event("'continue' göndərilmədi", true);
                            }
                        }
                    }
                    None => {
                        if !cancel() {
                            log::error!(
                                "yeni OpenCode servisi/sessiyası tapılmadı (session={})",
                                sid
                            );
                            // OpenCode could not come up behind this country's
                            // VPN: remember it as not working (tried last).
                            if let Some(t) = target {
                                state::mark_bad(t.code);
                            }
                            popup("OpenCode yenidən başladıldı, amma cari söhbət/servis tapılmadı.\n\n«continue» göndərilmədi.");
                            self.mark_now(&sid);
                            self.shared
                                .set_event("Cari söhbət tapılmadı — continue göndərilmədi", true);
                        }
                    }
                }
            } else if !spawned {
                self.shared
                    .set_event("OpenCode yenidən başladılmadı", true);
            }
        }
        self.mark_now(&sid);
        log::info!("=== limit emalı bitdi: session={} ===", sid);
    }
}

// ------------------------------------------------------------------ watcher
pub struct WatcherHandle {
    stop: Arc<AtomicBool>,
    handler: Arc<LimitHandler>,
    threads: Vec<JoinHandle<()>>,
}

impl WatcherHandle {
    pub fn start(svc: Service, shared: Arc<SharedUi>, restarting: Arc<AtomicBool>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(LimitHandler::new(&svc, stop.clone(), shared, restarting));
        let mut threads = Vec::new();

        // SSE thread
        {
            let svc = svc.clone();
            let stop = stop.clone();
            let handler = handler.clone();
            threads.push(thread::spawn(move || sse_loop(svc, stop, handler)));
        }
        // log tail thread
        {
            let svc = svc.clone();
            let stop = stop.clone();
            let handler = handler.clone();
            threads.push(thread::spawn(move || logtail_loop(svc, stop, handler)));
        }
        // handler thread
        {
            let handler = handler.clone();
            threads.push(thread::spawn(move || handler.run_loop()));
        }
        WatcherHandle {
            stop,
            handler,
            threads,
        }
    }

    pub fn inject(&self, sid: &str, when: i64, source: &str) {
        self.handler.inject(sid, when, source);
    }

    pub fn wait_done(&self, timeout: Duration) -> bool {
        self.handler.wait_done(timeout)
    }

    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the handler condition variable so it exits promptly.
        self.handler.q_cv.notify_all();
        for t in self.threads {
            let _ = t.join();
        }
    }
}

fn on_event(ev: &Value, handler: &LimitHandler) {
    match opencode::is_limit_event(ev) {
        Some((sid, blob)) => {
            if sid.is_empty() {
                log::warning!(
                    "limit hadisəsi var, amma sessionID yoxdur: {}",
                    blob.chars().take(200).collect::<String>()
                );
                return;
            }
            let etype = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let when = ev
                .get("created")
                .and_then(|v| v.as_i64())
                .filter(|ms| *ms > 1_000_000_000_000)
                .unwrap_or_else(util::now_ms);
            log::info!(
                "SSE limit hadisəsi: {} session={}: {}",
                etype,
                sid,
                blob.chars().take(160).collect::<String>()
            );
            handler.inject(&sid, when, &format!("sse:{}", etype));
        }
        None => {
            if let Some(etype) = ev.get("type").and_then(|v| v.as_str()) {
                if opencode::LIMIT_EVENT_TYPES.contains(&etype) {
                    if let Some(err) = ev.pointer("/data/error").and_then(|v| v.as_object()) {
                        log::info!(
                            "error hadisəsi: {} type={} msg={}",
                            etype,
                            err.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                            err.get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .chars()
                                .take(120)
                                .collect::<String>()
                        );
                    }
                }
            }
        }
    }
}

fn sse_loop(svc: Service, stop: Arc<AtomicBool>, handler: Arc<LimitHandler>) {
    let auth = opencode::auth_header(&svc);
    let mut backoff = 0.5f64;
    let mut last_err_log = Instant::now() - Duration::from_secs(30);
    while !stop.load(Ordering::SeqCst) {
        match SseConn::connect(
            "127.0.0.1",
            svc.port,
            "/api/event",
            &auth,
            Duration::from_secs(2),
        ) {
            Ok(mut conn) => {
                backoff = 0.5;
                log::info!("SSE qoşuldu: {}", svc.base);
                loop {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    match conn.read_line() {
                        Ok(Some(line)) => {
                            if let Some(payload) = line.strip_prefix("data:") {
                                let payload = payload.trim();
                                if !payload.is_empty() {
                                    if let Ok(ev) = serde_json::from_str::<Value>(payload) {
                                        on_event(&ev, &handler);
                                    }
                                }
                            }
                        }
                        Ok(None) => {
                            if !stop.load(Ordering::SeqCst) {
                                log::warning!("SSE axını bitdi; yenidən qoşulur");
                            }
                            break;
                        }
                        Err(e) if e == "TIMEOUT" => continue,
                        Err(e) => {
                            if !stop.load(Ordering::SeqCst) {
                                if last_err_log.elapsed() > Duration::from_secs(20) {
                                    last_err_log = Instant::now();
                                    log::warning!(
                                        "SSE xətası: {}",
                                        e.chars().take(160).collect::<String>()
                                    );
                                }
                            }
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                if !stop.load(Ordering::SeqCst) && last_err_log.elapsed() > Duration::from_secs(20) {
                    last_err_log = Instant::now();
                    log::warning!("SSE xətası: {}", e.chars().take(160).collect::<String>());
                }
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let until = Instant::now() + Duration::from_millis((backoff * 1000.0) as u64);
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(80));
        }
        backoff = (backoff * 1.5).min(3.0);
    }
}

fn on_log_line(line: &str, svc: &Service, handler: &LimitHandler) {
    let Some((sid_opt, when)) = opencode::parse_limit_log_line(line) else {
        return;
    };
    let sid = match sid_opt.or_else(|| opencode::recent_session(svc)) {
        Some(s) => s,
        None => {
            log::warning!("log-da limit xətası, amma sessionID tapılmadı");
            return;
        }
    };
    log::info!("LOG limit xətası: session={} ts={}", sid, when);
    handler.inject(&sid, when, "log");
}

fn logtail_loop(svc: Service, stop: Arc<AtomicBool>, handler: Arc<LimitHandler>) {
    let path = util::opencode_log();
    let mut f: Option<File> = None;
    let mut pos: u64 = 0;
    let mut buf: Vec<u8> = Vec::new();
    let mut last_err_log = Instant::now() - Duration::from_secs(30);
    while !stop.load(Ordering::SeqCst) {
        let res: Result<(), String> = (|| {
            if !path.exists() {
                thread::sleep(Duration::from_millis(500));
                return Ok(());
            }
            if f.is_none() {
                let mut file = File::open(&path).map_err(|e| e.to_string())?;
                let end = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
                pos = end;
                f = Some(file);
                log::info!("log tail başladı (mövqe {})", pos);
                return Ok(());
            }
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size < pos {
                log::info!("log faylı dəyişdi/truncate olundu; yenidən oxunur");
                let mut file = File::open(&path).map_err(|e| e.to_string())?;
                file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                pos = 0;
                buf.clear();
                f = Some(file);
                return Ok(());
            }
            let file = f.as_mut().unwrap();
            let mut chunk = [0u8; 8192];
            let n = file.read(&mut chunk).map_err(|e| e.to_string())?;
            if n > 0 {
                pos = file.stream_position().map_err(|e| e.to_string())?;
                buf.extend_from_slice(&chunk[..n]);
                while let Some(idx) = buf.iter().position(|&b| b == b'\n') {
                    let line_bytes: Vec<u8> = buf.drain(..=idx).collect();
                    let line = String::from_utf8_lossy(&line_bytes);
                    let line = line.trim_end_matches(['\r', '\n']);
                    on_log_line(line, &svc, &handler);
                }
                if buf.len() > 4 * 1024 * 1024 {
                    buf.clear();
                }
            } else {
                thread::sleep(Duration::from_millis(350));
            }
            Ok(())
        })();
        if let Err(e) = res {
            if !stop.load(Ordering::SeqCst) && last_err_log.elapsed() > Duration::from_secs(20) {
                last_err_log = Instant::now();
                log::warning!("log tail xətası: {}", e.chars().take(160).collect::<String>());
            }
            thread::sleep(Duration::from_millis(800));
        }
    }
}

// ------------------------------------------------------------------ engine loop
pub struct EngineOptions {
    pub test_limit: Option<String>,
    pub exit_after_test: bool,
    pub disconnect_on_exit: bool,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            test_limit: None,
            exit_after_test: false,
            disconnect_on_exit: true,
        }
    }
}

fn refresh_snapshot(shared: &SharedUi, paused: bool, oc_running: bool, service_found: bool) {
    let st = spark::spark_status();
    let used = state::used_list();
    let bad = state::bad_list();
    let mut s = shared.snap.lock().unwrap_or_else(|e| e.into_inner());
    s.paused = paused;
    s.oc_running = oc_running;
    s.service_found = service_found;
    s.spark_connected = st.connected;
    s.spark_country = if st.connected {
        st.conn_key.clone()
    } else {
        String::new()
    };
    s.spark_selected = st.selected.clone();
    s.used = used;
    s.bad = bad;
}

fn sleep_interruptible(shared: &SharedUi, ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        if shared.exit_requested.load(Ordering::SeqCst)
            || shared.pause_toggle.load(Ordering::SeqCst)
            || shared.disconnect_requested.load(Ordering::SeqCst)
        {
            break;
        }
        thread::sleep(Duration::from_millis(80));
    }
}

/// OpenCode ended: stop watching, disconnect the VPN, terminate all SparkProxy
/// VPN tasks and get ready to exit — this also ends the OpenCode-SparkProxy
/// tray app itself.
fn shutdown_all_on_opencode_end(
    shared: &SharedUi,
    worker: &mut Option<WatcherHandle>,
    worker_key: &mut Option<(u32, u16, String)>,
    test_injected: &mut bool,
    test_started: &mut Option<Instant>,
    paused: bool,
) {
    if let Some(w) = worker.take() {
        *worker_key = None;
        w.stop();
    }
    log::info!("OpenCode bağlandı → SparkProxy VPN və OpenCode-SparkProxy sonlandırılır");
    let _ = spark::disconnect(&|| false);
    let killed = spark::terminate_all();
    *test_injected = false;
    *test_started = None;
    refresh_snapshot(shared, paused, false, false);
    shared.set_event(
        format!(
            "OpenCode bağlandı — SparkProxy VPN sonlandırıldı ({} proses)",
            killed
        ),
        false,
    );
}

pub fn run_engine(shared: Arc<SharedUi>, opts: EngineOptions) -> i32 {
    log::info!(
        "watcher başladı (pid={}, test_limit={})",
        std::process::id(),
        opts.test_limit.as_deref().unwrap_or("-")
    );
    let restarting = Arc::new(AtomicBool::new(false));
    let mut worker: Option<WatcherHandle> = None;
    let mut worker_key: Option<(u32, u16, String)> = None;
    let mut cached_svc: Option<Service> = None;
    let mut was_oc_running = false;
    let mut paused = false;
    let mut test_injected = false;
    let mut test_started: Option<Instant> = None;
    let mut exit_code = 0;
    let mut cleanup_done = false;
    let mut auto_connect_at: Option<Instant> = None;
    let mut auto_connect_bad: Vec<String> = Vec::new();

    if opts.test_limit.is_none() {
        // Startup update check (delayed so the VPN/OpenCode watcher settles).
        let sh = shared.clone();
        thread::spawn(move || {
            for _ in 0..12 {
                if sh.exit_requested.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(500));
            }
            if !sh.exit_requested.load(Ordering::SeqCst) {
                crate::updater::check_now(&sh, true);
            }
        });
    }

    loop {
        if shared.exit_requested.load(Ordering::SeqCst) {
            break;
        }

        if shared.update_check_requested.swap(false, Ordering::SeqCst) {
            let sh = shared.clone();
            thread::spawn(move || crate::updater::check_now(&sh, false));
        }

        // Tray actions: pause toggle / disconnect.
        if shared.pause_toggle.swap(false, Ordering::SeqCst) {
            paused = !paused;
            shared.paused_flag.store(paused, Ordering::SeqCst);
            if paused {
                log::info!("AVTOMATİKA DAYANDIRILDI (tray)");
                if let Some(w) = worker.take() {
                    worker_key = None;
                    w.stop();
                }
                restarting.store(false, Ordering::SeqCst);
                shared.set_busy(None);
                shared.set_event("Avtomatika dayandırıldı", false);
                // The VPN stays connected: the user may still be working.
                cached_svc = None;
            } else {
                log::info!("AVTOMATİKA BAŞLADILDI (tray)");
                shared.set_event("İzlənilir", false);
                shared.clear_error();
                shared.vpn_manual_disconnect.store(false, Ordering::SeqCst);
                auto_connect_at = None;
                auto_connect_bad.clear();
                was_oc_running = false;
            }
            refresh_snapshot(&shared, paused, was_oc_running, false);
        }
        if shared.disconnect_requested.swap(false, Ordering::SeqCst) {
            if !restarting.load(Ordering::SeqCst) {
                log::info!("VPN ayrılması istənildi (tray/GUI)");
                shared.vpn_manual_disconnect.store(true, Ordering::SeqCst);
                shared.set_busy(Some("VPN ayrılır…"));
                let ok = spark::disconnect(&|| shared.exit_requested.load(Ordering::SeqCst));
                shared.set_busy(None);
                shared.set_event(
                    if ok { "VPN ayrıldı" } else { "VPN ayrılmadı" },
                    !ok,
                );
            }
        }

        if paused {
            if worker.is_some() {
                if let Some(w) = worker.take() {
                    worker_key = None;
                    w.stop();
                }
            }
            cached_svc = None;
            let oc_now = !opencode::find_desktop_pids().is_empty();
            if was_oc_running && !oc_now {
                // OpenCode ended while automation was paused: still clean up
                // SparkProxy VPN tasks and end the tray app.
                cleanup_done = true;
                shutdown_all_on_opencode_end(
                    &shared,
                    &mut worker,
                    &mut worker_key,
                    &mut test_injected,
                    &mut test_started,
                    paused,
                );
                exit_code = 0;
                shared.exit_requested.store(true, Ordering::SeqCst);
                break;
            }
            was_oc_running = oc_now;
            refresh_snapshot(&shared, paused, oc_now, false);
            sleep_interruptible(&shared, 400);
            continue;
        }

        // While the limit flow owns the lifecycle (kills & relaunches
        // OpenCode), the engine only keeps the tray snapshot fresh.
        if restarting.load(Ordering::SeqCst) {
            let desks = opencode::find_desktop_pids();
            was_oc_running = !desks.is_empty();
            cached_svc = None;
            refresh_snapshot(&shared, paused, was_oc_running, worker.is_some());
            sleep_interruptible(&shared, 350);
            continue;
        }

        let desks = opencode::find_desktop_pids();
        let oc_running = !desks.is_empty();
        let svc = if desks.is_empty() {
            cached_svc = None;
            None
        } else {
            match cached_svc.clone() {
                Some(c) if opencode::service_alive(&c) => Some(c),
                _ => {
                    let d = opencode::discover_service(&desks);
                    cached_svc = d.clone();
                    d
                }
            }
        };

        if oc_running && !was_oc_running {
            log::info!("OpenCode işləyir (desktop pid={:?})", desks);
        }
        if !oc_running && was_oc_running {
            // OpenCode closed manually (or crashed): stop watching, end all
            // SparkProxy VPN tasks and exit the tray app.
            let was_test = opts.exit_after_test && test_injected;
            cleanup_done = true;
            shutdown_all_on_opencode_end(
                &shared,
                &mut worker,
                &mut worker_key,
                &mut test_injected,
                &mut test_started,
                paused,
            );
            if was_test {
                exit_code = 2;
            } else {
                exit_code = 0;
                shared.exit_requested.store(true, Ordering::SeqCst);
            }
            break;
        }
        was_oc_running = oc_running;

        // Keep the VPN connected while OpenCode is running (unless the user
        // explicitly disconnected it from the tray/GUI). The limit flow
        // (`restarting`) does its own switching and skips this block.
        if oc_running && !shared.vpn_manual_disconnect.load(Ordering::SeqCst) {
            let st = spark::spark_status();
            if st.connected {
                auto_connect_bad.clear();
                auto_connect_at = None;
            } else {
                let due = auto_connect_at
                    .map(|t| t.elapsed() >= Duration::from_secs(8))
                    .unwrap_or(true);
                if due {
                    auto_connect_at = Some(Instant::now());
                    let used = state::used_list();
                    let bad = state::bad_list();
                    let seq = state::sequence(&used, &bad);
                    let cand = seq
                        .into_iter()
                        .find(|c| !auto_connect_bad.iter().any(|b| b.eq_ignore_ascii_case(c.code)));
                    match cand {
                        Some(c) => {
                            log::info!(
                                "VPN qoşulu deyil, OpenCode işləyir — avtomatik qoşulur: {} [{}]",
                                c.name,
                                c.code
                            );
                            shared.set_busy(Some(&format!("VPN qoşulur: {} [{}]…", c.name, c.code)));
                            let cancel = || {
                                shared.exit_requested.load(Ordering::SeqCst)
                                    || shared.paused_flag.load(Ordering::SeqCst)
                                    || shared.pause_toggle.load(Ordering::SeqCst)
                            };
                            let (ok, _) = spark::connect_or_switch(&c, &cancel);
                            shared.set_busy(None);
                            if ok {
                                auto_connect_bad.clear();
                                log::info!("VPN avtomatik qoşuldu: {} [{}]", c.name, c.code);
                                shared.set_event(format!("VPN qoşuldu: {}", c.code), false);
                            } else if !cancel() {
                                log::warning!(
                                    "VPN avtomatik qoşulmadı: {} [{}] — növbəti ölkə sınanacaq",
                                    c.name,
                                    c.code
                                );
                                auto_connect_bad.push(c.code.to_string());
                            }
                        }
                        None => {
                            if auto_connect_bad.len() >= COUNTRIES.len() {
                                auto_connect_bad.clear();
                            }
                        }
                    }
                }
            }
        }

        if let Some(s) = svc.clone() {
            let key = (s.pid, s.port, s.password.clone());
            if worker.is_none() || worker_key.as_ref() != Some(&key) {
                if let Some(w) = worker.take() {
                    log::info!("OpenCode servisi dəyişdi; köhnə monitorinq dayandırılır");
                    w.stop();
                }
                log::info!(
                    "OpenCode aşkarlandı: desktop pid={:?}, servis pid={} port={}",
                    desks,
                    s.pid,
                    s.port
                );
                worker = Some(WatcherHandle::start(
                    s.clone(),
                    shared.clone(),
                    restarting.clone(),
                ));
                worker_key = Some(key);
                test_injected = false;
                test_started = None;
                shared.clear_error();
                shared.set_event("İzlənilir", false);
            }
            if let Some(ref sid) = opts.test_limit {
                if !test_injected {
                    let st = *test_started.get_or_insert_with(Instant::now);
                    if st.elapsed() > Duration::from_secs(3) {
                        log::info!("TEST: süni limit hadisəsi göndərilir: session={}", sid);
                        if let Some(w) = worker.as_ref() {
                            w.inject(sid, util::now_ms(), "test");
                        }
                        test_injected = true;
                    }
                }
                if opts.exit_after_test && test_injected {
                    if let Some(w) = worker.as_ref() {
                        if w.wait_done(Duration::from_millis(1000)) {
                            log::info!("TEST: emal bitdi, çıxılır");
                            if let Some(w) = worker.take() {
                                w.stop();
                            }
                            exit_code = 0;
                            break;
                        }
                    }
                }
            }
        } else if oc_running {
            // Desktop is up but service not discovered yet (starting up).
            if worker.is_some() {
                if let Some(w) = worker.take() {
                    worker_key = None;
                    w.stop();
                }
            }
        } else if worker.is_some() {
            if let Some(w) = worker.take() {
                worker_key = None;
                w.stop();
            }
        }

        if opts.exit_after_test && test_injected && svc.is_none() && !oc_running {
            exit_code = 2;
            break;
        }

        refresh_snapshot(&shared, paused, oc_running, worker.is_some());
        sleep_interruptible(&shared, 450);
    }

    if let Some(w) = worker.take() {
        w.stop();
    }
    if opts.exit_after_test && exit_code == 2 && !shared.exit_requested.load(Ordering::SeqCst) {
        log::info!("TEST: OpenCode/servis tapılmadı, çıxılır");
    }
    log::info!("watcher dayandı");
    if opts.disconnect_on_exit && !cleanup_done {
        if shared.updating.load(Ordering::SeqCst) {
            log::info!("yeniləmə quraşdırılır — VPN prosess təmizliyi quraşdırıcıya buraxılır");
        } else {
            if !paused {
                let _ = spark::disconnect(&|| false);
            }
            if !opts.exit_after_test {
                // Tray exit / normal shutdown: end all SparkProxy VPN tasks too.
                spark::terminate_all();
            }
        }
    }
    shared.engine_done.store(true, Ordering::SeqCst);
    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_texts() {
        let t = all_used_text(12);
        assert!(t.contains("12/125"));
        assert!(t.contains("continue"));
        let f = connect_fail_text(3);
        assert!(f.contains("3/125"));
        assert!(f.contains("3 cəhd"));
    }
}
