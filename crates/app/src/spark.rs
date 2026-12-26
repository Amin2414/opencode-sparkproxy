//! SparkProxy VPN control through the local tunnel control port.
//!
//! SparkProxy's desktop app owns its tunnel through a persistent control
//! connection and immediately fights any external `start` (it re-selects its
//! saved country). We therefore take over the tunnel completely:
//!
//!   1. stop `SparkProxy.exe` / `spark-agent.exe` (not the tunnel service),
//!   2. open our own persistent TCP connection to the loopback control port
//!      (`HKLM\Software\SparkProxy Tunnel\ControlPort`, default 49672),
//!   3. send `{"op":"hello"}` then
//!      `{"op":"start","token":<device token>,"country":"XX"}` and wait for
//!      `{"event":"ready"}`,
//!   4. keep that connection open while the VPN is in use (closing it stops
//!      the tunnel), and to switch country open a new connection first, wait
//!      for `ready`, then close the old one (the service only stops the
//!      runner that is still current).
//!
//! The device token is read from SparkProxy's DPAPI-protected
//! `flutter_secure_storage.dat` and is never logged or written anywhere.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL, ERROR_SUCCESS};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_LOCAL_MACHINE, KEY_READ,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, StartServiceW, SC_MANAGER_CONNECT,
    SERVICE_START,
};

use crate::countries::{Country, COUNTRIES};
use crate::http;
use crate::log;
use crate::util;
use crate::win;

const DEFAULT_CONTROL_PORT: u16 = 49672;
/// Desktop / helper processes that own or fight the tunnel. The Windows
/// service (`spark-tunnel.exe`) is intentionally NOT in this list for takeover.
const APP_PROCS: &[&str] = &["SparkProxy.exe", "spark-agent.exe"];
/// User-mode SparkProxy VPN tasks ended when OpenCode ends / the app exits.
/// The `SparkProxyTunnel` Windows service (`spark-tunnel.exe`) is intentionally
/// left running so the next run can take over the tunnel again; only a
/// user-owned `spark-tunnel.exe` (from `%LOCALAPPDATA%\Programs\SparkProxy`)
/// is ended as well.
pub const ALL_PROCS: &[&str] = &["SparkProxy.exe", "spark-agent.exe", "spark-client.exe"];

// ------------------------------------------------------------------ paths/state
pub fn spark_dir() -> PathBuf {
    util::localappdata().join("Programs").join("SparkProxy")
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
    pub adapter_up: bool,
    pub connected: bool,
    /// True when the tunnel was started (and is kept alive) by this process.
    pub managed: bool,
}

pub fn spark_status() -> SparkStatus {
    let adapter_up = win::tunnel_adapter_up();
    let managed_country = {
        let g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref() {
            Some(t) if t.alive.load(Ordering::SeqCst) && adapter_up => Some(t.country.clone()),
            _ => None,
        }
    };
    if let Some(c) = managed_country {
        return SparkStatus {
            selected: c.clone(),
            conn_key: c,
            adapter_up: true,
            connected: true,
            managed: true,
        };
    }
    match read_settings() {
        Ok(st) => {
            let selected = clean_key(st.get("selected_location_key"));
            let raw_conn = clean_key(st.get("connection_location_key"));
            let conn_key = if raw_conn.is_empty() {
                selected.clone()
            } else {
                raw_conn
            };
            SparkStatus {
                selected,
                conn_key,
                adapter_up,
                connected: adapter_up,
                managed: false,
            }
        }
        Err(_) => SparkStatus {
            adapter_up,
            connected: adapter_up,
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

// ------------------------------------------------------------------ control port / token
fn control_port() -> u16 {
    let sub = util::wide("Software\\SparkProxy Tunnel");
    let name = util::wide("ControlPort");
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return DEFAULT_CONTROL_PORT;
        }
        let mut port: u32 = 0;
        let mut size: u32 = 4;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(&mut port as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if rc == ERROR_SUCCESS && port >= 1024 && port <= 65535 {
            port as u16
        } else {
            DEFAULT_CONTROL_PORT
        }
    }
}

fn token_file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("com.sparkproxy")
        .join("SparkProxy")
        .join("flutter_secure_storage.dat")
}

fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.is_empty() {
        return Err("boş məlumat".into());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out)
            .map_err(|e| format!("DPAPI: {}", e))?;
        if out.pbData.is_null() || out.cbData == 0 {
            let _ = LocalFree(HLOCAL(out.pbData as *mut std::ffi::c_void));
            return Err("DPAPI boş nəticə".into());
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out.pbData as *mut std::ffi::c_void));
        Ok(v)
    }
}

