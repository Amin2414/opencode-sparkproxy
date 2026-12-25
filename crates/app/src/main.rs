//! OpenCode-SparkProxy tray app entry point and CLI helpers.
//!
//! Usage:
//!   opencode-sparkproxy [--autostart] [--console]   (tray app, default)
//!   opencode-sparkproxy --status
//!   opencode-sparkproxy --disconnect
//!   opencode-sparkproxy --spark-select <CODE>
//!   opencode-sparkproxy --test-limit <ses_...> --exit-after-test [--allow-multi]
//!   opencode-sparkproxy --uninstall [--silent]
//!   opencode-sparkproxy --version

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod countries;
mod engine;
mod http;
mod log;
mod opencode;
mod spark;
mod state;
mod tray;
mod util;
mod win;

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::thread;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::CreateMutexW;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "OpenCodeSparkProxy";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\OpenCode-SparkProxy";

fn attach_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn print_help() {
    println!(
        "OpenCode-SparkProxy {}\n\n\
İstifadə:\n  \
opencode-sparkproxy [--autostart] [--console]   Tray tətbiqi (default)\n  \
opencode-sparkproxy --status                     Vəziyyəti göstər (JSON)\n  \
opencode-sparkproxy --disconnect                 SparkProxy VPN-i ayır\n  \
opencode-sparkproxy --forget-bad                 İşləməyən ölkələr yaddaşını təmizlə\n  \
opencode-sparkproxy --spark-select <CODE>        SparkProxy-də ölkə seç (test)\n  \
opencode-sparkproxy --test-limit <ses_...> --exit-after-test [--allow-multi]\n  \
opencode-sparkproxy --uninstall [--silent]       Tətbiqi sil\n  \
opencode-sparkproxy --version",
        VERSION
    );
}

