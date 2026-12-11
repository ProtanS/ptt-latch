//! The whole app on one thread: window, tray, hotkey, foreground tracking, live/muted state, verify.

use crate::autostart;
use crate::bind::{self, Pick, PickFail, Tier};
use crate::config::{self, Config, Transmit};
use crate::input::{self, WM_BTN_DOWN, WM_HOLDREL, WM_KTOGGLE, WM_TAP};
use crate::keys::{key_name, support, unsuitable, Key, Support};
use crate::lcu::{self, WM_VERIFY};
use crate::league::{self, FALLBACK_DIR};
use crate::log;
use crate::logic::{self, Act, ObserveAct, Release, ReleaseRetry};
use crate::proc::{self, Front};
use crate::sound::{self, Tone};
use crate::tray::{self, WM_TRAY};
use crate::util::{from_wide, wide};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const HOTKEY_ID: i32 = 1;
const MOD_NOREPEAT: u32 = 0x4000;
const T_FG: usize = 1;
const T_VERIFY: usize = 2;
const T_RELEASE: usize = 3;
const T_CONFIRM: usize = 4;
const T_REASSERT: usize = 5;
const T_NAG: usize = 6;
const EVENT_SYSTEM_FOREGROUND: u32 = 3;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WM_POWERBROADCAST: u32 = 0x0218;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;
const PBT_APMSUSPEND: usize = 4;
const PBT_APMRESUMESUSPEND: usize = 7;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;
/// A button press the app owns that never gets its up (hook lost) must not hold the mic open forever.
const PRESS_SOFT: u64 = 60_000;
const PRESS_HARD: u64 = 600_000;

/// What every bind-related error and balloon tells the user to do.
macro_rules! rec {
    () => {
        "In League: Settings > Hotkeys > Communication > Team push-to-talk = End (ptt-latch presses it for you)."
    };
}
const MSG_BIND: &str = concat!("Team push-to-talk is not bound. ", rec!());
const MSG_UNSUPPORTED: &str =
    concat!("ptt-latch can't use that Team push-to-talk bind (a combo, a modifier, Enter, Tab, Esc, Caps Lock or a mouse button 1-3). ", rec!());

struct App {
    hwnd: HWND,
    cfg: Config,
    ini: PathBuf,
    exe: String,
    taskbar_created: u32,
    live: bool,
    unconfirmed: bool,
    held_desc: String,
    winevent: HWINEVENTHOOK,
    league_front: bool,
    waiters: Vec<HANDLE>,
    install_dir: Option<String>,
    /// Transmit key as resolved at the last League focus / settings change (decides swallow vs observe).
    tx_cache: Option<Key>,
    swallow_logged: Option<bool>,
    /// Some(was_live_at_down) while a swallowed press is open.
    pressing: Option<bool>,
    press_started: Option<Instant>,
    hook_remove_pending: bool,
    retry: ReleaseRetry,
    /// What the toggle key hook + hotkey are currently set to (None = never synced).
    toggle_active: Option<Option<(u32, u16)>>,
    pending_mute: Option<(String, bool)>,
    confirm_key: Option<Key>,
    reasserted: bool,
    gen: u32,
    worker: Option<lcu::Worker>,
    bad_checks: u32,
    was_in_progress: bool,
    unverified_logged: bool,
    last_verify: usize,
    hotkey_balloon_done: bool,
    mouse_hint_done: bool,
    printable_warned: bool,
    bad_key_warned: bool,
    unsuitable_warned: bool,
    last_skip: String,
    conflict_warned: bool,
    readonly_warned: bool,
}

static mut APP: Option<App> = None;

/// Everything runs on the main thread (window procedure, WinEvent callback and the mouse hook all
/// dispatch from its one message loop), so this single mutable reference is never used concurrently.
fn app() -> &'static mut App {
    unsafe { (*std::ptr::addr_of_mut!(APP)).as_mut().unwrap() }
}

fn say(msg: &str) -> bool {
    log::write(msg)
}

fn key_desc(k: Key) -> String {
    match k {
        Key::Kb(vk) => format!("vk 0x{:02X}", vk),
        Key::X1 => "Mouse 4 (X1)".into(),
        Key::X2 => "Mouse 5 (X2)".into(),
    }
}

/// 0 muted, 1 live, 2 live but Riot is not sending.
fn tray_state() -> usize {
    let a = app();
    if !a.live {
        0
    } else if a.unconfirmed {
        2
    } else {
        1
    }
}

fn balloon(title: &str, text: &str) {
    let a = app();
    tray::balloon(a.hwnd, tray_state(), title, text);
}

// ---------- config ----------

