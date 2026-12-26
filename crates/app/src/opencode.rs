//! OpenCode desktop / service discovery, HTTP API helpers, limit-event
//! parsing and process lifecycle helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http;
use crate::log;
use crate::state;
use crate::util;
use crate::win;

pub const OPENCODE_USER: &str = "opencode";
pub const LIMIT_EVENT_TYPES: [&str; 4] = [
    "session.step.failed",
    "session.execution.failed",
    "session.retry.scheduled",
    "session.compaction.failed",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub pid: u32,
    pub port: u16,
    pub base: String,
    pub password: String,
}

// ------------------------------------------------------------------ parsing
pub fn is_limit_text(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("free usage limit reached")
        || t.contains("free models work in opencode")
        || t.contains("free-limit")
}

pub fn find_session_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(Value::String(s)) = map.get("sessionID") {
                if s.starts_with("ses_") {
                    return Some(s.clone());
                }
            }
            for val in map.values() {
                if let Some(s) = find_session_id(val) {
                    return Some(s);
                }
            }
            None
        }
        Value::Array(arr) => {
            for val in arr {
                if let Some(s) = find_session_id(val) {
                    return Some(s);
                }
            }
            None
        }
        _ => None,
    }
}

/// Returns (sessionID, short error blob) if the SSE event is a free-limit error.
/// Only the structured `data.error` field of known failure event types counts.
pub fn is_limit_event(ev: &Value) -> Option<(String, String)> {
    let obj = ev.as_object()?;
    let etype = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if !LIMIT_EVENT_TYPES.contains(&etype) {
        return None;
    }
    let data = obj.get("data").and_then(|v| v.as_object());
    let err = data
        .and_then(|d| d.get("error"))
        .and_then(|v| v.as_object())?;
    let typ = err.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("");
    let blob = format!("{} {}", typ, msg).trim().to_string();
    if !is_limit_text(&blob) {
        return None;
    }
    let sid = data
        .and_then(|d| d.get("sessionID"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| data.and_then(|d| find_session_id(&Value::Object(d.clone()))))
        .or_else(|| find_session_id(ev))
        .unwrap_or_default();
    let short: String = blob.chars().take(300).collect();
    Some((sid, short))
}

/// Checks an `opencode.log` line for the LLM free-limit error. Returns the
/// session id (if present in the line) and the timestamp in unix ms.
pub fn parse_limit_log_line(line: &str) -> Option<(Option<String>, i64)> {
    if !line.contains("level=ERROR") || !line.contains("Free usage limit reached") {
        return None;
    }
    if !line.contains("Failed to drain Session") && !line.contains("AI.Error.QuotaExceeded") {
        return None;
    }
    let mut when = util::now_ms();
    if let Some(rest) = line.strip_prefix("timestamp=") {
        let tok = rest.split_whitespace().next().unwrap_or("");
        if let Some(ms) = util::parse_iso_to_ms(tok) {
            when = ms;
        }
    }
    let sid = line.find("sessionID=ses_").map(|i| {
        let rest = &line[i + "sessionID=".len()..];
        rest.chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect::<String>()
    });
    Some((sid, when))
}

pub fn extract_password_from_json(text: &str) -> Option<String> {
    let trimmed = text.trim_start_matches('\u{feff}');
    let v: Value = serde_json::from_str(trimmed).ok()?;
    v.get("password")
        .and_then(|p| p.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn read_service_password() -> Option<String> {
    let text = fs::read_to_string(util::service_json()).ok()?;
    extract_password_from_json(&text)
}

// ------------------------------------------------------------------ processes
/// Any process whose name contains "opencode" and is not part of
/// OpenCode-SparkProxy itself counts as an OpenCode process. This covers
/// `OpenCode.exe`, `opencode-cli.exe`, `opencode-pty.exe`, helper/renderer
/// processes and differently-named launchers/installs.
pub fn is_opencode_proc_name(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() || n.contains("sparkproxy") {
        return false;
    }
    n.contains("opencode")
}

/// PIDs of top-level windows owned by an OpenCode process.
pub fn opencode_window_pids() -> Vec<u32> {
    let procs = win::list_processes();
    let oc: std::collections::HashSet<u32> = procs
        .iter()
        .filter(|p| p.pid != 0 && is_opencode_proc_name(&p.name))
        .map(|p| p.pid)
        .collect();
    if oc.is_empty() {
        return Vec::new();
    }
    let mut pids: Vec<u32> = Vec::new();
    for h in win::list_top_level_windows() {
        let title = win::window_title(h);
        let class = win::window_class(h);
        if title.trim().is_empty() && class.trim().is_empty() {
            continue;
        }
        let pid = win::window_pid(h);
        if oc.contains(&pid) && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids
}

/// Root OpenCode processes (main/desktop processes and window owners), i.e.
/// matching processes that are not children of another OpenCode process.
pub fn find_desktop_pids() -> Vec<u32> {
    let procs = win::list_processes();
    let by_pid: std::collections::HashMap<u32, &win::ProcInfo> =
        procs.iter().map(|p| (p.pid, p)).collect();
    let oc: Vec<&win::ProcInfo> = procs
        .iter()
        .filter(|p| p.pid != 0 && is_opencode_proc_name(&p.name))
        .collect();
    if oc.is_empty() {
        return Vec::new();
    }
    let mut pids: Vec<u32> = oc
        .iter()
        .filter(|p| {
            !by_pid
                .get(&p.ppid)
                .map(|pp| is_opencode_proc_name(&pp.name))
                .unwrap_or(false)
        })
        .map(|p| p.pid)
        .collect();
    if pids.is_empty() {
        // Only child processes visible (parent already gone) — use them all.
        pids = oc.iter().map(|p| p.pid).collect();
    }
    for wp in opencode_window_pids() {
        if !pids.contains(&wp) {
            pids.push(wp);
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

pub fn all_opencode_pids() -> Vec<win::ProcInfo> {
    win::list_processes()
        .into_iter()
        .filter(|p| p.pid != 0 && is_opencode_proc_name(&p.name))
        .collect()
}

pub fn terminate_all_opencode() -> usize {
    let procs = all_opencode_pids();
    let mut n = 0;
    for p in procs {
        if win::terminate_pid(p.pid) {
            n += 1;
        }
        log::info!("OpenCode prosesi bağlanır: {} (pid={})", p.name, p.pid);
    }
    n
}

pub fn wait_all_opencode_gone(timeout: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let left = all_opencode_pids();
        if left.is_empty() {
            return true;
        }
        for p in &left {
            win::terminate_pid(p.pid);
        }
        if cancel() {
            // still try hard to finish killing our target processes
            thread::sleep(Duration::from_millis(300));
            if all_opencode_pids().is_empty() {
                return true;
            }
        }
        thread::sleep(Duration::from_millis(350));
    }
    all_opencode_pids().is_empty()
}

fn is_launch_exe_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    is_opencode_proc_name(&n) && !n.contains("cli") && !n.contains("pty")
}

fn scan_programs_for_opencode(out: &mut Vec<PathBuf>) {
    let programs = util::localappdata().join("Programs");
    let Ok(rd) = fs::read_dir(&programs) else { return };
    for e in rd.flatten() {
        let d1 = e.path();
        if d1.is_file() {
            if let Some(n) = d1.file_name().and_then(|s| s.to_str()) {
                if is_launch_exe_name(n) {
                    out.push(d1);
                }
            }
            continue;
        }
        if !d1.is_dir() {
            continue;
        }
        if let Ok(rd1) = fs::read_dir(&d1) {
            for e1 in rd1.flatten() {
                let p1 = e1.path();
                if p1.is_file() {
                    if let Some(n) = p1.file_name().and_then(|s| s.to_str()) {
                        if is_launch_exe_name(n) {
                            out.push(p1);
                        }
                    }
                } else if p1.is_dir() {
                    if let Ok(rd2) = fs::read_dir(&p1) {
                        for e2 in rd2.flatten() {
                            let p2 = e2.path();
                            if p2.is_file() {
                                if let Some(n) = p2.file_name().and_then(|s| s.to_str()) {
                                    if is_launch_exe_name(n) {
                                        out.push(p2);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Finds the OpenCode desktop executable path (from any running OpenCode
/// process, persisted state, or known/install locations including a depth-2
/// scan of `%LOCALAPPDATA%\Programs`).
pub fn find_opencode_exe() -> Option<String> {
    for pid in all_opencode_pids().iter().map(|p| p.pid) {
        if let Some(p) = win::process_image_path(pid) {
            let name = Path::new(&p)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if Path::new(&p).is_file() && is_launch_exe_name(&name) {
                state::set_opencode_exe(&p);
                return Some(p);
            }
        }
    }
    if let Some(p) = state::opencode_exe() {
        let name = Path::new(&p)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if Path::new(&p).is_file() && is_launch_exe_name(&name) {
            return Some(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let lad = util::localappdata();
    candidates.push(lad.join("Programs").join("ai.opencode.desktop").join("OpenCode.exe"));
    candidates.push(lad.join("Programs").join("OpenCode").join("OpenCode.exe"));
    candidates.push(lad.join("Programs").join("opencode").join("OpenCode.exe"));
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("OpenCode").join("OpenCode.exe"));
    }
    scan_programs_for_opencode(&mut candidates);
    let mut seen: Vec<String> = Vec::new();
    for c in candidates {
        if !c.is_file() {
            continue;
        }
        let name = c
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_launch_exe_name(&name) {
            continue;
        }
        let s = c.to_string_lossy().into_owned();
        if seen.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
            continue;
        }
        seen.push(s.clone());
        state::set_opencode_exe(&s);
        return Some(s);
    }
    None
}

pub fn spawn_opencode(exe: &str) -> bool {
    let p = Path::new(exe);
    let mut cmd = Command::new(p);
    if let Some(dir) = p.parent() {
        cmd.current_dir(dir);
    }
    match cmd.spawn() {
        Ok(child) => {
            log::info!("OpenCode başladıldı: {} (pid={})", exe, child.id());
            true
        }
        Err(e) => {
            log::error!("OpenCode başladılmadı ({}): {}", exe, e);
            false
        }
    }
}

// ------------------------------------------------------------------ service discovery
pub fn discover_service(desktop_pids: &[u32]) -> Option<Service> {
    let pw = read_service_password()?;
    let listeners = win::listening_ports_by_pid();
    let procs = win::list_processes();
    let mut cands: Vec<(u8, u32, u16)> = Vec::new();
    for p in &procs {
        if !is_opencode_proc_name(&p.name) {
            continue;
        }
        let score = if desktop_pids.contains(&p.ppid) || desktop_pids.contains(&p.pid) {
            0
        } else {
            1
        };
        for (lpid, port) in &listeners {
            if *lpid == p.pid {
                cands.push((score, *lpid, *port));
            }
        }
    }
    cands.sort_unstable();
    cands.dedup();
    let auth = http::basic_auth(OPENCODE_USER, &pw);
    for (_, pid, port) in cands {
        if let Ok(r) = http::get("127.0.0.1", port, "/api/info", Some(&auth), Duration::from_millis(2500)) {
            if r.status == 200 {
                return Some(Service {
                    pid,
                    port,
                    base: format!("http://127.0.0.1:{}", port),
                    password: pw,
                });
            }
        }
    }
    None
}

/// Human-readable detection diagnostics for `--status` / `--watch` / logs.
pub fn diagnostics() -> Vec<String> {
    let mut out = Vec::new();
    let procs = win::list_processes();
    let oc: Vec<&win::ProcInfo> = procs
        .iter()
        .filter(|p| p.pid != 0 && is_opencode_proc_name(&p.name))
        .collect();
    if oc.is_empty() {
        out.push("OpenCode prosesi tapılmadı (adında 'opencode' olan, sparkproxy olmayan proses yoxdur)".into());
    } else {
        let list: Vec<String> = oc
            .iter()
            .map(|p| {
                let exe = win::process_image_path(p.pid).unwrap_or_else(|| "?".into());
                format!("{}[pid={}, ppid={}, exe={}]", p.name, p.pid, p.ppid, exe)
            })
            .collect();
        out.push(format!("OpenCode prosesləri: {}", list.join("; ")));
    }
    let roots = find_desktop_pids();
    out.push(format!("OpenCode kök PID-ləri: {:?}", roots));
    let wins = opencode_window_pids();
    out.push(format!("OpenCode pəncərə PID-ləri: {:?}", wins));
    match read_service_password() {
        Some(_) => out.push(format!("service.json oxundu: {}", util::service_json().display())),
        None => out.push(format!("service.json / parol tapılmadı: {}", util::service_json().display())),
    }
    let listeners = win::listening_ports_by_pid();
    let oc_pids: std::collections::HashSet<u32> = oc.iter().map(|p| p.pid).collect();
    let oc_ports: Vec<String> = listeners
        .iter()
        .filter(|(pid, _)| oc_pids.contains(pid))
        .map(|(pid, port)| format!("{}:{}", pid, port))
        .collect();
    out.push(format!("OpenCode dinləyən portlar (pid:port): {:?}", oc_ports));
    if !roots.is_empty() {
        match discover_service(&roots) {
            Some(svc) => out.push(format!("Servis tapıldı: pid={} port={}", svc.pid, svc.port)),
            None => out.push("Servis tapılmadı (/api/info cavab vermədi)".into()),
        }
    }
    match find_opencode_exe() {
        Some(p) => out.push(format!("OpenCode.exe yolu: {}", p)),
        None => out.push("OpenCode.exe yolu tapılmadı".into()),
    }
    out
}

pub fn service_alive(svc: &Service) -> bool {
    win::pid_alive(svc.pid)
        && win::listening_ports_by_pid()
            .iter()
            .any(|(pid, port)| *pid == svc.pid && *port == svc.port)
}

// ------------------------------------------------------------------ HTTP API
pub fn auth_header(svc: &Service) -> String {
    http::basic_auth(OPENCODE_USER, &svc.password)
}

pub fn session_active(svc: &Service, sid: &str) -> bool {
    let auth = auth_header(svc);
    match http::get("127.0.0.1", svc.port, "/api/session/active", Some(&auth), Duration::from_secs(4)) {
        Ok(r) if r.status == 200 => {
            let Some(v) = r.json() else { return false };
            let data = v.get("data").unwrap_or(&v);
            match data {
                Value::Object(map) => map.contains_key(sid),
                _ => false,
            }
        }
        _ => false,
    }
}

pub fn session_exists(svc: &Service, sid: &str) -> bool {
    let auth = auth_header(svc);
    let path = format!("/api/session/{}", sid);
    matches!(
        http::get("127.0.0.1", svc.port, &path, Some(&auth), Duration::from_secs(4)),
        Ok(r) if r.status == 200
    )
}

pub fn wait_idle(svc: &Service, sid: &str, timeout: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cancel() {
            return false;
        }
        if !session_active(svc, sid) {
            return true;
        }
        thread::sleep(Duration::from_millis(500));
    }
    false
}

pub fn send_prompt(svc: &Service, sid: &str, text: &str, cancel: &dyn Fn() -> bool) -> bool {
    let auth = auth_header(svc);
    let path = format!("/api/session/{}/prompt", sid);
    let body = serde_json::json!({ "text": text }).to_string();
    for attempt in 1..=3 {
        if cancel() {
            return false;
        }
        match http::post_json("127.0.0.1", svc.port, &path, Some(&auth), &body, Duration::from_secs(15)) {
            Ok(r) if r.status == 200 => return true,
            Ok(r) => {
                log::error!(
                    "continue POST {}: HTTP {} {} (cəhd {})",
                    sid,
                    r.status,
                    r.text().chars().take(200).collect::<String>(),
                    attempt
                );
                if r.status == 400 || r.status == 404 {
                    return false;
                }
            }
            Err(e) => log::error!("continue POST xətası: {} (cəhd {})", e, attempt),
        }
        thread::sleep(Duration::from_millis(1500));
    }
    false
}

pub fn recent_session(svc: &Service) -> Option<String> {
    let auth = auth_header(svc);
    let r = http::get(
        "127.0.0.1",
        svc.port,
        "/api/session?limit=1&order=desc",
        Some(&auth),
        Duration::from_secs(4),
    )
    .ok()?;
    if r.status != 200 {
        return None;
    }
    let j = r.json()?;
    let data = j.get("data").cloned().unwrap_or(j);
    match data {
        Value::Array(arr) => arr.first().and_then(|f| {
            f.get("id")
                .or_else(|| f.get("sessionID"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        }),
        Value::Object(map) => {
            if let Some(items) = map
                .get("items")
                .or_else(|| map.get("sessions"))
                .and_then(|v| v.as_array())
            {
                return items.first().and_then(|f| {
                    f.get("id")
                        .or_else(|| f.get("sessionID"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                });
            }
            map.values().find_map(|v| {
                v.get("id")
                    .or_else(|| v.get("sessionID"))
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string())
            })
        }
        _ => None,
    }
}

/// Polls until the new OpenCode instance exposes its service and the given
/// session id is available again.
pub fn wait_service_and_session(
    sid: &str,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Option<Service> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cancel() {
            return None;
        }
        let desks = find_desktop_pids();
        if !desks.is_empty() {
            if let Some(svc) = discover_service(&desks) {
                if session_exists(&svc, sid) {
                    return Some(svc);
                }
            }
        }
        thread::sleep(Duration::from_millis(900));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_event_filter() {
        let free_err = "AI.Error: Free usage limit reached. Free models work in OpenCode (https://opencode.ai); subscribe to OpenCode Go to keep going: https://opencode.ai/go?utm_source=gateway&utm_medium=refusal&utm_campaign=free-limit";
        let ev: Value = serde_json::from_str(&format!(
            r#"{{"id":"evt_x","created":1798182879735,"type":"session.execution.failed","data":{{"sessionID":"ses_d53f07decffe4Psikq3kBlAs2d","error":{{"type":"quota_exceeded","message":{:?},"status":429}}}}}}"#,
            free_err
        ))
        .unwrap();
        let (sid, blob) = is_limit_event(&ev).unwrap();
        assert_eq!(sid, "ses_d53f07decffe4Psikq3kBlAs2d");
        assert!(blob.contains("Free usage limit"));

        let mut ev2 = ev.clone();
        ev2["type"] = Value::String("session.step.failed".into());
        ev2["data"]["sessionID"] = Value::String("ses_abc".into());
        assert_eq!(is_limit_event(&ev2).unwrap().0, "ses_abc");

        let mut ev3 = ev.clone();
        ev3["type"] = Value::String("session.retry.scheduled".into());
        ev3["data"]["sessionID"] = Value::String("ses_retry".into());
        assert_eq!(is_limit_event(&ev3).unwrap().0, "ses_retry");

        let ev4: Value = serde_json::from_str(
            r#"{"type":"session.step.failed","created":1,"data":{"sessionID":"ses_1","error":{"type":"api_error","message":"Rate limit exceeded"}}}"#,
        )
        .unwrap();
        assert!(is_limit_event(&ev4).is_none());
        assert!(is_limit_event(&serde_json::json!({"type":"session.usage.updated","data":{"sessionID":"ses_1"}})).is_none());
        assert!(is_limit_event(&serde_json::json!({"type":"server.connected","data":{}})).is_none());

        let phrase = "Free usage limit reached. Free models work in OpenCode.";
        for (etype, field) in [
            ("session.tool.input.ended", serde_json::json!({"input": {"command": format!("echo {}", phrase)}})),
            ("session.tool.called", serde_json::json!({"name":"shell","input":{"content": phrase}})),
            ("session.reasoning.delta", serde_json::json!({"delta": phrase,"ordinal":0})),
            ("session.reasoning.ended", serde_json::json!({"text": phrase})),
            ("session.text.delta", serde_json::json!({"delta": phrase})),
            ("session.text.ended", serde_json::json!({"text": phrase})),
            ("session.tool.failed", serde_json::json!({"error":{"message": phrase}})),
            ("session.step.started", serde_json::json!({"detail":{"msg": phrase}})),
        ] {
            let mut data = field;
            data["sessionID"] = Value::String("ses_false".into());
            let ev = serde_json::json!({"type": etype, "data": data});
            assert!(is_limit_event(&ev).is_none(), "{}", etype);
        }
        let ev5 = serde_json::json!({"type":"session.execution.failed","data":{"sessionID":"ses_nested","detail":{"msg": phrase}}});
        assert!(is_limit_event(&ev5).is_none());
        let ev6 = serde_json::json!({"type":"session.compaction.failed","data":{"sessionID":"ses_c","error":{"type":"quota","message": phrase}}});
        assert_eq!(is_limit_event(&ev6).unwrap().0, "ses_c");
    }

    #[test]
    fn log_line_filter() {
        let free = "timestamp=2026-12-24T09:32:21.831Z level=ERROR run=f4b72002 message=\"Failed to drain Session\" cause=\"AI.Error: Free usage limit reached. Free models work in OpenCode (https://opencode.ai); subscribe to OpenCode Go to keep going: https://opencode.ai/go?utm_source=gateway&utm_medium=refusal&utm_campaign=free-limit\\n    at h$H (B:/~BUN/root/chunk-x55htfm8.js:3:5943)\" role=server sessionID=ses_dafe22fd3ffe8hORfdhoXzFM4b";
        let (sid, when) = parse_limit_log_line(free).unwrap();
        assert_eq!(sid.as_deref(), Some("ses_dafe22fd3ffe8hORfdhoXzFM4b"));
        assert_eq!(util::iso_utc(when), "2026-12-24T09:32:21+00:00");
        assert!(parse_limit_log_line("level=INFO Free usage limit reached Failed to drain Session").is_none());
        assert!(parse_limit_log_line("level=ERROR something else Free usage limit reached").is_none());
        let quota = "timestamp=2026-12-24T09:32:21.831Z level=ERROR x=1 AI.Error.QuotaExceeded Free usage limit reached sessionID=ses_abc123";
        assert_eq!(parse_limit_log_line(quota).unwrap().0.as_deref(), Some("ses_abc123"));
    }

    #[test]
    fn password_parse() {
        assert_eq!(extract_password_from_json("\u{feff}{\"password\":\"x\"}").as_deref(), Some("x"));
        assert!(extract_password_from_json("{\"password\":\"\"}").is_none());
        assert!(extract_password_from_json("nope").is_none());
    }
}
