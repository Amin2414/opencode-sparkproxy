//! Native Win32 control window (full GUI): live status, daily used / not-working
//! country lists, log tail and buttons (pause/start, disconnect VPN, clear bad
//! countries, open log, check/install update, hide to tray, exit).
//!
//! The window lives on the tray message-loop thread; data comes from the
//! engine's `SharedUi` snapshot (refreshed on the tray timer) and actions are
//! requested through the same atomics the tray menu uses.

use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT, HBRUSH, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowLongPtrW, HICON, HMENU, RegisterClassExW,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
    CREATESTRUCTW, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, SW_SHOWNORMAL,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_NCCREATE, WM_SETFONT, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE, WS_VSCROLL,
};

use crate::countries::{by_code, COUNTRIES};
use crate::engine::SharedUi;
use crate::util;

const CLASS_NAME: &str = "OCSPGuiWindow";
const EM_SETSEL: u32 = 0x00B1;
const EM_SCROLLCARET: u32 = 0x00B7;

const IDC_HEADER: usize = 100;
const IDC_STATE: usize = 101;
const IDC_OC: usize = 102;
const IDC_VPN: usize = 103;
const IDC_LAST: usize = 104;
const IDC_UPDATE: usize = 105;
const IDC_USED_LABEL: usize = 106;
const IDC_USED_EDIT: usize = 107;
const IDC_BAD_LABEL: usize = 108;
const IDC_BAD_EDIT: usize = 109;
const IDC_LOG_LABEL: usize = 110;
const IDC_LOG_EDIT: usize = 111;

const ID_BTN_PAUSE: usize = 201;
const ID_BTN_DISCONNECT: usize = 202;
const ID_BTN_FORGET_BAD: usize = 203;
const ID_BTN_OPEN_LOG: usize = 204;
const ID_BTN_UPDATE: usize = 205;
const ID_BTN_HIDE: usize = 206;
const ID_BTN_EXIT: usize = 207;

pub struct GuiCtx {
    pub shared: Arc<SharedUi>,
    pub hwnd: HWND,
    lbl_state: HWND,
    lbl_oc: HWND,
    lbl_vpn: HWND,
    lbl_last: HWND,
    lbl_update: HWND,
    lbl_used: HWND,
    lbl_bad: HWND,
    edt_used: HWND,
    edt_bad: HWND,
    edt_log: HWND,
    btn_pause: HWND,
    btn_disconnect: HWND,
    last_state: String,
    last_oc: String,
    last_vpn: String,
    last_last: String,
    last_update: String,
    last_used_label: String,
    last_used_list: String,
    last_bad_label: String,
    last_bad_list: String,
    last_log: String,
    last_btn_pause: String,
}

impl GuiCtx {
    fn new(shared: Arc<SharedUi>) -> Self {
        GuiCtx {
            shared,
            hwnd: HWND::default(),
            lbl_state: HWND::default(),
            lbl_oc: HWND::default(),
            lbl_vpn: HWND::default(),
            lbl_last: HWND::default(),
            lbl_update: HWND::default(),
            lbl_used: HWND::default(),
            lbl_bad: HWND::default(),
            edt_used: HWND::default(),
            edt_bad: HWND::default(),
            edt_log: HWND::default(),
            btn_pause: HWND::default(),
            btn_disconnect: HWND::default(),
            last_state: String::new(),
            last_oc: String::new(),
            last_vpn: String::new(),
            last_last: String::new(),
            last_update: String::new(),
            last_used_label: String::new(),
            last_used_list: String::new(),
            last_bad_label: String::new(),
            last_bad_list: String::new(),
            last_log: String::new(),
            last_btn_pause: String::new(),
        }
    }

