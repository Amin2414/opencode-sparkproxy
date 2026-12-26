//! GitHub-based self update: checks the latest release of
//! `Amin2414/opencode-sparkproxy` with `curl.exe`, downloads the Setup asset
//! when a newer version exists and runs it silently (`/S`). The installer
//! replaces the app, recreates shortcuts and starts the new tray version.

use std::fs;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;

use crate::engine::SharedUi;
use crate::log;

const REPO: &str = "Amin2414/opencode-sparkproxy";
const ASSET_NAME: &str = "OpenCode-SparkProxy-Setup.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    pub url: Option<String>,
}

fn strip_v(s: &str) -> String {
    s.trim().trim_start_matches(['v', 'V']).to_string()
}

fn parse_version(s: &str) -> Vec<u64> {
    let core = s.trim().trim_start_matches(['v', 'V']);
    core.split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect()
}

/// Returns true when `a` is a strictly newer semantic version than `b`.
pub fn version_gt(a: &str, b: &str) -> bool {
    let pa = parse_version(a);
    let pb = parse_version(b);
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn curl_json(url: &str) -> Result<Value, String> {
    let out = Command::new("curl.exe")
        .args([
            "-sS",
            "-f",
            "-L",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: OpenCode-SparkProxy",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe işə salınmadı: {}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "GitHub API xətası: {}",
            err.trim().chars().take(200).collect::<String>()
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("GitHub cavabı JSON deyil: {}", e))
}

pub fn fetch_latest() -> Result<UpdateInfo, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", REPO);
    let v = curl_json(&url)?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "release cavabında tag_name yoxdur".to_string())?;
    let latest = strip_v(tag);
    let asset_url = v
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter().find(|a| {
                a.get("name").and_then(|n| n.as_str()) == Some(ASSET_NAME)
            })
        })
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string());
    Ok(UpdateInfo {
        current: CURRENT_VERSION.to_string(),
        newer: version_gt(&latest, CURRENT_VERSION),
        latest,
        url: asset_url,
    })
}

fn download(url: &str, dest: &std::path::Path) -> Result<u64, String> {
    let _ = fs::remove_file(dest);
    let out = Command::new("curl.exe")
        .args([
            "-sS",
            "-f",
            "-L",
            "--max-time",
            "180",
            "-H",
            "User-Agent: OpenCode-SparkProxy",
            "-o",
            &dest.to_string_lossy(),
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe işə salınmadı: {}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "endirmə xətası: {}",
            err.trim().chars().take(200).collect::<String>()
        ));
    }
    let len = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if len < 1_000_000 {
        return Err(format!("endirilən Setup faylı çox kiçikdir ({} bayt)", len));
    }
    Ok(len)
}

/// Downloads and starts the new Setup silently. On success the installer is
/// running and our app has been asked to exit.
pub fn install_update(info: &UpdateInfo, shared: &SharedUi) -> Result<(), String> {
    let url = info
        .url
        .as_deref()
        .ok_or_else(|| format!("release-də {} asseti yoxdur", ASSET_NAME))?;
    let tmp = std::env::temp_dir().join(format!(
        "OpenCode-SparkProxy-Setup-{}-{}.exe",
        info.latest.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_"),
        std::process::id()
    ));
    shared.set_update_status(format!("Yeni versiya {} yüklənir…", info.latest));
    log::info!("yeniləmə endirilir: {} → {}", url, tmp.display());
    let size = download(url, &tmp)?;
    log::info!("yeniləmə endirildi ({} KB): {}", size / 1024, tmp.display());
    Command::new(&tmp)
        .arg("/S")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Setup işə salınmadı: {}", e))?;
    shared.updating.store(true, Ordering::SeqCst);
    shared.set_update_status(format!(
        "Quraşdırıcı işə salındı (v{}) — tətbiq yenilənir…",
        info.latest
    ));
    std::thread::sleep(Duration::from_millis(300));
    shared.exit_requested.store(true, Ordering::SeqCst);
    Ok(())
}

/// Checks GitHub and installs a newer release when present. Returns true when
/// an installer was started. Never panics; errors are logged and shown in the
/// GUI/tray status.
pub fn check_now(shared: &SharedUi, auto: bool) -> bool {
    shared.set_update_status("Yeniləmə yoxlanılır…");
    match fetch_latest() {
        Ok(info) => {
            if info.newer {
                log::info!(
                    "yeni versiya tapıldı: {} (cari {})",
                    info.latest,
                    info.current
                );
                shared.set_event(format!("Yeni versiya tapıldı: v{}", info.latest), false);
                match install_update(&info, shared) {
                    Ok(()) => {
                        log::info!("yeniləmə quraşdırıcısı işə salındı: v{}", info.latest);
                        true
                    }
                    Err(e) => {
                        log::warning!("yeniləmə quraşdırılmadı: {}", e);
                        shared.set_update_status(format!("Yeniləmə alınmadı: {}", e));
                        shared.set_event(format!("Yeniləmə alınmadı: {}", e), true);
                        false
                    }
                }
            } else {
                log::info!("yeniləmə yoxdur: ən son versiya {}", info.latest);
                shared.set_update_status(format!("Ən son versiya: v{}", info.latest));
                if !auto {
                    shared.set_event(format!("Yeniləmə yoxdur (v{})", info.latest), false);
                }
                false
            }
        }
        Err(e) => {
            log::warning!("yeniləmə yoxlanmadı: {}", e);
            shared.set_update_status(format!("Yeniləmə yoxlanmadı: {}", e));
            if !auto {
                shared.set_event("Yeniləmə yoxlanmadı (internet?)", true);
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(version_gt("1.1.0", "1.0.2"));
        assert!(version_gt("v1.10.0", "1.9.9"));
        assert!(version_gt("2.0", "1.9.9"));
        assert!(!version_gt("1.0.2", "1.0.2"));
        assert!(!version_gt("1.0.1", "1.0.2"));
        assert!(!version_gt("1.0.2", "v1.0.2"));
        assert!(version_gt("1.1.0-rc1", "1.0.9"));
        assert_eq!(strip_v("v1.2.3"), "1.2.3");
    }
}