fn load_config(initial: bool) {
    let a = app();
    let text = match std::fs::read(&a.ini) {
        Ok(b) => config::decode_text(&b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // only a missing file gets the defaults written; any other error leaves the user's file alone
            if std::fs::write(&a.ini, config::DEFAULT_INI).is_ok() {
                say("ini: not found, wrote defaults");
            } else {
                say("ini: not found and the folder is read-only: using built-in defaults");
                if !a.readonly_warned {
                    a.readonly_warned = true;
                    balloon("ptt-latch", "This folder is read-only, so settings and the log can't be saved. Move ptt-latch to a normal folder.");
                }
            }
            config::DEFAULT_INI.to_string()
        }
        Err(e) => {
            say(&format!("ini: cannot read ({}): the file is left untouched", e));
            if !initial {
                return;
            }
            config::DEFAULT_INI.to_string()
        }
    };
    let (new, warns) = config::parse_config(&text);
    for w in &warns {
        say(w);
    }
    let old = a.cfg;
    a.cfg = new;
    if initial || old != new {
        if !initial {
            say("ini: settings reloaded");
        }
        apply_config(initial, old);
    }
}

fn apply_config(initial: bool, old: Config) {
    let a = app();
    let c = a.cfg;
    input::set_trigger(c.mouse, c.tap_ms);
    refresh_tx(); // also syncs the toggle key (hook + RegisterHotKey), unless it would collide with the transmit key
    if !initial && (old.mouse != c.mouse || old.toggle != c.toggle) {
        if !input::wanted() && input::installed() {
            try_remove_hook("mouse_toggle and toggle_key off");
        } else {
            check_foreground(false);
        }
    }
}

/// Point the toggle key hook and the hotkey at the configured key, or at nothing while the configured key is
/// the transmit key (our own key presses would toggle us). Runs whenever the config or the transmit key changes.
fn sync_toggle() {
    let a = app();
    let conflict = a.tx_cache.is_some_and(toggle_conflict);
    let eff = if conflict { None } else { a.cfg.toggle };
    if a.toggle_active == Some(eff) {
        return;
    }
    if conflict {
        if let Some(k) = a.tx_cache {
            refuse_conflict(k);
        }
    }
    a.toggle_active = Some(eff);
    input::set_toggle(eff);
    register_hotkey(eff);
}

fn register_hotkey(toggle: Option<(u32, u16)>) {
    let a = app();
    unsafe {
        UnregisterHotKey(a.hwnd, HOTKEY_ID);
        if let Some((mods, vk)) = toggle {
            if RegisterHotKey(a.hwnd, HOTKEY_ID, mods | MOD_NOREPEAT, vk as u32) == 0 {
                let e = GetLastError();
                say(&format!("toggle_key: RegisterHotKey failed (error {}): key is taken by another program", e));
                if !a.hotkey_balloon_done {
                    a.hotkey_balloon_done = true;
                    balloon("ptt-latch", "The toggle key is already used by another program. Pick another toggle_key in the settings.");
                }
            } else {
                say(&format!("toggle_key: registered (mods {}, vk 0x{:02X})", mods, vk));
            }
        }
    }
}

// ---------- League lookups ----------

fn read_input_ini(dir: &str) -> Option<String> {
    std::fs::read(format!("{}\\Config\\input.ini", dir)).ok().map(|b| config::decode_text(&b))
}

fn read_text(path: &str) -> Option<String> {
    std::fs::read(path).ok().map(|b| config::decode_text(&b))
}

/// Where League may live: the running process's dir, the default dir, then what Riot's own files say
/// (RiotClientInstalls.json, the product settings yaml), for installs off C:\.
fn candidate_dirs(primary: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut add = |d: String| {
        if !d.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(&d)) {
            v.push(d);
        }
    };
    if let Some(p) = primary {
        add(p.to_string());
    }
    add(FALLBACK_DIR.to_string());
    let pd = std::env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".into());
    if let Some(t) = read_text(&format!("{}\\Riot Games\\RiotClientInstalls.json", pd)) {
        for d in league::dirs_from_installs_json(&t) {
            add(d);
        }
    }
    let y = format!("{}\\Riot Games\\Metadata\\league_of_legends.live\\league_of_legends.live.product_settings.yaml", pd);
    if let Some(d) = read_text(&y).and_then(|t| league::dir_from_product_yaml(&t)) {
        add(d);
    }
    v
}

/// One League dir: None = no input.ini there. Err = message for the log, message for the balloon.
fn resolve_in(d: &str) -> Option<Result<Pick, (String, String)>> {
    let text = read_input_ini(d)?;
    let Some(val) = bind::ptt_from_input_ini(&text) else {
        return Some(Err((format!("transmit auto: evtPushToTalkTeam not found in [GameEvents] of {}\\Config\\input.ini", d), MSG_BIND.into())));
    };
    let binds = bind::parse_binds(&val);
    Some(match bind::pick_auto(&binds) {
        Ok(p) => Ok(p),
        Err((why, skipped)) => {
            let names = names_of(&skipped);
            let (log, balloon) = match why {
                PickFail::Unbound => (format!("transmit auto: no Team push-to-talk bind in '{}'", val), MSG_BIND.to_string()),
                PickFail::Unsupported => (format!("transmit auto: no usable single-key bind in '{}'", val), MSG_UNSUPPORTED.to_string()),
                PickFail::KnownBad => (
                    format!("transmit auto: only keys Riot ignores when a program presses them ({}) in '{}'", names, val),
                    format!("Riot ignores {} when a program presses it. {}", names, rec!()),
                ),
            };
            Err((log, balloon))
        }
    })
}