    unsafe fn make_child(
        &self,
        hinstance: HINSTANCE,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HGDIOBJ,
    ) -> HWND {
        let class_w = util::wide(class);
        let text_w = util::wide(text);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(text_w.as_ptr()),
            WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            self.hwnd,
            HMENU(id as *mut c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        if !hwnd.0.is_null() {
            let _ = SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        }
        hwnd
    }

    unsafe fn create_children(&mut self, hinstance: HINSTANCE) {
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let lbl = WS_CHILD.0 | WS_VISIBLE.0;
        let btn = WS_CHILD.0 | WS_VISIBLE.0 | 0x0001_0000; // WS_TABSTOP + BS_PUSHBUTTON
        let edt = WS_CHILD.0
            | WS_VISIBLE.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32;

        let header = format!(
            "OpenCode-SparkProxy {} — M2026201206 · M656a2",
            crate::VERSION
        );
        self.make_child(hinstance, "STATIC", &header, lbl, 16, 10, 712, 20, IDC_HEADER, font);
        self.lbl_state =
            self.make_child(hinstance, "STATIC", "Vəziyyət: …", lbl, 16, 38, 432, 20, IDC_STATE, font);
        self.lbl_oc =
            self.make_child(hinstance, "STATIC", "OpenCode: …", lbl, 16, 62, 432, 20, IDC_OC, font);
        self.lbl_vpn =
            self.make_child(hinstance, "STATIC", "SparkProxy VPN: …", lbl, 16, 86, 432, 20, IDC_VPN, font);
        self.lbl_last =
            self.make_child(hinstance, "STATIC", "Son hadisə: …", lbl, 16, 110, 432, 20, IDC_LAST, font);
        self.lbl_update = self.make_child(
            hinstance,
            "STATIC",
            "Yeniləmə: yoxlanılmayıb",
            lbl,
            460,
            38,
            268,
            92,
            IDC_UPDATE,
            font,
        );

        self.btn_pause = self.make_child(
            hinstance,
            "BUTTON",
            "Avtomatikanı dayandır",
            btn,
            16,
            142,
            160,
            30,
            ID_BTN_PAUSE,
            font,
        );
        self.btn_disconnect = self.make_child(
            hinstance,
            "BUTTON",
            "VPN-i ayır",
            btn,
            184,
            142,
            150,
            30,
            ID_BTN_DISCONNECT,
            font,
        );
        self.make_child(
            hinstance,
            "BUTTON",
            "İşləməyən ölkələri təmizlə",
            btn,
            342,
            142,
            200,
            30,
            ID_BTN_FORGET_BAD,
            font,
        );
        self.make_child(
            hinstance,
            "BUTTON",
            "Log faylını aç",
            btn,
            550,
            142,
            178,
            30,
            ID_BTN_OPEN_LOG,
            font,
        );
        self.make_child(
            hinstance,
            "BUTTON",
            "Yeniləməni yoxla",
            btn,
            16,
            180,
            200,
            30,
            ID_BTN_UPDATE,
            font,
        );
        self.make_child(
            hinstance,
            "BUTTON",
            "Gizlət",
            btn,
            224,
            180,
            120,
            30,
            ID_BTN_HIDE,
            font,
        );
        self.make_child(
            hinstance,
            "BUTTON",
            "Çıxış",
            btn,
            352,
            180,
            120,
            30,
            ID_BTN_EXIT,
            font,
        );

        self.lbl_used = self.make_child(
            hinstance,
            "STATIC",
            "Bu gün istifadə olunan ölkələr (0/125):",
            lbl,
            16,
            222,
            712,
            18,
            IDC_USED_LABEL,
            font,
        );
        self.edt_used =
            self.make_child(hinstance, "EDIT", "", edt, 16, 242, 712, 52, IDC_USED_EDIT, font);
        self.lbl_bad = self.make_child(
            hinstance,
            "STATIC",
            "İşləməyən ölkələr (sıranın sonunda):",
            lbl,
            16,
            302,
            712,
            18,
            IDC_BAD_LABEL,
            font,
        );
        self.edt_bad =
            self.make_child(hinstance, "EDIT", "", edt, 16, 322, 712, 52, IDC_BAD_EDIT, font);
        self.make_child(
            hinstance,
            "STATIC",
            "Watcher logu (son sətirlər):",
            lbl,
            16,
            382,
            712,
            18,
            IDC_LOG_LABEL,
            font,
        );
        self.edt_log = self.make_child(
            hinstance,
            "EDIT",
            "",
            edt,
            16,
            402,
            712,
            170,
            IDC_LOG_EDIT,
            font,
        );
    }

    fn set_label(hwnd: HWND, last: &mut String, text: &str) {
        if last == text {
            return;
        }
        let w = util::wide(text);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
        }
        *last = text.to_string();
    }

