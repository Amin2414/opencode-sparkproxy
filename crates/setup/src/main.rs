//! OpenCode-SparkProxy per-user installer.
//!
//! A single self-contained `.exe`: the tray application and the official
//! SparkProxy installer are appended to this stub at build time:
//!
//! ```text
//! [app.exe][SparkProxy-Windows-x64-Setup.exe][manifest JSON][manifest_len u64 LE]["OCSP_SETUP_PAYLOAD_V1"]
//! ```
//!
//! The installer extracts everything to a temp folder, silently installs
//! SparkProxy if it is missing (the official installer may show a UAC prompt),
//! copies the tray app to `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy`, writes
//! the HKCU autostart + uninstall registry entries and starts the tray app.
//! No administrator rights are needed for our own files.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
};

const MAGIC: &[u8] = b"OCSP_SETUP_PAYLOAD_V1";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "OpenCodeSparkProxy";
const UNINSTALL_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\OpenCode-SparkProxy";
const APP_EXE_NAME: &str = "opencode-sparkproxy.exe";

#[derive(Deserialize)]
struct Manifest {
    version: String,
    /// Size of the installer stub (the payload starts right after it).
    stub_size: u64,
    app_size: u64,
    spark_size: u64,
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn localappdata() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
}

fn install_dir() -> PathBuf {
    localappdata().join("Programs").join("OpenCode-SparkProxy")
}

fn spark_dir() -> PathBuf {
    localappdata().join("Programs").join("SparkProxy")
}

fn msg(text: &str, error: bool) {
    let wtext = wide(text);
    let wtitle = wide("OpenCode-SparkProxy Setup");
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(wtext.as_ptr()),
            PCWSTR(wtitle.as_ptr()),
            MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

// ------------------------------------------------------------------ registry
fn reg_set_value(subkey: &str, name: &str, ty: REG_VALUE_TYPE, bytes: &[u8]) -> bool {
    let wsub = wide(subkey);
    let mut hkey = HKEY::default();
    unsafe {
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if rc.0 != 0 {
            return false;
        }
        let wname = wide(name);
        let rc = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, ty, Some(bytes));
        let _ = RegCloseKey(hkey);
        rc.0 == 0
    }
}

