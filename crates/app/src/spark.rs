//! SparkProxy VPN control.
//!
//! The SparkProxy GUI is a Flutter application without a usable CLI/UIA
//! surface. We drive its window with synthetic *pen* input
//! (`InjectSyntheticPointerInput`), which clicks work even while the window is
//! an almost invisible topmost tool window. To avoid hijacking the user's
//! mouse, every tap immediately "parks" the synthetic pen back at the cursor
//! position and restores the cursor, so the cursor only flickers to the click
//! point for ~100 ms per tap instead of being dragged around.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_INFO, POINTER_PEN_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PT_PEN, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

use crate::countries::{Country, COUNTRIES};
use crate::http;
use crate::log;
use crate::util;
use crate::win;

const WINDOW_CLASS: &str = "FLUTTER_RUNNER_WIN32_WINDOW";
const WIN_X: i32 = 12;
const WIN_Y: i32 = 12;
const WIN_W_BASE: f64 = 525.0;

// Coordinates relative to the window rect at 100% scale (525x875 window).
const FIELD_XY: (f64, f64) = (250.0, 300.0);
const BUTTON_XY: (f64, f64) = (262.0, 477.0);
const THUMB_X: f64 = 452.0;
const ROW_H: f64 = 47.5;
const ROW0_CY: f64 = 373.0;
const VIEW_TOP: f64 = 345.0;
const VIEW_BOTTOM: f64 = 745.0;
const E_MAX: f64 = 5587.5;
const THUMB_TRAVEL: f64 = 337.0;

fn scale_factor() -> f64 {
    E_MAX / THUMB_TRAVEL
}

// ------------------------------------------------------------------ paths/state
pub fn spark_dir() -> PathBuf {
    util::localappdata().join("Programs").join("SparkProxy")
}

pub fn spark_exe() -> PathBuf {
    spark_dir().join("SparkProxy.exe")
}

pub fn settings_path() -> PathBuf {
    util::localappdata().join("SparkProxy").join("settings.json")
}

pub fn read_json(path: &std::path::Path, retries: u32, delay_ms: u64) -> Result<Value, String> {
    let mut last = String::new();
    for _ in 0..retries.max(1) {
        match fs::read(path) {
            Ok(bytes) => {
                let raw = String::from_utf8_lossy(&bytes);
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    match serde_json::from_str::<Value>(trimmed) {
                        Ok(v) => return Ok(v),
                        Err(e) => last = e.to_string(),
                    }
                } else {
                    last = "boş fayl".into();
                }
            }
            Err(e) => last = e.to_string(),
        }
        thread::sleep(Duration::from_millis(delay_ms));
    }
    Err(last)
}

fn clean_key(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str())
        .unwrap_or("")
        .replace('\0', "")
        .trim()
        .to_string()
}

pub fn read_settings() -> Result<Value, String> {
    read_json(&settings_path(), 8, 80)
}

#[derive(Clone, Debug, Default)]
pub struct SparkStatus {
    pub selected: String,
    pub conn_key: String,
    pub conn_session: String,
    pub adapter_up: bool,
    pub connected: bool,
}

pub fn spark_status() -> SparkStatus {
    let adapter_up = win::tunnel_adapter_up();
    match read_settings() {
        Ok(st) => {
            let selected = clean_key(st.get("selected_location_key"));
            let conn_key = clean_key(st.get("connection_location_key"));
            let conn_session = st
                .get("connection_session")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let connected = adapter_up && !conn_key.is_empty() && !conn_session.is_empty();
            SparkStatus {
                selected,
                conn_key,
                conn_session,
                adapter_up,
                connected,
            }
        }
        Err(_) => SparkStatus {
            adapter_up,
            ..Default::default()
        },
    }
}

pub fn egress_info(timeout: Duration) -> Option<Value> {
    let r = http::get(
        "ip-api.com",
        80,
        "/json/?fields=status,message,country,countryCode,city,isp,query",
        None,
        timeout,
    )
    .ok()?;
    let j = r.json()?;
    if j.get("status").and_then(|v| v.as_str()) == Some("success") {
        Some(j)
    } else {
        None
    }
}

