//! Read-only League client (LCU) checks over WinHTTP, on one worker thread per live period (one WinHTTP session reused) so a slow client
//! can never stall the message loop (and with it the mouse hook). GET only; the password is never logged.

use crate::json;
use crate::util::wide;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_VERIFY: u32 = WM_APP + 20;

/// Result packing in WPARAM: status (bits 0-15), transmit (16-17: 0 unknown, 1 true, 2 false),
/// phase (20-21: 0 unknown, 1 InProgress, 2 other), reachable (bit 24).
pub struct Result {
    pub gen: u32,
    pub status: u32,
    pub transmit: Option<bool>,
    pub phase_in_progress: Option<bool>,
    pub reachable: bool,
}

pub fn unpack(w: usize) -> Result {
    Result {
        gen: (w >> 32) as u32,
        status: (w & 0xFFFF) as u32,
        transmit: match (w >> 16) & 3 {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
        phase_in_progress: match (w >> 20) & 3 {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
        reachable: (w >> 24) & 1 == 1,
    }
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn get(conn: &Handle, path: &str, auth: &[u16]) -> Option<(u32, String)> {
    unsafe {
        let req = Handle(WinHttpOpenRequest(
            conn.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return None;
        }
        // self-signed local cert: ignore unknown CA, date, CN and usage errors (127.0.0.1 only)
        let flags: u32 = SECURITY_FLAG_IGNORE_UNKNOWN_CA
            | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID
            | SECURITY_FLAG_IGNORE_CERT_CN_INVALID
            | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
        WinHttpSetOption(req.0, WINHTTP_OPTION_SECURITY_FLAGS, &flags as *const u32 as *const _, 4);
        WinHttpAddRequestHeaders(req.0, auth.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);
        if WinHttpSendRequest(req.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
            return None;
        }
        if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
            return None;
        }
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut _,
            &mut len,
            std::ptr::null_mut(),
        );
        let mut body = Vec::new();
        let mut buf = [0u8; 2048];
        while body.len() < 16 * 1024 {
            let mut n = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n) == 0 || n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n as usize]);
        }
        Some((status, String::from_utf8_lossy(&body).into_owned()))
    }
}

/// What the worker keeps for the whole live period: one WinHTTP session, and the connection to the
/// port/password currently in the lockfile.
struct Net {
    ses: Handle,
    conn: Option<(u16, String, Handle, Vec<u16>)>,
}

fn probe(net: &mut Net, lockfile: &str) -> usize {
    let Ok(text) = std::fs::read(lockfile) else { return 0 };
    let Some((port, pw)) = json::parse_lockfile(&String::from_utf8_lossy(&text)) else { return 0 };
    unsafe {
        if net.ses.0.is_null() {
            net.ses = Handle(WinHttpOpen(wide("ptt-latch").as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, std::ptr::null(), std::ptr::null(), 0));
            if net.ses.0.is_null() {
                return 0;
            }
            WinHttpSetTimeouts(net.ses.0, 500, 500, 1000, 1500);
        }
        let stale = !matches!(&net.conn, Some((p, w, _, _)) if *p == port && *w == pw);
        if stale {
            net.conn = None; // closes the old connection handle
            let c = Handle(WinHttpConnect(net.ses.0, wide("127.0.0.1").as_ptr(), port, 0));
            if c.0.is_null() {
                return 0;
            }
            let auth = wide(&format!("Authorization: Basic {}", json::base64(format!("riot:{}", pw).as_bytes())));
            net.conn = Some((port, pw, c, auth));
        }
        let (_, _, conn, auth) = net.conn.as_ref().unwrap();
        // The game phase first: isTransmitEnabled only means something while a game is in progress
        // (outside a game the session reports it true with no participants).
        let Some((status, body)) = get(conn, "/lol-gameflow/v1/gameflow-phase", auth) else { return 0 };
        let mut out = 1usize << 24 | (status as usize & 0xFFFF);
        let in_game = status == 200 && json::json_string(&body) == Some("InProgress");
        if status == 200 {
            out |= (if in_game { 1usize } else { 2 }) << 20;
        }
        if in_game {
            out &= !0xFFFF;
            match get(conn, "/lol-team-voice/v1/session", auth) {
                Some((st, body)) => {
                    out |= st as usize & 0xFFFF;
                    if st == 200 {
                        out |= match json::find_bool(&body, "isTransmitEnabled") {
                            Some(true) => 1 << 16,
                            Some(false) => 2 << 16,
                            None => 0,
                        };
                    }
                }
                None => {} // reachable, but the session request failed: status stays 0
            }
        }
        out
    }
}

enum Cmd {
    Check(String, u32),
    Stop,
}

/// One background worker per live period; dropping it (or `stop`) ends the thread and closes its WinHTTP
/// session. Checks run strictly one at a time, so a slow client can never pile up threads.
pub struct Worker {
    tx: Sender<Cmd>,
    busy: Arc<AtomicBool>,
}

impl Worker {
    pub fn start(main: HWND) -> Option<Worker> {
        let (tx, rx) = channel::<Cmd>();
        let busy = Arc::new(AtomicBool::new(false));
        let b2 = busy.clone();
        let h = main as usize;
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || {
                let mut net = Net { ses: Handle(std::ptr::null_mut()), conn: None };
                for c in rx {
                    match c {
                        Cmd::Stop => break,
                        Cmd::Check(lockfile, gen) => {
                            let w = probe(&mut net, &lockfile) | (gen as usize) << 32;
                            b2.store(false, Relaxed);
                            unsafe { PostMessageW(h as HWND, WM_VERIFY, w, 0) };
                        }
                    }
                }
                // net drops here: connection, then session
            })
            .ok()?;
        Some(Worker { tx, busy })
    }

    /// Queue one check unless the previous one is still running.
    pub fn check(&self, lockfile: String, gen: u32) {
        if self.busy.swap(true, Relaxed) {
            return;
        }
        if self.tx.send(Cmd::Check(lockfile, gen)).is_err() {
            self.busy.store(false, Relaxed);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
    }
}