fn reg_sz(subkey: &str, name: &str, value: &str) -> bool {
    let mut bytes: Vec<u8> = Vec::new();
    for w in wide(value) {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    reg_set_value(subkey, name, REG_SZ, &bytes)
}

fn reg_dword(subkey: &str, name: &str, value: u32) -> bool {
    reg_set_value(subkey, name, REG_DWORD, &value.to_le_bytes())
}

// ------------------------------------------------------------------ payload
struct Payload {
    app: Vec<u8>,
    spark: Vec<u8>,
    manifest: Manifest,
}

fn parse_payload(exe: &[u8]) -> Result<Payload, String> {
    let footer = MAGIC.len() + 8;
    if exe.len() < footer || &exe[exe.len() - MAGIC.len()..] != MAGIC {
        return Err("Bu fayl OpenCode-SparkProxy quraşdırıcısı deyil və ya zədələnib.".into());
    }
    let len_off = exe.len() - footer;
    let manifest_len =
        u64::from_le_bytes(exe[len_off..len_off + 8].try_into().unwrap()) as usize;
    if manifest_len == 0 || manifest_len > len_off || manifest_len > 1024 * 1024 {
        return Err("Quraşdırıcı məlumatı zədələnib (manifest).".into());
    }
    let manifest_bytes = &exe[len_off - manifest_len..len_off];
    let manifest: Manifest = serde_json::from_slice(manifest_bytes)
        .map_err(|e| format!("Quraşdırıcı manifesti oxunmadı: {}", e))?;
    let payload_end = len_off - manifest_len;
    let start = manifest.stub_size as usize;
    let app_size = manifest.app_size as usize;
    let spark_size = manifest.spark_size as usize;
    if app_size == 0
        || start.checked_add(app_size).and_then(|v| v.checked_add(spark_size)).is_none()
        || start + app_size + spark_size > payload_end
    {
        return Err("Quraşdırıcı məlumatı zədələnib (ölçülər uyğun deyil).".into());
    }
    Ok(Payload {
        app: exe[start..start + app_size].to_vec(),
        spark: exe[start + app_size..start + app_size + spark_size].to_vec(),
        manifest,
    })
}

fn run_quiet(exe: &Path, args: &[&str]) -> bool {
    Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn kill_running_app() {
    // The setup stub has a different image name, so this only stops an old
    // tray instance holding our installed exe.
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/IM", APP_EXE_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

fn copy_with_retry(src: &Path, dst: &Path) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..12 {
        match fs::copy(src, dst) {
            Ok(_) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                kill_running_app();
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(last)
}

fn cleanup(dir: &Path) {
    for _ in 0..5 {
        if fs::remove_dir_all(dir).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn main() {
    let silent = std::env::args()
        .skip(1)
        .any(|a| matches!(a.as_str(), "--silent" | "/S" | "-s" | "/s"));

    let result = install();
    match &result {
        Ok(summary) => {
            if !silent {
                msg(summary, false);
            }
        }
        Err(e) => {
            if !silent {
                msg(&format!("Quraşdırma alınmadı:\n\n{}", e), true);
            }
            std::process::exit(1);
        }
    }
}

fn install() -> Result<String, String> {
    let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bytes = fs::read(&self_exe).map_err(|e| format!("{:?} oxunmadı: {}", self_exe, e))?;
    let payload = parse_payload(&bytes)?;
    let version = payload.manifest.version.clone();

    let temp = std::env::temp_dir().join(format!("OCSP-Setup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(&temp).map_err(|e| format!("temp qovluq yaradılmadı: {}", e))?;

    let temp_app = temp.join(APP_EXE_NAME);
    fs::write(&temp_app, &payload.app).map_err(|e| format!("app.exe yazılmadı: {}", e))?;

    let temp_spark = temp.join("SparkProxy-Windows-x64-Setup.exe");
    if !payload.spark.is_empty() {
        fs::write(&temp_spark, &payload.spark)
            .map_err(|e| format!("SparkProxy quraşdırıcısı yazılmadı: {}", e))?;
    }

    // 1) SparkProxy VPN (official installer) if it is not installed yet.
    let mut spark_note;
    let spark_exe = spark_dir().join("SparkProxy.exe");
    if spark_exe.is_file() {
        spark_note = "SparkProxy VPN artıq quraşdırılıb.".to_string();
    } else if temp_spark.is_file() && payload.manifest.spark_size > 0 {
        let ok = run_quiet(&temp_spark, &["/S"]);
        let mut installed = spark_exe.is_file();
        for _ in 0..20 {
            if installed {
                break;
            }
            thread::sleep(Duration::from_millis(500));
            installed = spark_exe.is_file();
        }
        if installed {
            spark_note = "SparkProxy VPN quraşdırıldı.".to_string();
        } else if ok {
            // The NSIS extractor may finish in a child process; trust it.
            spark_note = "SparkProxy VPN quraşdırıcısı işə salındı.".to_string();
        } else {
            spark_note = "SparkProxy VPN quraşdırıcısı tamamlanmadı (UAC rədd edilmiş ola bilər). \
SparkProxy-ni əl ilə quraşdırın."
                .to_string();
        }
    } else {
        spark_note = "SparkProxy quraşdırıcısı quraşdırma paketinə daxil edilməyib.".to_string();
    }

    // 2) Install the tray app per-user.
    let dir = install_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("{} yaradılmadı: {}", dir.display(), e))?;
    let dst = dir.join(APP_EXE_NAME);
    kill_running_app();
    copy_with_retry(&temp_app, &dst)
        .map_err(|e| format!("{} yazılmadı: {}", dst.display(), e))?;

    let exe_path = dst.to_string_lossy().into_owned();
    let dir_path = dir.to_string_lossy().into_owned();

    // 3) Autostart + Add/Remove Programs entries (HKCU, no admin needed).
    let quoted = format!("\"{}\"", exe_path);
    let run_ok = reg_sz(RUN_KEY, RUN_VALUE, &format!("{} --autostart", quoted));
    let mut uninst_ok = true;
    uninst_ok &= reg_sz(UNINSTALL_KEY, "DisplayName", "OpenCode-SparkProxy");
    uninst_ok &= reg_sz(UNINSTALL_KEY, "DisplayVersion", &version);
    uninst_ok &= reg_sz(UNINSTALL_KEY, "Publisher", "Amin İsmayılov");
    uninst_ok &= reg_sz(UNINSTALL_KEY, "InstallLocation", &dir_path);
    uninst_ok &= reg_sz(UNINSTALL_KEY, "DisplayIcon", &exe_path);
    uninst_ok &= reg_sz(
        UNINSTALL_KEY,
        "UninstallString",
        &format!("{} --uninstall", quoted),
    );
    uninst_ok &= reg_dword(UNINSTALL_KEY, "NoModify", 1);
    uninst_ok &= reg_dword(UNINSTALL_KEY, "NoRepair", 1);
    let size_kb = ((dst.metadata().map(|m| m.len()).unwrap_or(0)) / 1024) as u32;
    let _ = reg_dword(UNINSTALL_KEY, "EstimatedSize", size_kb);

    // 4) Start the tray app now (autostart will also start it at logon).
    let launched = Command::new(&dst)
        .arg("--autostart")
        .current_dir(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok();

    cleanup(&temp);

    if !run_ok {
        return Err("Avtomatik başlatma (HKCU Run) yazılmadı.".into());
    }
    Ok(format!(
        "OpenCode-SparkProxy {} quraşdırıldı.\n\n\
Tray tətbiqi: {}\n{}\n\
Avtomatik başlatma: aktiv (Windows açılanda işə düşür)\n\
Tray ikonu: {}\n\n\
{}{}\n\n\
Qeyd: «continue» göndərmək üçün OpenCode-da ən azı bir söhbət açıq olmalıdır. \
OpenCode bağlananda VPN avtomatik ayrılır, yenidən açılanda izləmə davam edir.",
        version,
        exe_path,
        if uninst_ok {
            "Proqramlar siyahısına əlavə edildi (Silinməsi: «OpenCode-SparkProxy» və ya exe --uninstall)."
        } else {
            "Proqramlar siyahısı qeydləri qismən yazıldı."
        },
        if launched {
            "Tray tətbiqi işə salındı."
        } else {
            "Tray tətbiqi işə salına bilmədi — OpenCode-SparkProxy-ni əl ilə açın."
        },
        spark_note,
        ""
    ))
}