/// The running League's dir, then the default dir; only when neither has an input.ini are Riot's own
/// install lists (RiotClientInstalls.json, the product yaml) read.
fn resolve_auto(primary: Option<&str>) -> Result<Pick, (String, String)> {
    let mut tried: Vec<String> = Vec::new();
    for d in primary.into_iter().chain(std::iter::once(FALLBACK_DIR)) {
        if tried.iter().any(|t| t.eq_ignore_ascii_case(d)) {
            continue;
        }
        tried.push(d.to_string());
        if let Some(r) = resolve_in(d) {
            return r;
        }
    }
    for d in candidate_dirs(primary) {
        if tried.iter().any(|t| t.eq_ignore_ascii_case(&d)) {
            continue;
        }
        tried.push(d.clone());
        if let Some(r) = resolve_in(&d) {
            return r;
        }
    }
    Err((
        format!("transmit auto: cannot read Config\\input.ini (tried {})", tried.join("; ")),
        "Could not find League's input.ini. Set transmit_key in the ptt-latch settings.".into(),
    ))
}

fn names_of(keys: &[Key]) -> String {
    keys.iter().map(|k| key_name(*k)).collect::<Vec<_>>().join(", ")
}

fn resolve_transmit(primary: Option<&str>) -> Result<Key, (String, String)> {
    let a = app();
    if let Transmit::Fixed(k) = a.cfg.transmit {
        if support(k) == Support::Fails && !a.bad_key_warned {
            a.bad_key_warned = true;
            say(&format!("transmit_key {} is known not to work: Riot ignores it when a program presses it (obeying the setting anyway)", key_name(k)));
            balloon("ptt-latch", concat!("Riot ignores that transmit_key when a program presses it, so you may not be heard. ", rec!()));
        }
        if unsuitable(k) && !a.unsuitable_warned {
            a.unsuitable_warned = true;
            say(&format!("transmit_key {} is a modifier / Enter / Tab / Esc / Caps Lock: holding it changes what other keys do (obeying the setting anyway)", key_name(k)));
            balloon("ptt-latch", concat!("That transmit_key is a modifier or a key like Enter, Tab or Esc; holding it down will disturb your game. ", rec!()));
        }
        return Ok(k);
    }
    let p = resolve_auto(primary)?;
    if !p.skipped.is_empty() {
        let names = names_of(&p.skipped);
        if a.last_skip != names {
            say(&format!("transmit auto: skipping {} (Riot ignores it when a program presses it)", names));
            a.last_skip = names;
        }
    }
    match p.tier {
        Tier::Good => {}
        Tier::Typing if !a.printable_warned => {
            a.printable_warned = true;
            say(&format!("transmit auto picked a typing key ({}): it will type into chat while you talk; {}", key_name(p.key), rec!()));
            balloon("ptt-latch", concat!("Your Team push-to-talk is a typing key, so it types while you talk. ", rec!()));
        }
        Tier::Mouse if !a.mouse_hint_done => {
            a.mouse_hint_done = true;
            say(&format!("transmit auto picked a mouse button ({}): its injected release goes to the window under the cursor (a browser would go Back); {}", key_name(p.key), rec!()));
            balloon("ptt-latch", concat!("Your Team push-to-talk is a mouse button, and its release is also sent to the window under the cursor. ", rec!()));
        }
        Tier::Untested if !a.bad_key_warned => {
            a.bad_key_warned = true;
            say(&format!("transmit auto picked {}, which has not been tested with Riot's voice; if you are not heard, {}", key_name(p.key), rec!()));
        }
        _ => {}
    }
    Ok(p.key)
}

/// A toggle key on the transmit key (with any modifiers) could toggle itself through our own key presses.
fn toggle_conflict(k: Key) -> bool {
    matches!((app().cfg.toggle, k), (Some((_, vk)), Key::Kb(v)) if vk == v)
}

fn refuse_conflict(k: Key) -> bool {
    if !toggle_conflict(k) {
        return false;
    }
    let a = app();
    say(&format!("refused: the transmit key ({}) is also the toggle_key; choose another toggle_key or transmit_key", key_desc(k)));
    if !a.conflict_warned {
        a.conflict_warned = true;
        balloon("ptt-latch", "The toggle key and the transmit key are the same key. Change toggle_key or transmit_key in the settings.");
    }
    error_tone();
    true
}