// ------------------------------------------------------------------ window discovery
fn find_window() -> Option<HWND> {
    let wins = win::enum_windows_class_title(WINDOW_CLASS, "sparkproxy");
    if wins.is_empty() {
        return None;
    }
    let procs = win::list_processes();
    let is_spark = |pid: u32| -> bool {
        procs
            .iter()
            .any(|p| p.pid == pid && p.name.eq_ignore_ascii_case("SparkProxy.exe"))
    };
    for &h in &wins {
        if is_spark(win::window_pid(h)) {
            return Some(h);
        }
    }
    wins.first().copied()
}

fn ensure_window() -> Result<HWND, String> {
    if let Some(h) = find_window() {
        return Ok(h);
    }
    let exe = spark_exe();
    if !exe.is_file() {
        return Err(format!("SparkProxy.exe tapılmadı: {}", exe.display()));
    }
    log::info!("SparkProxy.exe işləmir; başladılır");
    let mut cmd = Command::new(&exe);
    cmd.current_dir(spark_dir());
    cmd.spawn().map_err(|e| format!("SparkProxy.exe başladılmadı: {}", e))?;
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(500));
        if let Some(h) = find_window() {
            thread::sleep(Duration::from_millis(1500));
            return Ok(h);
        }
    }
    Err("SparkProxy pəncərəsi tapılmadı (başlamadı)".into())
}

// ------------------------------------------------------------------ pen injection
const PF_INRANGE: u32 = 0x0000_0002;
const PF_INCONTACT: u32 = 0x0000_0004;
const PF_PRIMARY: u32 = 0x0000_2000;
const PF_CONFIDENCE: u32 = 0x0000_4000;
const PF_DOWN: u32 = 0x0001_0000;
const PF_UPDATE: u32 = 0x0002_0000;
const PF_UP: u32 = 0x0004_0000;

struct PenInjector {
    dev: HSYNTHETICPOINTERDEVICE,
    frame: u32,
    park: (i32, i32),
}

impl PenInjector {
    fn new() -> Result<Self, String> {
        let dev = unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE) }
            .map_err(|e| format!("CreateSyntheticPointerDevice: {}", e))?;
        Ok(PenInjector {
            dev,
            frame: 0,
            park: win::cursor_pos(),
        })
    }

    fn send(&mut self, x: i32, y: i32, flags: u32, contact: bool) -> bool {
        self.frame = self.frame.wrapping_add(1).max(1);
        let mut pen = POINTER_PEN_INFO::default();
        pen.pointerInfo = POINTER_INFO {
            pointerType: PT_PEN,
            pointerId: 0,
            frameId: self.frame,
            pointerFlags: POINTER_FLAGS(flags),
            ptPixelLocation: POINT { x, y },
            ptHimetricLocation: POINT { x, y },
            ptPixelLocationRaw: POINT { x, y },
            ptHimetricLocationRaw: POINT { x, y },
            ..Default::default()
        };
        pen.penFlags = 0;
        pen.penMask = if contact { 2 } else { 0 };
        pen.pressure = if contact { 200 } else { 0 };
        let ti = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        unsafe { InjectSyntheticPointerInput(self.dev, &[ti]).is_ok() }
    }

    fn park_pen(&mut self) {
        let (px, py) = self.park;
        self.send(px, py, PF_INRANGE | PF_PRIMARY | PF_CONFIDENCE | PF_UPDATE, false);
        thread::sleep(Duration::from_millis(25));
        self.send(px, py, 0, false);
        thread::sleep(Duration::from_millis(25));
        win::set_cursor_pos(px, py);
    }

    /// Taps at screen (x, y), then rests the pen at the cursor position.
    fn tap(&mut self, x: i32, y: i32, wait_ms: u64) {
        self.park = win::cursor_pos();
        self.send(x, y, PF_INRANGE | PF_INCONTACT | PF_PRIMARY | PF_CONFIDENCE | PF_DOWN, true);
        thread::sleep(Duration::from_millis(65));
        self.send(x, y, PF_INRANGE | PF_PRIMARY | PF_CONFIDENCE | PF_UP, false);
        thread::sleep(Duration::from_millis(110));
        self.park_pen();
        thread::sleep(Duration::from_millis(wait_ms));
    }

    /// Presses at (x, y0), drags vertically to (x, y1) and releases.
    fn drag(&mut self, x: i32, y0: i32, y1: i32) {
        self.park = win::cursor_pos();
        self.send(x, y0, PF_INRANGE | PF_INCONTACT | PF_PRIMARY | PF_CONFIDENCE | PF_DOWN, true);
        thread::sleep(Duration::from_millis(110));
        let steps = 14;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let y = (y0 as f64 + (y1 - y0) as f64 * t).round() as i32;
            self.send(x, y, PF_INRANGE | PF_INCONTACT | PF_PRIMARY | PF_CONFIDENCE | PF_UPDATE, true);
            thread::sleep(Duration::from_millis(22));
        }
        thread::sleep(Duration::from_millis(100));
        self.send(x, y1, PF_INRANGE | PF_PRIMARY | PF_CONFIDENCE | PF_UP, false);
        thread::sleep(Duration::from_millis(110));
        self.park_pen();
    }
}

