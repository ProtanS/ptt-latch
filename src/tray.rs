//! Tray icon (grey, red and amber dots drawn in code), balloon and context menu.

use crate::icon;
use crate::util::{fill_wide, wide};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 1;
pub const ID_STATUS: u32 = 1;
pub const ID_MUTE: u32 = 2;
pub const ID_SETTINGS: u32 = 3;
pub const ID_RELOAD: u32 = 4;
pub const ID_AUTOSTART: u32 = 5;
pub const ID_QUIT: u32 = 6;

static mut ICONS: [HICON; 3] = [std::ptr::null_mut(); 3];

fn icons() -> &'static mut [HICON; 3] {
    unsafe { &mut *std::ptr::addr_of_mut!(ICONS) }
}

fn make_icon(rgb: (u8, u8, u8)) -> HICON {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16) as usize;
        let px = icon::dot_icon(size, rgb);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(std::ptr::null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, std::ptr::null());
        let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

/// `state`: 0 muted, 1 live, 2 live but Riot is not sending.
fn data(hwnd: HWND, state: usize) -> NOTIFYICONDATAW {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icons()[state];
        fill_wide(&mut nid.szTip, ["ptt-latch: muted", "ptt-latch: MIC LIVE", "ptt-latch: MIC LIVE - NOT SENDING"][state]);
        nid
    }
}

pub fn init(hwnd: HWND) {
    icons()[0] = make_icon((0x8A, 0x8A, 0x8A));
    icons()[1] = make_icon(icon::RED);
    icons()[2] = make_icon(icon::AMBER);
    let nid = data(hwnd, 0);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
}

/// Explorer restarted: add the icon again.
pub fn readd(hwnd: HWND, state: usize) {
    let nid = data(hwnd, state);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
}

pub fn set_state(hwnd: HWND, state: usize) {
    let nid = data(hwnd, state);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

pub fn balloon(hwnd: HWND, state: usize, title: &str, text: &str) {
    let mut nid = data(hwnd, state);
    nid.uFlags |= NIF_INFO;
    fill_wide(&mut nid.szInfoTitle, title);
    fill_wide(&mut nid.szInfo, text);
    nid.dwInfoFlags = NIIF_WARNING;
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

pub fn remove(hwnd: HWND) {
    let nid = data(hwnd, 0);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
        for i in icons().iter_mut() {
            if !i.is_null() {
                DestroyIcon(*i);
                *i = std::ptr::null_mut();
            }
        }
    }
}

/// Modal context menu at the cursor; returns the chosen id (0 = dismissed).
pub fn menu(hwnd: HWND, status: &str, live: bool, autostart: bool) -> u32 {
    unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING | MF_GRAYED, ID_STATUS as usize, wide(status).as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        if live {
            AppendMenuW(m, MF_STRING, ID_MUTE as usize, wide("Mute now").as_ptr());
        }
        AppendMenuW(m, MF_STRING, ID_SETTINGS as usize, wide("Open settings").as_ptr());
        AppendMenuW(m, MF_STRING, ID_RELOAD as usize, wide("Reload settings").as_ptr());
        let fl = if autostart { MF_STRING | MF_CHECKED } else { MF_STRING };
        AppendMenuW(m, fl, ID_AUTOSTART as usize, wide("Start with Windows").as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, ID_QUIT as usize, wide("Quit").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        cmd as u32
    }
}