    pub fn refresh(&mut self) {
        if self.hwnd.0.is_null() || self.lbl_state.0.is_null() {
            return;
        }
        let snap = self.shared.snapshot();

        let state = if snap.paused {
            "Avtomatika dayandırılıb".to_string()
        } else if let Some(b) = snap.busy.clone() {
            b
        } else if snap.error {
            format!("Xəta: {}", snap.last_event)
        } else {
            "Aktiv — izlənilir".to_string()
        };
        let oc = if snap.oc_running {
            if snap.service_found {
                "OpenCode: işləyir (servis tapıldı)".to_string()
            } else {
                "OpenCode: işləyir (servis gözlənilir…)".to_string()
            }
        } else {
            "OpenCode: bağlıdır".to_string()
        };
        let vpn = if snap.spark_connected {
            format!(
                "SparkProxy VPN: qoşulu ({})",
                if snap.spark_country.is_empty() {
                    "?"
                } else {
                    &snap.spark_country
                }
            )
        } else if !snap.spark_selected.is_empty() {
            format!("SparkProxy VPN: ayrılıb (seçilib: {})", snap.spark_selected)
        } else {
            "SparkProxy VPN: ayrılıb".to_string()
        };
        let last_event = format!(
            "Son hadisə: {}",
            if snap.last_event.is_empty() {
                "—"
            } else {
                &snap.last_event
            }
        );
        let update = format!(
            "Yeniləmə: {}",
            {
                let u = self.shared.update_status();
                if u.is_empty() {
                    "yoxlanılmayıb".to_string()
                } else {
                    u
                }
            }
        );
        let used_label = format!(
            "Bu gün istifadə olunan ölkələr ({}/{}):",
            snap.used.len(),
            COUNTRIES.len()
        );
        let used_list = if snap.used.is_empty() {
            "—".to_string()
        } else {
            snap.used.join(", ")
        };
        let bad_label = format!(
            "İşləməyən ölkələr (sıranın sonunda, sonda sınanır): {}",
            snap.bad.len()
        );
        let bad_list = if snap.bad.is_empty() {
            "—".to_string()
        } else {
            snap.bad
                .iter()
                .map(|code| match by_code(code) {
                    Some(c) => format!("{} [{}]", c.name, code),
                    None => code.clone(),
                })
                .collect::<Vec<_>>()
                .join("; ")
        };
        let pause_text = if snap.paused {
            "Avtomatikanı başlat"
        } else {
            "Avtomatikanı dayandır"
        };

        Self::set_label(self.lbl_state, &mut self.last_state, &format!("Vəziyyət: {}", state));
        Self::set_label(self.lbl_oc, &mut self.last_oc, &oc);
        Self::set_label(self.lbl_vpn, &mut self.last_vpn, &vpn);
        Self::set_label(self.lbl_last, &mut self.last_last, &last_event);
        Self::set_label(self.lbl_update, &mut self.last_update, &update);
        Self::set_label(self.lbl_used, &mut self.last_used_label, &used_label);
        Self::set_label(self.lbl_bad, &mut self.last_bad_label, &bad_label);
        Self::set_label(self.edt_used, &mut self.last_used_list, &used_list);
        Self::set_label(self.edt_bad, &mut self.last_bad_list, &bad_list);
        Self::set_label(self.btn_pause, &mut self.last_btn_pause, pause_text);

        let log = read_log_tail(16_000);
        if log != self.last_log {
            let w = util::wide(&log);
            unsafe {
                let _ = SetWindowTextW(self.edt_log, PCWSTR(w.as_ptr()));
                let len = log.encode_utf16().count();
                SendMessageW(self.edt_log, EM_SETSEL, WPARAM(len), LPARAM(len as isize));
                SendMessageW(self.edt_log, EM_SCROLLCARET, WPARAM(0), LPARAM(0));
            }
            self.last_log = log;
        }
    }
}