/// Re-resolve the transmit key (League came to the front, settings changed) and decide whether the mouse
/// button is owned (swallowed) or only observed.
fn refresh_tx() {
    let a = app();
    let k = resolve_transmit(a.install_dir.as_deref()).ok();
    a.tx_cache = k;
    let swallow = match (a.cfg.mouse, k) {
        (Some(btn), Some(k)) => k != btn && !toggle_conflict(k),
        _ => false,
    };
    input::set_swallow(swallow);
    sync_toggle();
    if a.swallow_logged != Some(swallow) && a.cfg.mouse.is_some() {
        a.swallow_logged = Some(swallow);
        say(&match (swallow, k) {
            (true, Some(k)) => format!("mouse trigger: owning the button (swallowed), transmit key {}", key_desc(k)),
            (false, Some(k)) => format!("mouse trigger: observe-only (transmit key {} cannot be separated from the button)", key_desc(k)),
            _ => "mouse trigger: observe-only (no transmit key resolved)".to_string(),
        });
    }
}

// ---------- key release robustness ----------

/// Release the held transmit key and confirm it. On a refused key-up the key stays "held" and we retry
/// on a timer, on session unlock and on resume.
fn do_release() -> bool {
    let a = app();
    let k = input::held();
    if input::release_held() {
        a.retry.released();
        unsafe { KillTimer(a.hwnd, T_RELEASE) };
        if let Some(k) = k {
            // async key state lags the injection: look ~150 ms later, never right away
            a.confirm_key = Some(k);
            unsafe { SetTimer(a.hwnd, T_CONFIRM, 150, None) };
        }
        true
    } else {
        if !a.retry.due() {
            say("key-up REFUSED by Windows (locked screen / UAC / elevated window): key stays held, retrying");
        }
        a.retry.refused();
        unsafe { SetTimer(a.hwnd, T_RELEASE, 1000, None) };
        false
    }
}

/// After a release, if the key still reads down send the up again.
/// The transmit key was pressed on purpose: an old refused key-up must not be retried any more (a late tick
/// would lift the key while we are live).
fn pressed_ok() {
    let a = app();
    a.retry.pressed();
    a.pending_mute = None;
    unsafe { KillTimer(a.hwnd, T_RELEASE) };
}

/// A new press (go-live, swallowed button down) cancels the pending check; `true` when one was pending, i.e. a
/// key-up of ours may still be in flight right before this press.
fn cancel_confirm() -> bool {
    let a = app();
    let was = a.confirm_key.take().is_some();
    unsafe { KillTimer(a.hwnd, T_CONFIRM) };
    was
}

/// After a press that follows a release this closely, send the down again once the up has surely landed.
fn arm_reassert() {
    unsafe { SetTimer(app().hwnd, T_REASSERT, 120, None) };
}

fn reassert_held() {
    unsafe { KillTimer(app().hwnd, T_REASSERT) };
    if let Some(k) = input::held() {
        input::repress(k);
        say("press right after a release: key-down sent again (in case the earlier up landed late)");
    }
}

fn confirm_released() {
    let a = app();
    if let Some(k) = a.confirm_key {
        if logic::confirm_needed(a.live, a.pressing.is_some(), input::held(), Some(k), input::reads_down(k)) {
            say("transmit key still reads down after release: re-sending the key-up");
            if !input::clear_key(k) {
                input::mark_held(k);
                a.retry.refused();
                unsafe { SetTimer(a.hwnd, T_RELEASE, 1000, None) };
            }
        }
    }
}

fn retry_release(why: &str) {
    let a = app();
    if a.retry.due() {
        if why != "timer" {
            say(&format!("retrying the key-up ({})", why));
        }
        if do_release() {
            if let Some((w, t)) = a.pending_mute.take() {
                finish_mute(&w, t);
            }
        }
    }
}

// ---------- live / muted ----------

fn toggle(src: &str) {
    say(&format!("toggle key ({})", src));
    if app().live {
        go_muted("toggle", true);
    } else {
        go_live(false);
    }
}

fn error_tone() {
    if app().cfg.tones {
        say("tone: error");
        sound::play(Tone::Error);
    }
}

