//! Windows system tray icon + popup menu and the host message loop for the
//! main GUI window. Left click opens the GUI, right click shows the menu
//! (status, daily used countries, stop/start automation, disconnect VPN,
//! update check, open log, about, exit).

use std::ffi::c_void;
use std::mem::size_of;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, LoadIconW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, TrackPopupMenuEx, TranslateMessage, KillTimer, CREATESTRUCTW,
    GWLP_USERDATA, HICON, HMENU, IDC_ARROW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
    WNDCLASSEXW, WNDCLASS_STYLES, WM_APP, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WM_TIMER, WS_OVERLAPPED,
};

use crate::countries::COUNTRIES;
use crate::engine::{SharedUi, UiSnapshot};
use crate::gui;
use crate::util;

const TRAY_UID: u32 = 1;
const TRAY_CALLBACK_MSG: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;

const ID_PAUSE: usize = 1001;
const ID_DISCONNECT: usize = 1002;
const ID_LOG: usize = 1003;
const ID_ABOUT: usize = 1004;
const ID_EXIT: usize = 1005;
const ID_WINDOW: usize = 1006;
const ID_UPDATE: usize = 1007;

struct TrayCtx {
    shared: Arc<SharedUi>,
    hwnd: HWND,
    gui: HWND,
    icon_active: HICON,
    icon_idle: HICON,
    icon_error: HICON,
    nid: NOTIFYICONDATAW,
    last_sig: String,
}

fn load_icon(hinstance: HINSTANCE, id: usize) -> HICON {
    unsafe { LoadIconW(hinstance, PCWSTR(id as usize as *const u16)).unwrap_or_default() }
}

fn build_tooltip(snap: &UiSnapshot) -> String {
    let state = if snap.paused {
        "Dayandırılıb".to_string()
    } else if let Some(b) = &snap.busy {
        b.clone()
    } else if snap.oc_running && snap.service_found {
        "Aktiv".to_string()
    } else if snap.oc_running {
        "OpenCode açılır…".to_string()
    } else {
        "OpenCode bağlıdır".to_string()
    };
    let vpn = if snap.spark_connected && !snap.spark_country.is_empty() {
        format!("VPN: qoşulu ({})", snap.spark_country)
    } else {
        "VPN: ayrılıb".to_string()
    };
    let tip = format!(
        "OpenCode-SparkProxy — M2026201206 · M656a2\n{}\n{}\nBu gün: {}/{} ölkə",
        state,
        vpn,
        snap.used.len(),
        COUNTRIES.len()
    );
    tip.chars().take(120).collect()
}

fn make_nid(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK_MSG;
    nid.hIcon = icon;
    for (i, ch) in tip.encode_utf16().take(127).enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}

unsafe fn menu_append(
    menu: HMENU,
    flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) {
    let w = util::wide(text);
    let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
}

unsafe fn menu_separator(menu: HMENU) {
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
}

fn update_tray(ctx: &mut TrayCtx, force: bool) {
    let snap = ctx.shared.snapshot();
    let (icon_id, icon) = if snap.error {
        (3usize, ctx.icon_error)
    } else if snap.paused || !snap.oc_running || !snap.service_found {
        (2usize, ctx.icon_idle)
    } else {
        (1usize, ctx.icon_active)
    };
    let tip = build_tooltip(&snap);
    let sig = format!("{}|{}", icon_id, tip);
    if !force && sig == ctx.last_sig {
        return;
    }
    let nid = make_nid(ctx.hwnd, icon, &tip);
    let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid).0 != 0 };
    if !ok {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }
    ctx.nid = nid;
    ctx.last_sig = sig;
}