fn read_log_tail(max_bytes: u64) -> String {
    let path = util::log_file();
    let Ok(mut f) = File::open(&path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > max_bytes {
        let _ = f.seek(SeekFrom::Start(len - max_bytes));
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if len > max_bytes {
        if let Some(i) = s.find('\n') {
            s = s[i + 1..].to_string();
        }
    }
    s
}

fn open_log_file(shared: &SharedUi) {
    let path = util::log_file();
    if path.exists() {
        let _ = Command::new("notepad.exe").arg(&path).spawn();
    } else {
        shared.set_event("Log faylı hələ yoxdur", false);
    }
}

unsafe fn handle_command(ctx: &mut GuiCtx, wparam: WPARAM) {
    let id = (wparam.0 & 0xFFFF) as usize;
    match id {
        ID_BTN_PAUSE => {
            ctx.shared.pause_toggle.store(true, Ordering::SeqCst);
        }
        ID_BTN_DISCONNECT => {
            ctx.shared.vpn_manual_disconnect.store(true, Ordering::SeqCst);
            ctx.shared.disconnect_requested.store(true, Ordering::SeqCst);
        }
        ID_BTN_FORGET_BAD => {
            let n = crate::state::clear_bad();
            crate::log::info!("GUI: işləməyən ölkələr təmizləndi ({} ölkə)", n);
            ctx.shared.set_event(
                format!("İşləməyən ölkələr təmizləndi ({} ölkə)", n),
                false,
            );
            ctx.refresh();
        }
        ID_BTN_OPEN_LOG => open_log_file(&ctx.shared),
        ID_BTN_UPDATE => {
            ctx.shared.set_update_status("Yeniləmə yoxlanılır…");
            ctx.shared.update_check_requested.store(true, Ordering::SeqCst);
            ctx.refresh();
        }
        ID_BTN_HIDE => {
            crate::win::hide_window(ctx.hwnd);
        }
        ID_BTN_EXIT => {
            ctx.shared.exit_requested.store(true, Ordering::SeqCst);
            crate::win::hide_window(ctx.hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiCtx;
    if !ptr.is_null() {
        let ctx = &mut *ptr;
        if msg == WM_COMMAND {
            handle_command(ctx, wparam);
            return LRESULT(0);
        }
        if msg == WM_CLOSE {
            crate::win::hide_window(hwnd);
            return LRESULT(0);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Creates the (hidden) GUI window. `storage` keeps the context alive for the
/// lifetime of the tray message loop.
pub fn create(
    shared: Arc<SharedUi>,
    hinstance: HINSTANCE,
    icon: HICON,
    storage: &mut Option<Box<GuiCtx>>,
) -> HWND {
    unsafe {
        let class_name = util::wide(CLASS_NAME);
        let title = util::wide(&format!(
            "OpenCode-SparkProxy {} — M2026201206 · M656a2",
            crate::VERSION
        ));
        let cursor = windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
            HINSTANCE::default(),
            windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
        )
        .unwrap_or_default();
        let wc = windows::Win32::UI::WindowsAndMessaging::WNDCLASSEXW {
            cbSize: std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::WNDCLASSEXW>() as u32,
            style: windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES(0),
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: icon,
            hCursor: cursor,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut c_void),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIconSm: icon,
        };
        let _ = RegisterClassExW(&wc);

        let ctx = Box::new(GuiCtx::new(shared));
        let ptr: *const GuiCtx = &*ctx;
        *storage = Some(ctx);
        let style = WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(style),
            80,
            60,
            760,
            648,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(ptr as *const c_void),
        )
        .unwrap_or_default();
        if hwnd.0.is_null() {
            crate::log::error!("GUI pəncərəsi yaradılmadı");
            return HWND::default();
        }
        if let Some(ctx) = storage.as_mut() {
            ctx.hwnd = hwnd;
            ctx.create_children(hinstance);
            ctx.refresh();
        }
        hwnd
    }
}

/// Shows the GUI window (tray left click / menu).
pub fn show(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    refresh_window(hwnd);
}

/// Refreshes the window if it is currently visible (called from the tray timer).
pub fn refresh_window(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        if !windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiCtx;
        if ptr.is_null() {
            return;
        }
        (*ptr).refresh();
    }
}

