//! ptt-latch.log: one line per event, truncated to the last 32 KB when over 64 KB.

pub const MAX_BYTES: usize = 64 * 1024;
pub const KEEP_BYTES: usize = 32 * 1024;

/// Bytes to keep when truncating: at most `keep`, starting at a line boundary.
pub fn tail_for_truncate(data: &[u8], keep: usize) -> &[u8] {
    if data.len() <= keep {
        return data;
    }
    let tail = &data[data.len() - keep..];
    match tail.iter().position(|&b| b == b'\n') {
        Some(i) => &tail[i + 1..],
        None => tail,
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    static PATH: OnceLock<PathBuf> = OnceLock::new();

    pub fn init(path: PathBuf) {
        let _ = PATH.set(path);
    }

    /// False when the line could not be written (read-only folder).
    pub fn write(msg: &str) -> bool {
        let Some(p) = PATH.get() else { return false };
        if let Ok(md) = std::fs::metadata(p) {
            if md.len() as usize > MAX_BYTES {
                if let Ok(data) = std::fs::read(p) {
                    let _ = std::fs::write(p, tail_for_truncate(&data, KEEP_BYTES));
                }
            }
        }
        let t = unsafe {
            let mut t = std::mem::zeroed();
            GetLocalTime(&mut t);
            t
        };
        match std::fs::OpenOptions::new().create(true).append(true).open(p) {
            Ok(mut f) => writeln!(
                f,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}",
                t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, msg
            )
            .is_ok(),
            Err(_) => false,
        }
    }
}

#[cfg(windows)]
pub use imp::{init, write};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_untouched() {
        assert_eq!(tail_for_truncate(b"a\nb\n", 100), b"a\nb\n");
    }

    #[test]
    fn cuts_at_line() {
        let d = b"line1\nline2\nline3\n";
        // keep 9 -> "ine3\n"'s window "2\nline3\n" -> drop partial first line
        assert_eq!(tail_for_truncate(d, 9), b"line3\n");
        assert_eq!(tail_for_truncate(b"aaaaaaaaaa", 4), b"aaaa");
    }

    #[test]
    fn big() {
        let line = "2026-12-10 22:00:00 x\n";
        let data = line.repeat(5000).into_bytes();
        let t = tail_for_truncate(&data, KEEP_BYTES);
        assert!(t.len() <= KEEP_BYTES && t.len() > KEEP_BYTES - line.len());
        assert!(t.starts_with(b"2026"));
    }
}
