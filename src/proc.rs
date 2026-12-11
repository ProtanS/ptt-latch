//! Process lookups: is League running, whose window is in front, and cheap exit watching.

use crate::league::{file_name, is_league_exe};
use crate::util::from_wide;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// Pids of every running League process (one snapshot; only used at trigger time and as a fallback).
pub fn find_league() -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap as isize == -1 {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            if is_league_exe(&from_wide(&e.szExeFile)) {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

pub fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            None
        } else {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }
}

pub enum Front {
    /// Our own process (tray menu): ignore.
    Own,
    League,
    Other,
}

/// Who owns this window, and for League its exe path (to find the install dir).
pub fn front_info(hwnd: HWND) -> (Front, Option<String>) {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return (Front::Other, None);
        }
        if pid == GetCurrentProcessId() {
            return (Front::Own, None);
        }
        match image_path(pid) {
            Some(p) if is_league_exe(file_name(&p)) => (Front::League, Some(p)),
            _ => (Front::Other, None),
        }
    }
}

/// Handles we can wait on (SYNCHRONIZE) for the given pids.
pub fn open_waiters(pids: &[u32]) -> Vec<HANDLE> {
    pids.iter()
        .take(8)
        .filter_map(|&p| {
            let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, p) };
            if h.is_null() {
                None
            } else {
                Some(h)
            }
        })
        .collect()
}

/// True when every watched process has exited (a zero-timeout wait per handle: no scan).
pub fn all_exited(waiters: &[HANDLE]) -> bool {
    waiters.iter().all(|&h| unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0)
}

pub fn close_all(waiters: &mut Vec<HANDLE>) {
    for h in waiters.drain(..) {
        unsafe { CloseHandle(h) };
    }
}