/// Go live. `already_down`: the transmit key is already held (a swallowed press that turned out to be a tap).
fn go_live(already_down: bool) {
    let a = app();
    let fail = |msg: &str| {
        say(msg);
        error_tone();
        if already_down {
            do_release();
        }
    };
    let pids = proc::find_league();
    if pids.is_empty() {
        fail("toggle ignored: no League process is running (stays muted)");
        return;
    }
    let path = pids.iter().find_map(|&p| proc::image_path(p));
    let dir = path.as_deref().and_then(league::install_dir_from_image);
    let key = if already_down {
        match input::held() {
            Some(k) => k,
            None => return,
        }
    } else {
        // the key resolved when League came to the front: no file reads on the toggle path
        match a.tx_cache.map(Ok).unwrap_or_else(|| resolve_transmit(dir.as_deref().or(a.install_dir.as_deref()))) {
            Ok(k) => {
                a.tx_cache = Some(k);
                k
            }
            Err((l, b)) => {
                say(&format!("toggle refused: {}", l));
                error_tone();
                balloon("ptt-latch", &b);
                return;
            }
        }
    };
    if refuse_conflict(key) {
        if already_down {
            do_release();
        }
        return;
    }
    let stale_up = cancel_confirm();
    if !already_down && !input::press(key) {
        fail("toggle refused: Windows would not accept the key-down (stays muted)");
        return;
    }
    pressed_ok();
    if stale_up {
        arm_reassert();
    }
    a.live = true;
    a.unconfirmed = false;
    a.bad_checks = 0;
    a.reasserted = false;
    a.was_in_progress = false;
    a.unverified_logged = false;
    a.last_verify = usize::MAX;
    a.gen = a.gen.wrapping_add(1);
    a.install_dir = dir.or(a.install_dir.take());
    a.held_desc = key_desc(key);
    proc::close_all(&mut a.waiters);
    a.waiters = proc::open_waiters(&pids);
    say(&format!("LIVE: holding {} (install dir {})", a.held_desc, a.install_dir.as_deref().unwrap_or("unknown")));
    if matches!(key, Key::X1 | Key::X2) && !a.mouse_hint_done {
        a.mouse_hint_done = true;
        say(concat!("hint: a mouse transmit key sends its injected release to the window under the cursor (a browser would go Back). ", rec!()));
    }
    tray::set_state(a.hwnd, 1);
    if a.cfg.tones {
        say("tone: live");
        sound::play(Tone::Unmute);
    }
    a.worker = if a.cfg.verify { lcu::Worker::start(a.hwnd) } else { None };
    unsafe { SetTimer(a.hwnd, T_VERIFY, 400, None) };
}

fn go_muted(why: &str, tone: bool) {
    let a = app();
    if !a.live {
        return;
    }
    if !do_release() {
        // the key is still down: stay visibly live (red tray) and keep retrying
        a.pending_mute = Some((why.to_string(), tone));
        say(&format!("mute requested ({}) but the key-up was refused: staying live (red) until it goes through", why));
        error_tone();
        return;
    }
    finish_mute(why, tone);
}

fn finish_mute(why: &str, tone: bool) {
    let a = app();
    a.pending_mute = None;
    a.live = false;
    a.unconfirmed = false;
    unsafe { KillTimer(a.hwnd, T_VERIFY) };
    a.worker = None; // ends the worker thread and closes its WinHTTP session
    proc::close_all(&mut a.waiters);
    unsafe { KillTimer(a.hwnd, T_NAG) };
    tray::set_state(a.hwnd, 0);
    if tone && a.cfg.tones {
        say("tone: muted");
        sound::play(Tone::Mute);
    }
    say(&format!("MUTED: {}", why));
    trim_memory();
}