fn open_log() {
    let path = util::log_file();
    if path.exists() {
        let _ = Command::new("notepad.exe").arg(&path).spawn();
    } else {
        let wtext = util::wide("Log faylı hələ yoxdur.");
        let wtitle = util::wide("OpenCode — SparkProxy");
        unsafe {
            let _ = MessageBoxW(
                None,
                PCWSTR(wtext.as_ptr()),
                PCWSTR(wtitle.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

fn show_about(hwnd: HWND) {
    let bad = crate::state::bad_list();
    let bad_line = if bad.is_empty() {
        "İşləməyən ölkələr: —".to_string()
    } else {
        format!("İşləməyən ölkələr (sonda sınanır): {}", bad.join(", "))
    };
    let text = format!(
        "OpenCode-SparkProxy {} — M2026201206 · M656a2\n\n\
OpenCode-un pulsuz gündəlik limiti dolanda bütün OpenCode pəncərələrini bağlayır, \
SparkProxy VPN-i birbaşa tunnel idarəetmə portu ilə növbəti istifadə olunmamış ölkəyə keçirir, \
OpenCode-u yenidən açır və cari söhbətə «continue» göndərir.\n\n\
İşləməyən ölkələr (qoşulmayan və ya limiti keçməyən) yadda saxlanılır və \
növbəti dəfə ölkə dəyişmə sırasının sonunda sınanır.\n\n\
Bu gün istifadə olunan ölkələr: {}/{}\n\
{}\n\
Log: {}",
        env!("CARGO_PKG_VERSION"),
        crate::state::used_list().len(),
        COUNTRIES.len(),
        bad_line,
        util::log_file().display()
    );
    let wtext = util::wide(&text);
    let wtitle = util::wide("OpenCode — SparkProxy — M2026201206 · M656a2");
    unsafe {
        let _ = MessageBoxW(
            hwnd,
            PCWSTR(wtext.as_ptr()),
            PCWSTR(wtitle.as_ptr()),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
    }
}

unsafe fn show_menu(ctx: &mut TrayCtx) {
    use windows::Win32::UI::WindowsAndMessaging::{MF_ENABLED, MF_GRAYED};
    let snap = ctx.shared.snapshot();
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let Ok(menu) = CreatePopupMenu() else { return };

    // Status block (disabled)
    let oc_line = if snap.oc_running {
        if snap.service_found {
            "OpenCode: işləyir (servis tapıldı)".to_string()
        } else {
            "OpenCode: işləyir (servis gözlənilir…)".to_string()
        }
    } else {
        "OpenCode: bağlıdır".to_string()
    };
    menu_append(menu, MF_STRING | MF_GRAYED, 0, &oc_line);
    let vpn_line = if snap.spark_connected {
        format!("SparkProxy VPN: qoşulu ({})", snap.spark_country)
    } else if !snap.spark_selected.is_empty() {
        format!("SparkProxy VPN: ayrılıb (seçilib: {})", snap.spark_selected)
    } else {
        "SparkProxy VPN: ayrılıb".to_string()
    };
    menu_append(menu, MF_STRING | MF_GRAYED, 0, &vpn_line);
    let state_line = if snap.paused {
        "Vəziyyət: Avtomatika dayandırılıb".to_string()
    } else if let Some(b) = &snap.busy {
        format!("Vəziyyət: {}", b)
    } else if !snap.last_event.is_empty() {
        format!("Vəziyyət: {}", snap.last_event)
    } else {
        "Vəziyyət: —".to_string()
    };
    menu_append(menu, MF_STRING | MF_GRAYED, 0, &state_line);
    menu_separator(menu);

    // Daily used countries submenu
    if let Ok(sub) = CreatePopupMenu() {
        if snap.used.is_empty() {
            menu_append(
                sub,
                MF_STRING | MF_GRAYED,
                0,
                "Hələ heç bir ölkə istifadə olunmayıb",
            );
        } else {
            for code in snap.used.iter() {
                let label = match crate::countries::by_code(code) {
                    Some(c) => format!("{} [{}]", c.name, code),
                    None => code.clone(),
                };
                menu_append(sub, MF_STRING | MF_GRAYED, 0, &label);
            }
        }
        let title = util::wide(&format!(
            "Bu gün istifadə olunan ölkələr ({}/{})",
            snap.used.len(),
            COUNTRIES.len()
        ));
        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(title.as_ptr()));
    }

    // Countries remembered as not working (tried last next time)
    if !snap.bad.is_empty() {
        if let Ok(sub) = CreatePopupMenu() {
            for code in snap.bad.iter() {
                let label = match crate::countries::by_code(code) {
                    Some(c) => format!("{} [{}]", c.name, code),
                    None => code.clone(),
                };
                menu_append(sub, MF_STRING | MF_GRAYED, 0, &label);
            }
            let title = util::wide(&format!(
                "İşləməyən ölkələr — sıranın sonunda ({})",
                snap.bad.len()
            ));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(title.as_ptr()));
        }
    }
    menu_separator(menu);

    menu_append(menu, MF_STRING, ID_WINDOW, "Pəncərəni aç");
    if snap.paused {
        menu_append(menu, MF_STRING, ID_PAUSE, "Avtomatikanı başlat");
    } else {
        menu_append(menu, MF_STRING, ID_PAUSE, "Avtomatikanı dayandır");
    }
    let disc_flags = if snap.spark_connected && !snap.paused {
        MF_STRING | MF_ENABLED
    } else {
        MF_STRING | MF_GRAYED
    };
    menu_append(menu, disc_flags, ID_DISCONNECT, "VPN-i ayır");
    menu_append(menu, MF_STRING, ID_UPDATE, "Yeniləməni yoxla");
    menu_append(menu, MF_STRING, ID_LOG, "Watcher logunu aç");
    menu_append(menu, MF_STRING, ID_ABOUT, "Haqqında");
    menu_separator(menu);
    menu_append(menu, MF_STRING, ID_EXIT, "Çıxış");

    let _ = SetForegroundWindow(ctx.hwnd);
    let flags = TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0;
    let r = TrackPopupMenuEx(menu, flags, pt.x, pt.y, ctx.hwnd, None);
    let _ = PostMessageW(ctx.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    let cmd = r.0 as usize;
    match cmd {
        ID_WINDOW => gui::show(ctx.gui),
        ID_PAUSE => {
            ctx.shared.pause_toggle.store(true, Ordering::SeqCst);
        }
        ID_DISCONNECT => {
            if snap.spark_connected {
                ctx.shared
                    .vpn_manual_disconnect
                    .store(true, Ordering::SeqCst);
                ctx.shared.disconnect_requested.store(true, Ordering::SeqCst);
            }
        }
        ID_UPDATE => {
            ctx.shared.set_update_status("Yeniləmə yoxlanılır…");
            ctx.shared
                .update_check_requested
                .store(true, Ordering::SeqCst);
        }
        ID_LOG => open_log(),
        ID_ABOUT => show_about(ctx.hwnd),
        ID_EXIT => {
            ctx.shared.exit_requested.store(true, Ordering::SeqCst);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = (*cs).lpCreateParams as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayCtx;
    if !ptr.is_null() {
        let ctx = &mut *ptr;
        if msg == WM_TIMER {
            update_tray(ctx, false);
            gui::refresh_window(ctx.gui);
            if ctx.shared.engine_done.load(Ordering::SeqCst) {
                let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        if msg == TRAY_CALLBACK_MSG {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                gui::show(ctx.gui);
            } else if ev == WM_RBUTTONUP {
                show_menu(ctx);
            }
            return LRESULT(0);
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn run_tray(shared: Arc<SharedUi>, show_gui_at_start: bool) -> i32 {
    unsafe {
        let hmodule = GetModuleHandleW(None).unwrap_or_default();
        let hinstance = HINSTANCE(hmodule.0);
        let class_name = util::wide("OCSPTrayWindow");
        let title = util::wide("OpenCode-SparkProxy — M2026201206 · M656a2");
        let icon_idle = load_icon(hinstance, 2);
        let icon_active = load_icon(hinstance, 1);
        let icon_error = load_icon(hinstance, 3);
        let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: icon_idle,
            hCursor: cursor,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIconSm: icon_idle,
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            crate::log::error!("tray pəncərə sinfi qeydiyyatdan keçmədi");
            return 1;
        }
        let mut ctx = Box::new(TrayCtx {
            shared: shared.clone(),
            hwnd: HWND::default(),
            gui: HWND::default(),
            icon_active,
            icon_idle,
            icon_error,
            nid: NOTIFYICONDATAW::default(),
            last_sig: String::new(),
        });
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(&*ctx as *const TrayCtx as *const c_void),
        ) {
            Ok(h) => h,
            Err(e) => {
                crate::log::error!("tray pəncərəsi yaradılmadı: {}", e);
                return 1;
            }
        };
        ctx.hwnd = hwnd;

        // Main GUI window (hidden until requested).
        let mut gui_storage: Option<Box<gui::GuiCtx>> = None;
        let gui_hwnd = gui::create(shared.clone(), hinstance, icon_idle, &mut gui_storage);
        ctx.gui = gui_hwnd;
        if show_gui_at_start && !gui_hwnd.0.is_null() {
            gui::show(gui_hwnd);
        }

        update_tray(&mut ctx, true);
        SetTimer(hwnd, TIMER_ID, 500, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(hwnd, TIMER_ID);
        let nid = ctx.nid;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if !ctx.gui.0.is_null() {
            let _ = DestroyWindow(ctx.gui);
        }
        let _ = DestroyWindow(hwnd);
        // Keep `ctx` and `gui_storage` alive until after the message loop.
        drop(gui_storage);
        drop(ctx);
    }
    0
}