impl Drop for PenInjector {
    fn drop(&mut self) {
        unsafe {
            DestroySyntheticPointerDevice(self.dev);
        }
    }
}

// ------------------------------------------------------------------ UI session
#[derive(Clone, Copy)]
struct Orig {
    visible: bool,
    iconic: bool,
    rect: (i32, i32, i32, i32),
    exstyle: i32,
}

pub struct SparkUi {
    hwnd: HWND,
    orig: Orig,
    pen: Option<PenInjector>,
    saved_cursor: (i32, i32),
}

impl SparkUi {
    pub fn enter() -> Result<SparkUi, String> {
        let hwnd = ensure_window()?;
        let orig = Orig {
            visible: win::window_is_visible(hwnd),
            iconic: win::window_is_iconic(hwnd),
            rect: win::window_rect(hwnd),
            exstyle: win::window_exstyle(hwnd),
        };
        let saved_cursor = win::cursor_pos();
        let user_visible = orig.visible && !orig.iconic;
        let alpha: u8 = if user_visible { 255 } else { 1 };
        if !user_visible {
            let ex = orig.exstyle & !(WS_EX_APPWINDOW.0 as i32) | (WS_EX_LAYERED.0 as i32) | (WS_EX_TOOLWINDOW.0 as i32);
            win::window_set_exstyle(hwnd, ex);
        }
        win::show_normal(hwnd);
        thread::sleep(Duration::from_millis(350));
        let ex = win::window_exstyle(hwnd);
        if ex & (WS_EX_LAYERED.0 as i32) == 0 {
            win::window_set_exstyle(hwnd, ex | WS_EX_LAYERED.0 as i32);
        }
        win::make_topmost(hwnd, WIN_X, WIN_Y);
        win::set_layered_alpha(hwnd, alpha);
        thread::sleep(Duration::from_millis(600));
        let pen = PenInjector::new().map_err(|e| {
            // restore before bailing out
            win::window_set_exstyle(hwnd, orig.exstyle);
            let _ = win::make_notopmost(hwnd, None, true);
            if orig.visible && !orig.iconic {
                win::move_no_zorder(hwnd, orig.rect.0, orig.rect.1);
                win::set_layered_alpha(hwnd, 255);
            } else if orig.iconic {
                win::show_minimized(hwnd);
            } else {
                win::hide_window(hwnd);
            }
            e
        })?;
        Ok(SparkUi {
            hwnd,
            orig,
            pen: Some(pen),
            saved_cursor,
        })
    }

    fn rect(&self) -> (i32, i32, i32, i32) {
        win::window_rect(self.hwnd)
    }

    fn scale(&self) -> f64 {
        let (l, _, r, _) = self.rect();
        let w = (r - l) as f64;
        if w > 100.0 {
            w / WIN_W_BASE
        } else {
            1.0
        }
    }