/// Idle means small: hand the pages used by TLS and the verify thread back to Windows.
fn trim_memory() {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

fn verify_tick() {
    let a = app();
    if !a.live {
        return;
    }
    // first fire is the 400 ms one; from here on every 3 s
    unsafe { SetTimer(a.hwnd, T_VERIFY, 3000, None) };
    let gone = if a.waiters.is_empty() { proc::find_league().is_empty() } else { proc::all_exited(&a.waiters) };
    if gone {
        go_muted("auto-mute: League process exited", true);
        return;
    }
    if a.cfg.verify {
        if a.worker.is_none() {
            a.worker = lcu::Worker::start(a.hwnd);
        }
        let dir = a.install_dir.clone().unwrap_or_else(|| FALLBACK_DIR.to_string());
        if let Some(w) = &a.worker {
            w.check(format!("{}\\lockfile", dir), a.gen);
        }
    }
}

fn on_verify(w: usize) {
    let a = app();
    let r = lcu::unpack(w);
    if r.gen != a.gen || !a.live || !a.cfg.verify {
        return;
    }
    if !r.reachable {
        if !a.unverified_logged {
            a.unverified_logged = true;
            say("verify: League client API unreachable (lockfile or connection): unverified, staying red");
        }
        return;
    }
    a.unverified_logged = false;
    if a.last_verify != w & 0xFFFF_FFFF {
        a.last_verify = w & 0xFFFF_FFFF;
        say(&format!(
            "verify: game in progress {:?}, session status {}, isTransmitEnabled {:?}",
            r.phase_in_progress, r.status, r.transmit
        ));
    }
    match r.phase_in_progress {
        Some(true) => {
            a.was_in_progress = true;
            if r.status == 200 && r.transmit == Some(true) {
                a.bad_checks = 0;
                a.reasserted = false;
                if a.unconfirmed {
                    a.unconfirmed = false;
                    unsafe { KillTimer(a.hwnd, T_NAG) };
                    tray::set_state(a.hwnd, 1);
                    say("verify: Riot is transmitting again (red)");
                }
            } else {
                if !a.reasserted && !a.unconfirmed {
                    // self-heal once before turning amber: a key-up of ours may have landed after the down
                    if let Some(k) = input::held() {
                        a.reasserted = true;
                        input::repress(k);
                        say("verify: not sending while live in a game: key-down re-asserted");
                        return;
                    }
                }
                a.bad_checks += 1;
                if a.bad_checks >= 2 && !a.unconfirmed {
                    a.unconfirmed = true;
                    tray::set_state(a.hwnd, 2);
                    // tone now (when tones are on), then every 10 s while it lasts
                    error_tone();
                    if a.cfg.tones {
                        unsafe { SetTimer(a.hwnd, T_NAG, 10_000, None) };
                    }
                    say(&format!("verify: key held but Riot is not sending (session status {}, isTransmitEnabled {:?}): amber", r.status, r.transmit));
                }
            }
        }
        other => {
            // Outside a game the session reports isTransmitEnabled true with nobody to hear you: not evidence.
            a.bad_checks = 0;
            if a.unconfirmed {
                a.unconfirmed = false;
                unsafe { KillTimer(a.hwnd, T_NAG) };
                tray::set_state(a.hwnd, 1);
                say("verify: not in a game: red, unverified");
            }
            if other == Some(false) && a.was_in_progress {
                go_muted("auto-mute: game phase left InProgress", true);
            }
        }
    }
}

// ---------- the mouse button (swallow mode) ----------

fn on_btn_down() {
    let a = app();
    let (act, pressing) = logic::down_act(a.live, a.pressing);
    a.pressing = pressing;
    if act == Act::Press && cancel_confirm() {
        arm_reassert();
    }
    if pressing.is_some() {
        a.press_started = Some(Instant::now());
    }
    if act == Act::Press {
        let ok = match a.tx_cache {
            Some(k) if !toggle_conflict(k) => input::press(k),
            _ => false,
        };
        if ok {
            pressed_ok();
        } else {
            a.pressing = None;
            say("button down: could not press the transmit key");
            error_tone();
        }
    }
}

fn on_btn_up(r: Release) {
    let a = app();
    let act = logic::up_act(a.pressing.take(), r, a.live);
    a.press_started = None;
    match act {
        Act::None | Act::Press => {}
        Act::Release => {
            do_release();
        }
        Act::Promote => go_live(true),
        Act::Mute => go_muted("tap", true),
    }
    if a.hook_remove_pending && !a.league_front && !input::swallow_pending() {
        try_remove_hook("swallowed press finished");
    }
}

fn on_observed_up(r: Release, btn: usize) {
    let a = app();
    let shared_live = a.live && matches!((input::held(), btn), (Some(Key::X1), 1) | (Some(Key::X2), 2));
    match logic::observe_up(r, shared_live) {
        ObserveAct::None => {}
        ObserveAct::Toggle => {
            say("mouse tap (observed)");
            toggle("mouse");
        }
        ObserveAct::Repress => {
            // the physical release of the shared button dropped the key state: press it again, still live
            if let Some(k) = input::held() {
                input::repress(k);
                say("hold released on the shared button: key re-pressed (still live)");
            }
        }
    }
}

// ---------- foreground tracking + mouse hook ----------

/// Remove the hook unless a swallowed press still needs its up (then wait for it).
fn try_remove_hook(why: &str) {
    let a = app();
    if input::swallow_pending() {
        if !a.hook_remove_pending {
            say(&format!("hooks kept until the held button is released ({})", why));
        }
        a.hook_remove_pending = true;
        return;
    }
    a.hook_remove_pending = false;
    input::remove_hook();
    unsafe { KillTimer(a.hwnd, T_FG) };
    say(&format!("hooks removed ({})", why));
}

fn on_foreground(hwnd: HWND, from_tick: bool) {
    let a = app();
    if hwnd.is_null() {
        return;
    }
    let (front, path) = proc::front_info(hwnd);
    match front {
        Front::Own => {}
        Front::League => {
            a.league_front = true;
            a.hook_remove_pending = false;
            if let Some(d) = path.as_deref().and_then(league::install_dir_from_image) {
                a.install_dir = Some(d);
            }
            if !from_tick {
                refresh_tx();
            }
            if input::wanted() {
                if !input::installed() {
                    let ok = input::install_hook();
                    // the 2 s tick runs while any hook exists (a half-installed set is retried by it)
                    if input::installed() {
                        unsafe { SetTimer(a.hwnd, T_FG, 2000, None) };
                    }
                    say(if ok { "League in front: hooks installed (mouse button, toggle key)" } else { "League in front: SetWindowsHookEx failed (a hook is missing)" });
                } else if !input::rehook() {
                    say("hooks: re-install failed");
                }
            }
        }
        Front::Other => {
            a.league_front = false;
            if input::installed() {
                try_remove_hook("League not in front");
            }
        }
    }
}

fn check_foreground(from_tick: bool) {
    let fg = unsafe { GetForegroundWindow() };
    on_foreground(fg, from_tick);
}

fn fg_tick() {
    let a = app();
    check_foreground(true);
    if a.hook_remove_pending && !a.league_front && !input::swallow_pending() {
        try_remove_hook("swallowed press finished");
    }
    if let (Some(false), Some(t)) = (a.pressing, a.press_started) {
        let down = a.cfg.mouse.is_some_and(input::button_reads_down);
        if logic::press_expired(t.elapsed().as_millis() as u64, PRESS_SOFT, PRESS_HARD, down) {
            say("press watchdog: no button-up seen, releasing the transmit key");
            a.pressing = None;
            a.press_started = None;
            input::forget_press(); // the hook must not keep waiting for that up either
            do_release();
        }
    }
}

unsafe extern "system" fn winevent_proc(_h: HWINEVENTHOOK, _ev: u32, hwnd: HWND, _o: i32, _c: i32, _t: u32, _ms: u32) {
    on_foreground(hwnd, false);
}

// ---------- tray menu ----------

fn show_menu() {
    load_config(false); // re-read the ini whenever the menu opens
    let a = app();
    let status = if !a.live {
        "ptt-latch: muted".to_string()
    } else if a.unconfirmed {
        "MIC LIVE - not sending".to_string()
    } else {
        format!("MIC LIVE ({})", a.held_desc)
    };
    let exe = a.exe.clone();
    let cmd = tray::menu(a.hwnd, &status, a.live, autostart::is_enabled(&exe));
    match cmd {
        tray::ID_MUTE => go_muted("tray: Mute now", true),
        tray::ID_SETTINGS => open_settings(),
        tray::ID_RELOAD => load_config(false),
        tray::ID_AUTOSTART => {
            let want = !autostart::is_enabled(&exe);
            let ok = autostart::set(want, &exe);
            say(&format!("start with Windows: {} ({})", if want { "on" } else { "off" }, if ok { "ok" } else { "FAILED" }));
        }
        tray::ID_QUIT => quit(2000),
        _ => {}
    }
}

fn open_settings() {
    let a = app();
    unsafe {
        let ini = wide(&a.ini.to_string_lossy());
        let r = ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), ini.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
        if (r as isize) <= 32 {
            ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide("notepad.exe").as_ptr(), ini.as_ptr(), std::ptr::null(), SW_SHOWNORMAL);
        }
    }
}

