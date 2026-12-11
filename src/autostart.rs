//! "Start with Windows": HKCU\Software\Microsoft\Windows\CurrentVersion\Run value `ptt-latch`.

use crate::util::wide;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    KEY_SET_VALUE, REG_SZ,
};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "ptt-latch";

fn open() -> Option<HKEY> {
    unsafe {
        let mut k: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), 0, KEY_SET_VALUE | KEY_QUERY_VALUE, &mut k) == 0 {
            Some(k)
        } else {
            None
        }
    }
}

/// True only when the stored command is THIS exe (a value left by an older copy in another folder
/// shows unchecked; ticking it again rewrites it to this exe).
pub fn is_enabled(exe_path: &str) -> bool {
    let Some(k) = open() else { return false };
    let mut buf = [0u16; 600];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegQueryValueExW(k, wide(NAME).as_ptr(), std::ptr::null(), std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut len) };
    unsafe { RegCloseKey(k) };
    if r != 0 {
        return false;
    }
    let stored = crate::util::from_wide(&buf[..(len as usize / 2).min(buf.len())]);
    stored.trim_matches('"').eq_ignore_ascii_case(exe_path)
}

pub fn set(enable: bool, exe_path: &str) -> bool {
    let Some(k) = open() else { return false };
    let ok = unsafe {
        if enable {
            let v = wide(&format!("\"{}\"", exe_path));
            RegSetValueExW(k, wide(NAME).as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32) == 0
        } else {
            RegDeleteValueW(k, wide(NAME).as_ptr()) == 0
        }
    };
    unsafe { RegCloseKey(k) };
    ok
}