/// Reads SparkProxy's consumer device token (never logged).
fn device_token() -> Result<String, String> {
    let path = token_file();
    let enc = fs::read(&path).map_err(|e| {
        format!(
            "SparkProxy token faylı oxunmadı ({}): {}",
            path.display(),
            e
        )
    })?;
    let mut plain = dpapi_unprotect(&enc).map_err(|e| format!("SparkProxy tokeni açılmadı: {}", e))?;
    let res = (|| -> Result<String, String> {
        let v: Value = serde_json::from_slice(&plain)
            .map_err(|e| format!("SparkProxy token faylı JSON deyil: {}", e))?;
        v.get("consumer_device_token")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| "consumer_device_token sahəsi yoxdur".to_string())
    })();
    plain.fill(0);
    res
}

fn start_tunnel_service() -> bool {
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
            return false;
        };
        let name = util::wide("SparkProxyTunnel");
        let ok = (|| -> bool {
            let Ok(svc) = OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_START) else {
                return false;
            };
            let r = StartServiceW(svc, None).is_ok();
            let _ = CloseServiceHandle(svc);
            r
        })();
        let _ = CloseServiceHandle(scm);
        ok
    }
}

fn control_port_reachable(port: u16, timeout: Duration) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout).is_ok()
}

fn ensure_control_port() -> Result<u16, String> {
    let port = control_port();
    if control_port_reachable(port, Duration::from_secs(2)) {
        return Ok(port);
    }
    log::info!(
        "SparkProxy tunnel idarəetmə portu {} cavab vermir; xidmət başladılır",
        port
    );
    let started = start_tunnel_service();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(400));
        if control_port_reachable(port, Duration::from_secs(1)) {
            return Ok(port);
        }
    }
    Err(format!(
        "SparkProxy tunnel xidməti ilə əlaqə yoxdur (port {}, xidmət başlatma: {}). SparkProxy VPN quraşdırılıbmı?",
        port, started
    ))
}

// ------------------------------------------------------------------ tunnel connection
struct Tunnel {
    country: String,
    writer: TcpStream,
    alive: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    expect_replace: Arc<AtomicBool>,
}

static TUNNEL: Mutex<Option<Tunnel>> = Mutex::new(None);

impl Tunnel {
    fn shutdown(&mut self, send_stop: bool) {
        self.stop.store(true, Ordering::SeqCst);
        if send_stop {
            let _ = self.writer.write_all(b"{\"op\":\"stop\"}\n");
            let _ = self.writer.flush();
        }
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

fn spawn_reader(
    mut reader: BufReader<TcpStream>,
    country: String,
    alive: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    expect_replace: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let mut line = String::new();
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let t = line.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(t) else {
                        continue;
                    };
                    let ev = v.get("event").and_then(|x| x.as_str()).unwrap_or("");
                    match ev {
                        "stopped" => {
                            alive.store(false, Ordering::SeqCst);
                            if !expect_replace.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst)
                            {
                                let msg = v
                                    .get("message")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .chars()
                                    .take(160)
                                    .collect::<String>();
                                log::warning!("VPN tunnel dayandı [{}]: {}", country, msg);
                            }
                            break;
                        }
                        "error" => {
                            alive.store(false, Ordering::SeqCst);
                            if !stop.load(Ordering::SeqCst) {
                                let msg = v
                                    .get("message")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .chars()
                                    .take(160)
                                    .collect::<String>();
                                log::warning!("VPN tunnel xətası [{}]: {}", country, msg);
                            }
                        }
                        _ => {
                            if !stop.load(Ordering::SeqCst) {
                                log::info!("VPN tunnel hadisəsi [{}]: {}", country, ev);
                            }
                        }
                    }
                }
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    if e.kind() == std::io::ErrorKind::TimedOut
                        || e.kind() == std::io::ErrorKind::WouldBlock
                    {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
        }
        if !stop.load(Ordering::SeqCst) {
            alive.store(false, Ordering::SeqCst);
            log::info!("VPN idarəetmə bağlantısı bitti [{}]", country);
        }
    });
}