/// Release the transmit key, retrying for up to `max_ms` (SendInput can refuse for a moment: UAC, lock screen).
/// Returns false when it stayed down.
fn release_blocking(max_ms: u64) -> bool {
    let mut waited = 0;
    loop {
        if input::release_held() {
            return true;
        }
        if waited >= max_ms {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
        waited += 100;
    }
}

fn quit(max_ms: u64) {
    let a = app();
    go_muted("quit", false);
    if !release_blocking(max_ms) {
        say("QUIT: the transmit key could not be released (Windows refused the key-up): it may stay down until ptt-latch is started again or you tap it");
    }
    input::remove_hook();
    unsafe {
        UnhookWinEvent(a.winevent);
        UnregisterHotKey(a.hwnd, HOTKEY_ID);
        WTSUnRegisterSessionNotification(a.hwnd);
    }
    tray::remove(a.hwnd);
    say("quit");
    unsafe { DestroyWindow(a.hwnd) };
}

// ---------- window procedure + entry ----------

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => toggle("hotkey"),
        WM_KTOGGLE => toggle("hook"),
        WM_BTN_DOWN => on_btn_down(),
        WM_TAP => {
            if lp == 1 {
                on_btn_up(Release::Tap);
            } else {
                on_observed_up(Release::Tap, wp);
            }
        }
        WM_HOLDREL => {
            if lp == 1 {
                on_btn_up(Release::Hold);
            } else {
                on_observed_up(Release::Hold, wp);
            }
        }
        WM_VERIFY => on_verify(wp),
        WM_TIMER => match wp {
            T_FG => fg_tick(),
            T_VERIFY => verify_tick(),
            T_RELEASE => retry_release("timer"),
            T_CONFIRM => {
                KillTimer(hwnd, T_CONFIRM);
                confirm_released();
                app().confirm_key = None;
            }
            T_REASSERT => reassert_held(),
            T_NAG => {
                if app().live && app().unconfirmed {
                    error_tone();
                } else {
                    KillTimer(hwnd, T_NAG);
                }
            }
            _ => {}
        },
        WM_TRAY => {
            let ev = (lp as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                show_menu();
            }
        }
        WM_WTSSESSION_CHANGE => match wp {
            WTS_SESSION_LOCK => {
                go_muted("session locked", false);
                if input::held().is_some() && !app().live {
                    // a muted push-to-talk hold: its button-up will never reach us on the lock screen
                    app().pressing = None;
                    input::forget_press();
                    do_release();
                }
            }
            WTS_SESSION_UNLOCK => retry_release("session unlocked"),
            _ => {}
        },
        WM_POWERBROADCAST => {
            match wp {
                PBT_APMSUSPEND => {
                    go_muted("suspend", false);
                    if input::held().is_some() {
                        do_release();
                    }
                }
                PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => retry_release("resume"),
                _ => {}
            }
            return 1;
        }
        WM_ENDSESSION => {
            if wp != 0 {
                say("session ending: releasing the key and exiting");
                quit(1000);
            }
        }
        WM_CLOSE => quit(2000),
        WM_DESTROY => PostQuitMessage(0),
        _ => {
            // messages sent during CreateWindowExW arrive before APP exists
            let a = (*std::ptr::addr_of_mut!(APP)).as_mut();
            match a {
                Some(a) if msg != 0 && msg == a.taskbar_created => tray::readd(hwnd, tray_state()),
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }
    0
}

unsafe extern "system" fn exception_filter(_p: *const EXCEPTION_POINTERS) -> i32 {
    input::release_held();
    log::write("CRASH: unhandled exception, transmit key released");
    1 // EXCEPTION_EXECUTE_HANDLER
}

unsafe extern "system" fn ctrl_handler(_t: u32) -> i32 {
    input::release_held();
    0
}

fn exe_path() -> String {
    let mut buf = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    from_wide(&buf[..n])
}

pub fn run() {
    unsafe {
        // PTT_LATCH_INSTANCE is a test hook: a different name lets a test copy run beside the real one
        let inst = std::env::var("PTT_LATCH_INSTANCE").map(|s| format!("-{}", s)).unwrap_or_default();
        let m = CreateMutexW(std::ptr::null(), 0, wide(&format!("Local\\ptt-latch{}", inst)).as_ptr());
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            if !m.is_null() {
                CloseHandle(m);
            }
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let exe = exe_path();
    let dir = PathBuf::from(&exe).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    log::init(dir.join("ptt-latch.log"));
    league::init_from_env();
    input::init_test_hooks();
    std::panic::set_hook(Box::new(|info| {
        input::release_held();
        log::write(&format!("PANIC: {}", info));
    }));
    unsafe {
        SetUnhandledExceptionFilter(Some(exception_filter));
        SetConsoleCtrlHandler(Some(ctrl_handler), 1);
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("PttLatchMain");
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = cls.as_ptr();
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), wide("ptt-latch").as_ptr(), WS_POPUP, 0, 0, 0, 0,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );
        APP = Some(App {
            hwnd,
            cfg: Config::default(),
            ini: dir.join("ptt-latch.ini"),
            exe: exe.clone(),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            live: false,
            unconfirmed: false,
            held_desc: String::new(),
            winevent: std::ptr::null_mut(),
            league_front: false,
            waiters: Vec::new(),
            install_dir: None,
            tx_cache: None,
            swallow_logged: None,
            pressing: None,
            press_started: None,
            hook_remove_pending: false,
            retry: ReleaseRetry::new(),
            toggle_active: None,
            pending_mute: None,
            confirm_key: None,
            reasserted: false,
            gen: 0,
            worker: None,
            bad_checks: 0,
            was_in_progress: false,
            unverified_logged: false,
            last_verify: usize::MAX,
            hotkey_balloon_done: false,
            mouse_hint_done: false,
            printable_warned: false,
            bad_key_warned: false,
            unsuitable_warned: false,
            last_skip: String::new(),
            conflict_warned: false,
            readonly_warned: false,
        });
        input::set_main(hwnd);
        tray::init(hwnd);
        WTSRegisterSessionNotification(hwnd, 0); // NOTIFY_FOR_THIS_SESSION: lock/unlock events
        let a = app();
        if !say(&format!("start: ptt-latch {} ({})", env!("CARGO_PKG_VERSION"), exe)) && !a.readonly_warned {
            a.readonly_warned = true;
            balloon("ptt-latch", "Can't write ptt-latch.log: this folder is read-only. Move ptt-latch to a normal folder.");
        }
        if league::override_active() {
            say("test hook: PTT_LATCH_EXES overrides the League process names");
        }
        load_config(true);

        // clear a transmit key a crashed earlier run may have left down (keyboard keys only: an
        // injected mouse release would reach whatever is under the cursor)
        let k = match a.cfg.transmit {
            Transmit::Fixed(k) => Some(k),
            Transmit::Auto => match resolve_auto(None) {
                Ok(p) => Some(p.key),
                Err((l, _)) => {
                    say(&format!("start: transmit key can't be determined ({}): no start-up key-up sent", l));
                    None
                }
            },
        };
        if let Some(Key::Kb(vk)) = k {
            input::clear_key(Key::Kb(vk));
            say(&format!("start: sent key-up for vk 0x{:02X}", vk));
        }

        a.winevent = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(winevent_proc), 0, 0, WINEVENT_OUTOFCONTEXT);
        check_foreground(false);
        trim_memory();

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
