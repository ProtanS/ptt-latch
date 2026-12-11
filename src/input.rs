//! SendInput for the transmit key, the WH_MOUSE_LL hook that owns (swallows) or observes the trigger button, and the
//! WH_KEYBOARD_LL hook that catches the toggle key while League is in front (the game blocks RegisterHotKey).

use crate::keys::{is_extended, Key};
use crate::keys::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use crate::logic::{HookBtn, KeyTrig, Release};
use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicPtr, AtomicU32, Ordering::Relaxed};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

pub const WM_TAP: u32 = WM_APP + 10;
pub const WM_HOLDREL: u32 = WM_APP + 11;
pub const WM_BTN_DOWN: u32 = WM_APP + 12;
/// The keyboard hook caught the toggle key (one post per physical press).
pub const WM_KTOGGLE: u32 = WM_APP + 13;

const LLMHF_INJECTED: u32 = 1;
const LLMHF_LOWER_IL_INJECTED: u32 = 2;

static MAIN: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static BTN: AtomicU32 = AtomicU32::new(0); // 0 off, 1 = X1, 2 = X2
static TAP_MS: AtomicU32 = AtomicU32::new(250);
static SWALLOW: AtomicBool = AtomicBool::new(false);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static KHOOK: AtomicIsize = AtomicIsize::new(0);
/// Toggle key for the keyboard hook: 0 = off.
static TOGGLE_VK: AtomicU32 = AtomicU32::new(0);
static TOGGLE_MODS: AtomicU32 = AtomicU32::new(0);
/// Key we currently hold down: 0 none, 0x10000|vk keyboard, 0x20001 X1, 0x20002 X2.
static HELD: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static HB: Cell<HookBtn> = const { Cell::new(HookBtn::new()) };
    static KT: Cell<KeyTrig> = const { Cell::new(KeyTrig::new()) };
}

pub fn set_main(h: HWND) {
    MAIN.store(h, Relaxed);
}

pub fn set_trigger(btn: Option<Key>, tap_ms: u32) {
    BTN.store(
        match btn {
            Some(Key::X1) => 1,
            Some(Key::X2) => 2,
            _ => 0,
        },
        Relaxed,
    );
    TAP_MS.store(tap_ms, Relaxed);
}

/// The toggle key (modifiers, vk) the keyboard hook catches; None = no keyboard hook.
pub fn set_toggle(t: Option<(u32, u16)>) {
    TOGGLE_MODS.store(t.map_or(0, |t| t.0), Relaxed);
    TOGGLE_VK.store(t.map_or(0, |t| t.1 as u32), Relaxed);
}

/// Is there anything for the hooks to do (a mouse button or a toggle key configured)?
pub fn wanted() -> bool {
    BTN.load(Relaxed) != 0 || TOGGLE_VK.load(Relaxed) != 0
}

/// Own (swallow) the trigger button from the next press on; false = observe only.
pub fn set_swallow(on: bool) {
    SWALLOW.store(on, Relaxed);
}

fn encode(k: Key) -> u32 {
    match k {
        Key::Kb(vk) => 0x10000 | vk as u32,
        Key::X1 => 0x20001,
        Key::X2 => 0x20002,
    }
}

fn decode(v: u32) -> Option<Key> {
    match v {
        0 => None,
        0x20001 => Some(Key::X1),
        0x20002 => Some(Key::X2),
        _ => Some(Key::Kb((v & 0xFFFF) as u16)),
    }
}

pub fn held() -> Option<Key> {
    decode(HELD.load(Relaxed))
}

/// Test hooks: if the file named by PTT_LATCH_TEST_FAIL_UP / _DOWN exists, SendInput "fails" for key-ups /
/// key-downs. That is how the retry paths are exercised without a locked screen or an elevated window.
static FAIL_UP: OnceLock<Option<String>> = OnceLock::new();
static FAIL_DOWN: OnceLock<Option<String>> = OnceLock::new();

pub fn init_test_hooks() {
    let _ = FAIL_UP.set(std::env::var("PTT_LATCH_TEST_FAIL_UP").ok());
    let _ = FAIL_DOWN.set(std::env::var("PTT_LATCH_TEST_FAIL_DOWN").ok());
}