fn cmd_status() {
    let desks = opencode::find_desktop_pids();
    let svc = if desks.is_empty() {
        None
    } else {
        opencode::discover_service(&desks)
    };
    let st = spark::spark_status();
    let used = state::used_list();
    let bad = state::bad_list();
    let j = serde_json::json!({
        "version": VERSION,
        "opencode_running": !desks.is_empty(),
        "opencode_pids": desks,
        "service_found": svc.is_some(),
        "service_port": svc.as_ref().map(|s| s.port),
        "spark_connected": st.connected,
        "spark_adapter_up": st.adapter_up,
        "spark_country": st.conn_key,
        "spark_selected": st.selected,
        "used_today": used,
        "used_count": used.len(),
        "bad_countries": bad,
        "bad_count": bad.len(),
        "total_countries": countries::COUNTRIES.len(),
        "state_file": util::state_file().display().to_string(),
        "log_file": util::log_file().display().to_string(),
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap_or_default());
}

fn cmd_spark_select(code: &str) -> i32 {
    let Some(country) = spark::find_country(code) else {
        eprintln!("Naməlum ölkə kodu: {}", code);
        return 2;
    };
    match spark::SparkUi::enter() {
        Ok(mut ui) => {
            let ok = ui.select_country(country, &|| false);
            println!(
                "{} [{}] seçimi: {}",
                country.name,
                country.code,
                if ok { "OK" } else { "ALINMADI" }
            );
            drop(ui);
            if ok {
                0
            } else {
                1
            }
        }
        Err(e) => {
            eprintln!("SparkUI açılmadı: {}", e);
            1
        }
    }
}

fn cmd_disconnect() -> i32 {
    let ok = spark::disconnect(&|| false);
    println!("VPN ayrıldı: {}", if ok { "bəli" } else { "xeyr" });
    if ok {
        0
    } else {
        1
    }
}

fn cmd_forget_bad() -> i32 {
    let n = state::clear_bad();
    println!(
        "İşləməyən ölkələr siyahısı təmizləndi ({} ölkə silindi).",
        n
    );
    0
}

fn cmd_uninstall(silent: bool) -> i32 {
    // Stop any other running tray instance first so the files are not locked
    // and it cannot recreate the data folder.
    let me = std::process::id();
    for p in win::list_processes() {
        if p.pid != me && p.name.eq_ignore_ascii_case("opencode-sparkproxy.exe") {
            win::terminate_pid(p.pid);
        }
    }
    for _ in 0..30 {
        let still = win::list_processes()
            .iter()
            .any(|p| p.pid != me && p.name.eq_ignore_ascii_case("opencode-sparkproxy.exe"));
        if !still {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    let run_removed = win::reg_delete_value(RUN_KEY, RUN_VALUE);
    let uninst_removed = win::reg_delete_tree(UNINSTALL_KEY);
    let data = util::data_dir();
    let data_removed = if data.exists() {
        match std::fs::remove_dir_all(&data) {
            Ok(_) => true,
            Err(_) => {
                // files may still be held by a running instance; try later
                thread::sleep(std::time::Duration::from_millis(600));
                std::fs::remove_dir_all(&data).is_ok()
            }
        }
    } else {
        true
    };
    // If the executable lives in our per-user install folder, remove the
    // whole folder after this process exits.
    let exe = std::env::current_exe().unwrap_or_default();
    let install_dir = util::localappdata()
        .join("Programs")
        .join("OpenCode-SparkProxy");
    let mut scheduled = false;
    if let Some(parent) = exe.parent() {
        let same = parent
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(
                install_dir
                    .to_string_lossy()
                    .trim_end_matches(['\\', '/']),
            );
        if same {
            // raw_arg avoids Rust's standard quoting, which cmd.exe /C parses
            // differently when the command itself contains quoted paths.
            let script = format!(
                "/C ping -n 3 127.0.0.1 >NUL & rmdir /S /Q \"{}\"",
                install_dir.display()
            );
            let _ = Command::new("cmd.exe")
                .raw_arg(script)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn();
            scheduled = true;
        }
    }
    if !silent {
        println!(
            "Run dəyəri silindi: {} | Uninstall açarı silindi: {} | Məlumat qovluğu silindi: {} | Proqram qovluğu növbəyə qoyuldu: {}",
            run_removed, uninst_removed, data_removed, scheduled
        );
    }
    0
}

fn acquire_single_instance() -> Option<HANDLE> {
    let name = util::wide("Local\\OpenCodeSparkProxyTray");
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(h) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = windows::Win32::Foundation::CloseHandle(h);
                    None
                } else {
                    Some(h)
                }
            }
            Err(_) => None,
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    let value_of = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a.eq_ignore_ascii_case(flag))
            .and_then(|i| args.get(i + 1))
            .cloned()
    };

    win::set_dpi_aware();

    if has("--version") || has("-V") {
        attach_console();
        println!("OpenCode-SparkProxy {}", VERSION);
        return;
    }
    if has("--help") || has("-h") || has("/?") {
        attach_console();
        print_help();
        return;
    }
    if has("--status") {
        attach_console();
        log::init(false);
        cmd_status();
        return;
    }
    if has("--disconnect") {
        attach_console();
        log::init(false);
        std::process::exit(cmd_disconnect());
    }
    if has("--forget-bad") {
        attach_console();
        log::init(false);
        std::process::exit(cmd_forget_bad());
    }
    if let Some(code) = value_of("--spark-select") {
        attach_console();
        log::init(true);
        std::process::exit(cmd_spark_select(&code));
    }
    if has("--uninstall") {
        attach_console();
        log::init(false);
        std::process::exit(cmd_uninstall(has("--silent") || has("/S")));
    }
    if let Some(sid) = value_of("--test-limit") {
        attach_console();
        log::init(true);
        let allow_multi = has("--allow-multi");
        let exit_after = has("--exit-after-test");
        let _mutex = if allow_multi { None } else { acquire_single_instance() };
        let shared = engine::SharedUi::new();
        let code = engine::run_engine(
            shared,
            engine::EngineOptions {
                test_limit: Some(sid),
                exit_after_test: exit_after,
                disconnect_on_exit: true,
            },
        );
        std::process::exit(code);
    }

    // Tray mode (default / --autostart).
    let console = has("--console");
    log::init(console);
    let _mutex = match acquire_single_instance() {
        Some(m) => m,
        None => {
            log::info!("Tray tətbiqi artıq işləyir; yeni nüsxə çıxır");
            return;
        }
    };
    log::info!("=== OpenCode-SparkProxy {} başladı ===", VERSION);
    let shared = engine::SharedUi::new();
    let sh_engine = shared.clone();
    let handle = thread::spawn(move || {
        engine::run_engine(sh_engine, engine::EngineOptions::default())
    });
    let tray_code = tray::run_tray(shared.clone());
    if !shared.engine_done.load(Ordering::SeqCst) {
        shared.exit_requested.store(true, Ordering::SeqCst);
    }
    let _ = handle.join();
    log::info!("=== OpenCode-SparkProxy dayandı ===");
    std::process::exit(tray_code);
}
