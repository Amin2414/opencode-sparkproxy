//! Thin wrappers around the Win32 APIs used by the app: process/window
//! enumeration, TCP listeners, network adapter state and registry helpers.
//! No unsafe code leaks into the other modules.
#![allow(dead_code)]

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND, LPARAM, RECT, TRUE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetExtendedTcpTable, GetIfTable2, MIB_IF_TABLE2, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, GWL_EXSTYLE, GWL_STYLE,
};

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

pub fn set_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
}

// ------------------------------------------------------------------ processes
pub fn list_processes() -> Vec<ProcInfo> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = crate::util::from_wide(&entry.szExeFile);
                out.push(ProcInfo {
                    pid: entry.th32ProcessID,
                    ppid: entry.th32ParentProcessID,
                    name,
                });
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut code: u32 = 0;
                let ok = windows::Win32::System::Threading::GetExitCodeProcess(h, &mut code).is_ok();
                let _ = CloseHandle(h);
                // STILL_ACTIVE = 259
                ok && code == 259
            }
            Err(_) => false,
        }
    }
}

pub fn terminate_pid(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(h) => {
                let r = TerminateProcess(h, 1).is_ok();
                let _ = CloseHandle(h);
                r
            }
            Err(_) => false,
        }
    }
}

pub fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            h,
            windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// PIDs of listening TCP sockets on loopback (or any address), mapped to pid.
pub fn listening_ports_by_pid() -> Vec<(u32, u16)> {
    let mut out = Vec::new();
    let mut size: u32 = 0;
    unsafe {
        let _ = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            2, // AF_INET
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size == 0 {
            return out;
        }
        let mut buf: Vec<u32> = vec![0; (size as usize).div_ceil(4)];
        let rc = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut size,
            false,
            2,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if rc != ERROR_SUCCESS.0 && rc != ERROR_INSUFFICIENT_BUFFER.0 {
            return out;
        }
        let bytes = std::slice::from_raw_parts(buf.as_ptr() as *const u8, size as usize);
        if bytes.len() < 4 {
            return out;
        }
        let count = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        for i in 0..count {
            let off = 4 + i * 24;
            if off + 24 > bytes.len() {
                break;
            }
            let local_addr =
                u32::from_ne_bytes([bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]]);
            let local_port_raw = u16::from_ne_bytes([bytes[off + 8], bytes[off + 9]]);
            let port = u16::from_be(local_port_raw);
            let pid =
                u32::from_ne_bytes([bytes[off + 20], bytes[off + 21], bytes[off + 22], bytes[off + 23]]);
            // 127.0.0.1 in little-endian memory is [127, 0, 0, 1]
            let ip = local_addr.to_ne_bytes();
            if (ip == [127, 0, 0, 1] || ip == [0, 0, 0, 0]) && port != 0 {
                out.push((pid, port));
            }
        }
    }
    out
}

// ------------------------------------------------------------------ adapter
pub fn tunnel_adapter_up() -> bool {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table) != windows::Win32::Foundation::NO_ERROR || table.is_null() {
            return false;
        }
        let t = &*table;
        let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
        let mut up = false;
        for row in rows {
            let alias = crate::util::from_wide_trim(&row.Alias);
            if alias.eq_ignore_ascii_case("sparkproxy") && row.OperStatus == IfOperStatusUp {
                up = true;
                break;
            }
        }
        FreeMibTable(table as *const c_void);
        up
    }
}

// ------------------------------------------------------------------ windows
/// All top-level windows (visible or not) with non-empty title/class.
pub fn list_top_level_windows() -> Vec<HWND> {
    struct Ctx {
        out: Vec<HWND>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        ctx.out.push(hwnd);
        TRUE
    }
    let mut ctx = Ctx { out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

pub fn window_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn window_iconic(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd).as_bool() }
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    (r.left, r.top, r.right, r.bottom)
}

pub fn window_style(hwnd: HWND) -> u32 {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(hwnd, GWL_STYLE) as u32 }
}

pub fn window_exstyle(hwnd: HWND) -> u32 {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

pub fn set_foreground(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }
}

pub fn show_window(hwnd: HWND, cmd: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, cmd);
    }
}

pub fn hide_window(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
        );
    }
}

// ------------------------------------------------------------------ registry (HKCU)
fn open_existing(subkey: &str) -> Option<HKEY> {
    let wsub = crate::util::wide(subkey);
    let mut hkey = HKEY::default();
    unsafe {
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        );
        if rc == ERROR_SUCCESS {
            Some(hkey)
        } else {
            None
        }
    }
}

pub fn reg_delete_value(subkey: &str, name: &str) -> bool {
    let Some(hkey) = open_existing(subkey) else {
        return false;
    };
    let wname = crate::util::wide(name);
    let rc = unsafe { RegDeleteValueW(hkey, PCWSTR(wname.as_ptr())) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    rc == ERROR_SUCCESS
}

pub fn reg_delete_tree(subkey: &str) -> bool {
    let wsub = crate::util::wide(subkey);
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wsub.as_ptr())) };
    rc == ERROR_SUCCESS
}