fn forced_failure(down: bool) -> bool {
    let f = if down { FAIL_DOWN.get() } else { FAIL_UP.get() };
    matches!(f, Some(Some(p)) if std::path::Path::new(p).exists())
}

/// True when SendInput accepted the event.
fn inject(key: Key, down: bool) -> bool {
    if forced_failure(down) {
        return false;
    }
    unsafe {
        let inp = match key {
            Key::Kb(vk) => {
                let mut fl = if down { 0 } else { KEYEVENTF_KEYUP };
                if is_extended(vk) {
                    fl |= KEYEVENTF_EXTENDEDKEY;
                }
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT { wVk: vk, wScan: MapVirtualKeyW(vk as u32, 0) as u16, dwFlags: fl, time: 0, dwExtraInfo: 0 },
                    },
                }
            }
            Key::X1 | Key::X2 => INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: if key == Key::X1 { 1 } else { 2 },
                        dwFlags: if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        };
        SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32) == 1
    }
}

/// Press the transmit key. Only counts as held when SendInput accepted it.
pub fn press(key: Key) -> bool {
    if inject(key, true) {
        HELD.store(encode(key), Relaxed);
        true
    } else {
        false
    }
}

/// Press again without changing bookkeeping (after a physical release of a shared button).
pub fn repress(key: Key) -> bool {
    inject(key, true)
}

/// Release whatever we hold. The key stays "held" in our books until SendInput accepts the up, so a dropped
/// up (UAC desktop, Win+L, UIPI) can be retried. Safe from panic hooks (no allocation, no locks).
/// Returns true when nothing is held any more.
pub fn release_held() -> bool {
    let v = HELD.load(Relaxed);
    match decode(v) {
        None => true,
        Some(k) => {
            if inject(k, false) {
                let _ = HELD.compare_exchange(v, 0, Relaxed, Relaxed);
                true
            } else {
                false
            }
        }
    }
}

/// Put a key back into the held books (it still reads down after we released it).
pub fn mark_held(key: Key) {
    HELD.store(encode(key), Relaxed);
}

/// Does Windows still see this mouse button as down? (Used only to decide whether a long hold is real.)
pub fn button_reads_down(key: Key) -> bool {
    let vk = match key {
        Key::X1 => 0x05,
        Key::X2 => 0x06,
        _ => return false,
    };
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

/// Does Windows still see this (keyboard) key as down?
pub fn reads_down(key: Key) -> bool {
    match key {
        Key::Kb(vk) => unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 },
        _ => false,
    }
}

/// Key-up for a key we may have left down in an earlier crashed run (keyboard keys only).
pub fn clear_key(key: Key) -> bool {
    inject(key, false)
}

pub fn installed() -> bool {
    HOOK.load(Relaxed) != 0 || KHOOK.load(Relaxed) != 0
}

/// Forget an open button press (the watchdog gave up waiting for its up).
pub fn forget_press() {
    HB.with(|c| {
        let mut h = c.get();
        h.forget();
        c.set(h);
    });
}

/// A swallowed press is waiting for its up.
pub fn swallow_pending() -> bool {
    HB.with(|c| c.get().swallow_pending())
}

fn mouse_new() -> isize {
    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), GetModuleHandleW(std::ptr::null()), 0) as isize }
}

fn key_new() -> isize {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), GetModuleHandleW(std::ptr::null()), 0) as isize }
}

/// Bring one hook in line with the config. `fresh` = replace a live hook with a new one first (new hook in,
/// then the old one out: no gap). Returns false when a wanted hook could not be installed.
fn sync_one(slot: &AtomicIsize, wanted: bool, fresh: bool, make: fn() -> isize) -> bool {
    let old = slot.load(Relaxed);
    if !wanted {
        if old != 0 {
            slot.store(0, Relaxed);
            unsafe { UnhookWindowsHookEx(old as *mut core::ffi::c_void) };
        }
        return true;
    }
    if old != 0 && !fresh {
        return true;
    }
    let new = make();
    if new == 0 {
        return false;
    }
    slot.store(new, Relaxed);
    if old != 0 {
        unsafe { UnhookWindowsHookEx(old as *mut core::ffi::c_void) };
    }
    true
}