    fn screen(&self, x: f64, y: f64) -> (i32, i32) {
        let (l, t, _, _) = self.rect();
        let s = self.scale();
        (l + (x * s).round() as i32, t + (y * s).round() as i32)
    }

    fn tap(&mut self, x: i32, y: i32, wait_ms: u64) {
        if let Some(p) = self.pen.as_mut() {
            p.tap(x, y, wait_ms);
        }
    }

    fn drag(&mut self, x: i32, y0: i32, y1: i32) {
        if let Some(p) = self.pen.as_mut() {
            p.drag(x, y0, y1);
        }
    }

    pub fn click_xy(&mut self, x: i32, y: i32, wait_ms: u64) {
        self.tap(x, y, wait_ms);
    }

    pub fn select_country(&mut self, country: &Country, cancel: &dyn Fn() -> bool) -> bool {
        for attempt in 1..=4 {
            if cancel() {
                return false;
            }
            let (l, t, _, _) = self.rect();
            let s = self.scale();
            if attempt > 1 {
                // Close a possibly open dropdown by tapping the title bar.
                let (cx, cy) = (l + (200.0 * s).round() as i32, t + (20.0 * s).round() as i32);
                self.tap(cx, cy, 450);
            }
            let (hx, hy) = self.screen(FIELD_XY.0, FIELD_XY.1);
            self.tap(hx, hy, 1050);
            let offset = (ROW_H * country.index as f64 - 115.0).clamp(0.0, E_MAX);
            let y_row = (ROW0_CY + ROW_H * country.index as f64 - offset).clamp(VIEW_TOP + 22.0, VIEW_BOTTOM - 22.0);
            let tx = l + (THUMB_X * s).round() as i32;
            let y_thumb0 = t + (ROW0_CY * s).round() as i32;
            let y_thumb = t + ((ROW0_CY + offset / scale_factor()) * s).round() as i32;
            self.drag(tx, y_thumb0, y_thumb);
            thread::sleep(Duration::from_millis(900));
            let (rx, ry) = self.screen(FIELD_XY.0, y_row);
            self.tap(rx, ry, 1000);
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut ok = false;
            while Instant::now() < deadline {
                if let Ok(st) = read_settings() {
                    if clean_key(st.get("selected_location_key")) == country.code {
                        ok = true;
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(150));
            }
            if ok {
                log::info!("seçildi: {} [{}] (cəhd {})", country.name, country.code, attempt);
                return true;
            }
            log::warning!(
                "seçim təsdiqlənmədi: {} [{}] (cəhd {})",
                country.name,
                country.code,
                attempt
            );
        }
        false
    }

    pub fn click_connect(&mut self) {
        let (x, y) = self.screen(BUTTON_XY.0, BUTTON_XY.1);
        self.tap(x, y, 500);
    }

    pub fn click_disconnect(&mut self) {
        let (x, y) = self.screen(BUTTON_XY.0, BUTTON_XY.1);
        self.tap(x, y, 500);
    }

    fn restore(&mut self) {
        // Drop the pen first so it leaves hover range.
        self.pen.take();
        let h = self.hwnd;
        let orig = self.orig;
        win::window_set_exstyle(h, orig.exstyle);
        if orig.visible && !orig.iconic {
            win::make_notopmost(h, None, true);
            win::set_layered_alpha(h, 255);
            win::move_no_zorder(h, orig.rect.0, orig.rect.1);
        } else if orig.iconic {
            win::make_notopmost(h, None, true);
            win::show_minimized(h);
        } else {
            win::make_notopmost(h, None, true);
            win::hide_window(h);
        }
        win::set_cursor_pos(self.saved_cursor.0, self.saved_cursor.1);
    }
}

impl Drop for SparkUi {
    fn drop(&mut self) {
        self.restore();
    }
}

// ------------------------------------------------------------------ high level ops
fn wait_state(pred: &dyn Fn() -> bool, timeout: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cancel() {
            return false;
        }
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(500));
    }
    false
}