/// Reads one JSON event line before `deadline`. `Ok(None)` = timeout.
fn read_event(
    reader: &mut BufReader<TcpStream>,
    line: &mut String,
    deadline: Instant,
) -> Result<Option<Value>, String> {
    loop {
        if Instant::now() >= deadline {
            return Ok(None);
        }
        line.clear();
        match reader.read_line(line) {
            Ok(0) => return Err("bağlantı bağlandı".into()),
            Ok(_) => {
                let t = line.trim();
                if t.is_empty() {
                    continue;
                }
                return match serde_json::from_str::<Value>(t) {
                    Ok(v) => Ok(Some(v)),
                    Err(_) => Ok(Some(Value::Null)),
                };
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::Interrupted =>
            {
                continue;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn open_tunnel(
    port: u16,
    token: &str,
    code: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<Tunnel, String> {
    let stream = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(3),
    )
    .map_err(|e| format!("idarəetmə portuna qoşulma ({}): {}", port, e))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut writer = stream
        .try_clone()
        .map_err(|e| format!("tunnel socket clone: {}", e))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    writer
        .write_all(b"{\"op\":\"hello\"}\n")
        .and_then(|_| writer.flush())
        .map_err(|e| format!("hello göndərilmədi: {}", e))?;
    let hello_deadline = Instant::now() + Duration::from_secs(4);
    let mut hello_ok = false;
    while Instant::now() < hello_deadline {
        if cancel() {
            return Err("ləğv edildi".into());
        }
        match read_event(&mut reader, &mut line, hello_deadline)? {
            Some(v) => {
                if v.get("event").and_then(|x| x.as_str()) == Some("hello") {
                    hello_ok = true;
                    break;
                }
            }
            None => continue,
        }
    }
    if !hello_ok {
        return Err("tunnel 'hello' cavabı alınmadı".into());
    }

    let req = serde_json::json!({
        "op": "start",
        "token": token,
        "country": code,
    })
    .to_string()
        + "\n";
    writer
        .write_all(req.as_bytes())
        .and_then(|_| writer.flush())
        .map_err(|e| format!("start göndərilmədi: {}", e))?;
    // The request is never logged (it contains the device token).
    log::info!("VPN tunnel başladılır: {} (port {})", code, port);

    let deadline = Instant::now() + Duration::from_secs(35);
    let mut ready = false;
    let mut last_ev = String::new();
    while Instant::now() < deadline {
        if cancel() {
            return Err("ləğv edildi".into());
        }
        match read_event(&mut reader, &mut line, deadline)? {
            Some(v) => {
                if v.is_null() {
                    continue;
                }
                let ev = v.get("event").and_then(|x| x.as_str()).unwrap_or("?").to_string();
                if ev == "ready" {
                    ready = true;
                    break;
                }
                if ev == "stopped" || ev == "error" {
                    let msg = v
                        .get("message")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(160)
                        .collect::<String>();
                    return Err(format!("tunnel '{}': {}", ev, msg));
                }
                if ev != last_ev {
                    log::info!("VPN tunnel hadisəsi [{}]: {}", code, ev);
                    last_ev = ev;
                }
            }
            None => continue,
        }
    }
    if !ready {
        return Err("35 saniyə ərzində tunnel 'ready' olmadı".into());
    }
    let up_deadline = Instant::now() + Duration::from_secs(4);
    while !win::tunnel_adapter_up() && Instant::now() < up_deadline {
        if cancel() {
            return Err("ləğv edildi".into());
        }
        thread::sleep(Duration::from_millis(120));
    }
    if !win::tunnel_adapter_up() {
        return Err("tunnel 'ready' dedi, amma SparkProxy adapteri qalxmadı".into());
    }

    let alive = Arc::new(AtomicBool::new(true));
    let stop = Arc::new(AtomicBool::new(false));
    let expect_replace = Arc::new(AtomicBool::new(false));
    spawn_reader(
        reader,
        code.to_string(),
        alive.clone(),
        stop.clone(),
        expect_replace.clone(),
    );
    Ok(Tunnel {
        country: code.to_string(),
        writer,
        alive,
        stop,
        expect_replace,
    })
}

// ------------------------------------------------------------------ process management
fn kill_procs(names: &[&str]) -> usize {
    let mut killed = 0usize;
    for _ in 0..3 {
        let mut found = false;
        let mut killed_this_round = false;
        for p in win::list_processes() {
            if names.iter().any(|n| p.name.eq_ignore_ascii_case(n)) {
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
        let deadline = Instant::now() + Duration::from_millis(1400);
        while Instant::now() < deadline {
            let still = win::list_processes()
                .iter()
                .any(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n)));
            if !still {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
        if !killed_this_round {
            break;
        }
    }
    killed
}

fn leftover_procs(names: &[&str]) -> Vec<String> {
    win::list_processes()
        .into_iter()
        .filter(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n)))
        .map(|p| format!("{}({})", p.name, p.pid))
        .collect()
}

fn stop_current_tunnel() -> bool {
    let port = control_port();
    let Ok(mut s) = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    ) else {
        return false;
    };
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = s.write_all(b"{\"op\":\"stop\"}\n");
    let _ = s.flush();
    thread::sleep(Duration::from_millis(150));
    true
}

/// Stops SparkProxy's desktop app and helper so they cannot fight our tunnel
/// and waits for their tunnel to go down (killing the app closes its control
/// connection, which stops the runner it owned).
fn evict_spark_app() {
    let killed = kill_procs(APP_PROCS);
    if killed > 0 {
        log::info!(
            "SparkProxy tətbiqi dayandırıldı ({} proses) — VPN idarəsi ələ alınır",
            killed
        );
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !win::tunnel_adapter_up() {
            return;
        }
        thread::sleep(Duration::from_millis(120));
    }
    if win::tunnel_adapter_up() {
        log::info!("SparkProxy adapteri hələ də qalxıqdır; tunnel 'stop' göndərilir");
        let _ = stop_current_tunnel();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && win::tunnel_adapter_up() {
            thread::sleep(Duration::from_millis(120));
        }
    }
}

/// Connects to `target` (or switches from the current country to `target`).
/// Returns `(success, was_connected_before)`.
pub fn connect_or_switch(target: &Country, cancel: &dyn Fn() -> bool) -> (bool, bool) {
    let st0 = spark_status();
    let was_connected = st0.connected;
    log::info!(
        "connect_or_switch: target={} [{}] was_connected={} managed={} cur={} adapter={}",
        target.name,
        target.code,
        was_connected,
        st0.managed,
        st0.conn_key,
        st0.adapter_up
    );
    if st0.managed && st0.adapter_up && st0.conn_key.eq_ignore_ascii_case(target.code) {
        log::info!("artıq həmin ölkəyə bizim tunnel ilə qoşuludur; təkrar qoşulma gözlənilmir");
        return (true, true);
    }
    if cancel() {
        return (false, was_connected);
    }

    // If we already own a tunnel (previous country), mark it as intentionally
    // replaced before the new start stops it on the service side. With a live
    // tunnel of our own there is no SparkProxy desktop app to evict, and we
    // must not wait for the adapter to drop (it stays up until the new start).
    let have_tunnel = {
        let g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref() {
            Some(t) => {
                t.expect_replace.store(true, Ordering::SeqCst);
                t.alive.load(Ordering::SeqCst)
            }
            None => false,
        }
    };

    if !have_tunnel {
        evict_spark_app();
        if cancel() {
            return (false, was_connected);
        }
    }
    let port = match ensure_control_port() {
        Ok(p) => p,
        Err(e) => {
            log::error!("{}", e);
            return (false, was_connected);
        }
    };
    let token = match device_token() {
        Ok(t) => t,
        Err(e) => {
            log::error!("SparkProxy cihaz tokeni alınmadı: {}", e);
            return (false, was_connected);
        }
    };
    if cancel() {
        return (false, was_connected);
    }
    let t0 = Instant::now();
    let new_tunnel = match open_tunnel(port, &token, target.code, cancel) {
        Ok(t) => t,
        Err(e) => {
            log::warning!(
                "VPN qoşulmadı: {} [{}]: {}",
                target.name,
                target.code,
                e
            );
            // If the old tunnel was not replaced after all, let it be logged normally.
            {
                let g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(t) = g.as_ref() {
                    if t.alive.load(Ordering::SeqCst) {
                        t.expect_replace.store(false, Ordering::SeqCst);
                    }
                }
            }
            return (false, was_connected);
        }
    };
    drop(token);

    let old = {
        let mut g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
        g.replace(new_tunnel)
    };
    if let Some(mut o) = old {
        o.expect_replace.store(true, Ordering::SeqCst);
        o.shutdown(false);
        log::info!("köhnə VPN tunnel bağlantısı bağlandı [{}]", o.country);
    }

    let info = egress_info(Duration::from_secs(4));
    log::info!(
        "qoşuldu: {} [{}] ({:.1}s) egress={} ({})",
        target.name,
        target.code,
        t0.elapsed().as_secs_f64(),
        info.as_ref()
            .and_then(|i| i.get("query"))
            .and_then(|v| v.as_str())
            .unwrap_or("?"),
        info.as_ref()
            .and_then(|i| i.get("countryCode"))
            .and_then(|v| v.as_str())
            .unwrap_or("?")
    );
    (true, was_connected)
}

/// Disconnects the VPN: stops our tunnel (or a foreign one over the control
/// port) and waits for the SparkProxy adapter to go down.
pub fn disconnect(cancel: &dyn Fn() -> bool) -> bool {
    let st = spark_status();
    let old = {
        let mut g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
        g.take()
    };
    if !st.adapter_up && old.is_none() {
        log::info!("disconnect: artıq qoşulu deyil");
        return true;
    }
    if let Some(mut t) = old {
        log::info!("VPN ayrılır [{}] (idarəetmə bağlantısı ilə)", t.country);
        t.expect_replace.store(true, Ordering::SeqCst);
        t.shutdown(true);
    } else {
        log::info!("VPN ayrılır (tunnel 'stop' ilə)");
        let _ = stop_current_tunnel();
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if !win::tunnel_adapter_up() {
            log::info!("disconnect: ok");
            return true;
        }
        if cancel() && Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
    if win::tunnel_adapter_up() {
        // Something (usually the SparkProxy desktop app) is fighting the
        // disconnect: stop it, then ask the tunnel to stop once more.
        log::info!("VPN adapteri hələ qalxıqdır; SparkProxy tətbiqi dayandırılıb yenidən sınanılır");
        let _ = kill_procs(APP_PROCS);
        let _ = stop_current_tunnel();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !win::tunnel_adapter_up() {
                log::info!("disconnect: ok (fallback)");
                return true;
            }
            thread::sleep(Duration::from_millis(120));
        }
    }
    log::warning!("disconnect: adapter hələ də qalxıqdır");
    false
}

/// Ends all SparkProxy VPN tasks: disconnects, terminates the SparkProxy
/// desktop/helper processes (the tunnel service itself is left alone so the
/// next run can still use it) and waits for the VPN adapter to go down.
/// Returns the number of processes terminated.
pub fn terminate_all() -> usize {
    let _ = disconnect(&|| false);
    let mut killed = kill_procs(ALL_PROCS);
    // End a user-owned spark-tunnel.exe copy if one exists, but never touch
    // the Windows service binary (C:\Program Files\SparkProxy Tunnel\...).
    let user_dir = spark_dir()
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    for p in win::list_processes() {
        if !p.name.eq_ignore_ascii_case("spark-tunnel.exe") {
            continue;
        }
        if let Some(path) = win::process_image_path(p.pid) {
            let lp = path.replace('/', "\\").to_ascii_lowercase();
            if lp.starts_with(&user_dir) && win::terminate_pid(p.pid) {
                killed += 1;
            }
        }
    }
    for _ in 0..25 {
        if !win::tunnel_adapter_up() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    {
        let mut g = TUNNEL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut t) = g.take() {
            t.shutdown(false);
        }
    }
    let left = leftover_procs(ALL_PROCS);
    log::info!(
        "SparkProxy VPN sonlandırıldı: {} proses, adapter_up={}, qalan: {}",
        killed,
        win::tunnel_adapter_up(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_file_path() {
        let p = token_file();
        assert!(p.ends_with("flutter_secure_storage.dat"));
        assert!(p.to_string_lossy().contains("com.sparkproxy"));
    }

    #[test]
    fn control_port_has_fallback() {
        let p = control_port();
        assert!(p >= 1024);
    }
}