fn sync(fresh: bool) -> bool {
    let m = sync_one(&HOOK, BTN.load(Relaxed) != 0, fresh, mouse_new);
    let k = sync_one(&KHOOK, TOGGLE_VK.load(Relaxed) != 0, fresh, key_new);
    if KHOOK.load(Relaxed) == 0 {
        KT.with(|c| {
            let mut t = c.get();
            t.reset();
            c.set(t);
        });
    }
    m && k
}

/// Install the hooks that are configured and missing.
pub fn install_hook() -> bool {
    sync(false)
}

/// Install fresh hooks, then drop the old ones (no gap). Windows silently removes a low-level hook that
/// ever times out; this makes sure we are not running with a dead one. Also adds a hook that became wanted
/// (settings reloaded) and drops one that no longer is.
pub fn rehook() -> bool {
    if !installed() {
        return false;
    }
    sync(true)
}

pub fn remove_hook() {
    let h = HOOK.swap(0, Relaxed);
    if h != 0 {
        unsafe { UnhookWindowsHookEx(h as *mut core::ffi::c_void) };
    }
    let k = KHOOK.swap(0, Relaxed);
    if k != 0 {
        unsafe { UnhookWindowsHookEx(k as *mut core::ffi::c_void) };
    }
    KT.with(|c| {
        let mut t = c.get();
        t.reset();
        c.set(t);
    });
}

/// Modifier keys down right now, as MOD_* bits.
unsafe fn mods_now() -> u32 {
    let down = |vk: i32| GetAsyncKeyState(vk) as u16 & 0x8000 != 0;
    let mut m = 0;
    if down(0x12) {
        m |= MOD_ALT;
    }
    if down(0x11) {
        m |= MOD_CONTROL;
    }
    if down(0x10) {
        m |= MOD_SHIFT;
    }
    if down(0x5B) || down(0x5C) {
        m |= MOD_WIN;
    }
    m
}

/// Tiny on purpose, and it costs something only per keystroke: one compare of the key code; only the toggle key
/// itself does more. No allocation, no logging, no SendInput (the message loop does the toggle). Events that
/// are injected by other programs (a mouse-software macro, AutoHotkey) count like real ones; our own injected
/// key is never the toggle key (the app refuses that combination).
unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == 0 {
        let s = &*(lp as *const KBDLLHOOKSTRUCT);
        let want = TOGGLE_VK.load(Relaxed);
        if want != 0 && s.vkCode == want {
            let m = wp as u32;
            let down = m == WM_KEYDOWN || m == WM_SYSKEYDOWN;
            if down || m == WM_KEYUP || m == WM_SYSKEYUP {
                let mods_ok = down && mods_now() == TOGGLE_MODS.load(Relaxed);
                let mut t = KT.get();
                let o = t.event(down, mods_ok);
                KT.set(t);
                if o.post {
                    PostMessageW(MAIN.load(Relaxed), WM_KTOGGLE, 0, 0);
                }
                if o.swallow {
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

/// Tiny on purpose: only XBUTTON down/up of the configured button, no allocation, no logging, no SendInput
/// (the message loop does that). Passes everything on except a swallowed press.
unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == 0 {
        let m = wp as u32;
        if m == WM_XBUTTONDOWN || m == WM_XBUTTONUP {
            let s = &*(lp as *const MSLLHOOKSTRUCT);
            if s.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) == 0 {
                let btn = (s.mouseData >> 16) & 0xFFFF;
                let mut h = HB.get();
                let mut swallow = false;
                if m == WM_XBUTTONDOWN {
                    if btn != 0 && btn == BTN.load(Relaxed) {
                        let o = h.down(btn, s.time, SWALLOW.load(Relaxed));
                        if o.post {
                            PostMessageW(MAIN.load(Relaxed), WM_BTN_DOWN, btn as usize, 0);
                        }
                        swallow = o.swallow;
                    }
                } else {
                    let o = h.up(btn, s.time, TAP_MS.load(Relaxed));
                    if let Some((r, sw)) = o.post {
                        let msg = if r == Release::Tap { WM_TAP } else { WM_HOLDREL };
                        PostMessageW(MAIN.load(Relaxed), msg, btn as usize, sw as isize);
                    }
                    swallow = o.swallow;
                }
                HB.set(h);
                if swallow {
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}