fn wait_for_connection(
    target: &Country,
    prev_session: &str,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> bool {
    let t0 = Instant::now();
    let deadline = t0 + timeout;
    let mut last_log = Instant::now() - Duration::from_secs(11);
    while Instant::now() < deadline {
        if cancel() {
            return false;
        }
        let done = (|| -> bool {
            let Ok(st) = read_settings() else { return false };
            let ck = clean_key(st.get("connection_location_key"));
            let sess = st.get("connection_session").and_then(|v| v.as_str()).unwrap_or("");
            if ck != target.code || sess.is_empty() || sess == prev_session {
                return false;
            }
            if !win::tunnel_adapter_up() {
                return false;
            }
            egress_info(Duration::from_secs(4)).is_some()
        })();
        if done {
            let st = read_settings().unwrap_or(Value::Null);
            let info = egress_info(Duration::from_secs(4)).unwrap_or(Value::Null);
            log::info!(
                "qoşuldu: {} [{}] sessiya={} egress={} ({}/{}) {:.1}s",
                target.name,
                target.code,
                st.get("connection_session").and_then(|v| v.as_str()).unwrap_or(""),
                info.get("query").and_then(|v| v.as_str()).unwrap_or("?"),
                info.get("countryCode").and_then(|v| v.as_str()).unwrap_or("?"),
                info.get("country").and_then(|v| v.as_str()).unwrap_or("?"),
                t0.elapsed().as_secs_f64()
            );
            return true;
        }
        if last_log.elapsed() > Duration::from_secs(10) {
            last_log = Instant::now();
            if let Ok(st) = read_settings() {
                log::info!(
                    "gözlənilir {}: selected={} conn={} adapter_up={} ({}s)",
                    target.code,
                    clean_key(st.get("selected_location_key")),
                    clean_key(st.get("connection_location_key")),
                    win::tunnel_adapter_up(),
                    t0.elapsed().as_secs()
                );
            }
        }
        thread::sleep(Duration::from_millis(1200));
    }
    log::warning!(
        "vaxt bitdi: {} [{}] {}s ərzində qoşulmadı",
        target.name,
        target.code,
        timeout.as_secs()
    );
    false
}

/// Returns (success, switched_while_connected).
pub fn connect_or_switch(target: &Country, cancel: &dyn Fn() -> bool) -> (bool, bool) {
    let st0 = spark_status();
    let was_connected = st0.connected;
    let prev_session = st0.conn_session.clone();
    log::info!(
        "connect_or_switch: target={} [{}] was_connected={} prev_session={} selected={} conn={} adapter={}",
        target.name,
        target.code,
        was_connected,
        prev_session,
        st0.selected,
        st0.conn_key,
        st0.adapter_up
    );
    if was_connected {
        if st0.conn_key == target.code {
            log::info!("artıq həmin ölkəyə qoşuludur; yenidən qoşulma gözlənilmir");
            return (true, true);
        }
        let mut ui = match SparkUi::enter() {
            Ok(u) => u,
            Err(e) => {
                log::error!("SparkUI açılmadı: {}", e);
                return (false, true);
            }
        };
        if !ui.select_country(target, cancel) {
            return (false, true);
        }
        if wait_for_connection(target, &prev_session, Duration::from_secs(95), cancel) {
            return (true, true);
        }
        if cancel() {
            return (false, true);
        }
        let st = spark_status();
        if st.connected && st.conn_key != target.code {
            log::info!("avtomatik keçid baş vermədi; Disconnect + Connect sınanılır");
            ui.click_disconnect();
            thread::sleep(Duration::from_millis(1200));
        }
        if !win::tunnel_adapter_up() || !spark_status().connected {
            ui.click_connect();
        }
        let ok = wait_for_connection(target, &prev_session, Duration::from_secs(70), cancel);
        (ok, true)
    } else {
        let mut ui = match SparkUi::enter() {
            Ok(u) => u,
            Err(e) => {
                log::error!("SparkUI açılmadı: {}", e);
                return (false, false);
            }
        };
        let st = spark_status();
        if st.selected != target.code {
            if !ui.select_country(target, cancel) {
                return (false, false);
            }
        }
        thread::sleep(Duration::from_millis(400));
        if cancel() {
            return (false, false);
        }
        ui.click_connect();
        thread::sleep(Duration::from_millis(800));
        let ok = wait_for_connection(target, &prev_session, Duration::from_secs(130), cancel);
        (ok, false)
    }
}

pub fn disconnect(cancel: &dyn Fn() -> bool) -> bool {
    let st = spark_status();
    if !st.connected {
        log::info!("disconnect: artıq qoşulu deyil");
        return true;
    }
    let mut ui = match SparkUi::enter() {
        Ok(u) => u,
        Err(e) => {
            log::error!("SparkUI açılmadı: {}", e);
            return false;
        }
    };
    ui.click_disconnect();
    let ok = wait_state(
        &|| !spark_status().connected,
        Duration::from_secs(20),
        cancel,
    );
    log::info!("disconnect: {}", if ok { "ok" } else { "alınmadı" });
    ok
}

/// Stops the SparkProxy tunnel Windows service (best effort; the service runs
/// as LocalSystem, so this usually needs administrator rights).
fn stop_tunnel_service() -> bool {
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, SC_MANAGER_CONNECT,
        SERVICE_CONTROL_STOP, SERVICE_STATUS, SERVICE_STOP,
    };
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
            return false;
        };
        let name = util::wide("SparkProxyTunnel");
        let ok = (|| -> bool {
            let Ok(svc) = OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_STOP) else {
                return false;
            };
            let mut status = SERVICE_STATUS::default();
            let r = ControlService(svc, SERVICE_CONTROL_STOP, &mut status).is_ok();
            let _ = CloseServiceHandle(svc);
            r
        })();
        let _ = CloseServiceHandle(scm);
        ok
    }
}

/// Ends all SparkProxy VPN tasks: disconnects (if still connected), stops the
/// tunnel service when permitted, terminates the GUI/helper/tunnel processes
/// that belong to the current user and waits for the VPN adapter to go down.
/// Returns the number of processes terminated.
pub fn terminate_all() -> usize {
    let _ = disconnect(&|| false);
    let svc_stopped = stop_tunnel_service();
    const NAMES: &[&str] = &[
        "SparkProxy.exe",
        "spark-agent.exe",
        "spark-client.exe",
        "spark-tunnel.exe",
    ];
    let mut killed = 0usize;
    for _ in 0..3 {
        let procs = win::list_processes();
        let mut found = false;
        let mut killed_this_round = false;
        for p in procs {
            if NAMES.iter().any(|n| p.name.eq_ignore_ascii_case(n)) {
                found = true;
                if win::terminate_pid(p.pid) {
                    killed += 1;
                    killed_this_round = true;
                }
            }
        }
        if !found {
            break;
        }
        // Wait for the processes to exit (or for the access-denied ones to
        // prove they cannot be terminated) before re-checking.
        let deadline = Instant::now() + Duration::from_millis(1600);
        while Instant::now() < deadline {
            let still = win::list_processes()
                .iter()
                .any(|p| NAMES.iter().any(|n| p.name.eq_ignore_ascii_case(n)));
            if !still {
                break;
            }
            thread::sleep(Duration::from_millis(120));
        }
        if !killed_this_round {
            break;
        }
    }
    for _ in 0..20 {
        if !win::tunnel_adapter_up() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let left: Vec<String> = win::list_processes()
        .into_iter()
        .filter(|p| NAMES.iter().any(|n| p.name.eq_ignore_ascii_case(n)))
        .map(|p| format!("{}({})", p.name, p.pid))
        .collect();
    log::info!(
        "SparkProxy VPN sonlandırıldı: {} proses, xidmət stop: {}, qalan: {}",
        killed,
        svc_stopped,
        if left.is_empty() {
            "yoxdur".to_string()
        } else {
            left.join(", ")
        }
    );
    killed
}

pub fn find_country(code: &str) -> Option<&'static Country> {
    COUNTRIES
        .iter()
        .find(|c| c.code.eq_ignore_ascii_case(code.trim()))
}
