//! Tones: generated once into in-memory WAVs (16-bit mono PCM).

pub const RATE: u32 = 22050;

/// Sine segments (Hz, ms) with 5 ms fades, ~-12 dBFS, optional silent gap (ms) between segments.
pub fn make_wav(segs: &[(f64, u32)], gap_ms: u32) -> Vec<u8> {
    let amp = 32767.0 * 0.251; // -12 dBFS
    let mut pcm: Vec<i16> = Vec::new();
    for (i, &(hz, ms)) in segs.iter().enumerate() {
        if i > 0 {
            pcm.extend(std::iter::repeat(0).take((RATE * gap_ms / 1000) as usize));
        }
        let n = (RATE * ms / 1000) as usize;
        let fade = (RATE * 5 / 1000) as usize;
        for s in 0..n {
            let mut g = 1.0;
            if s < fade {
                g = s as f64 / fade as f64;
            } else if s >= n - fade {
                g = (n - 1 - s) as f64 / fade as f64;
            }
            let v = (2.0 * std::f64::consts::PI * hz * s as f64 / RATE as f64).sin() * amp * g;
            pcm.push(v as i16);
        }
    }
    let data_len = (pcm.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

pub fn unmute_wav() -> Vec<u8> {
    make_wav(&[(660.0, 60), (880.0, 60)], 0)
}
pub fn mute_wav() -> Vec<u8> {
    make_wav(&[(880.0, 60), (660.0, 60)], 0)
}
pub fn error_wav() -> Vec<u8> {
    make_wav(&[(330.0, 70), (330.0, 70)], 40)
}

#[cfg(windows)]
mod imp {
    use std::sync::OnceLock;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    struct Tones {
        on: Vec<u8>,
        off: Vec<u8>,
        err: Vec<u8>,
    }
    static TONES: OnceLock<Tones> = OnceLock::new();

    #[derive(Clone, Copy)]
    pub enum Tone {
        Unmute,
        Mute,
        Error,
    }

    pub fn play(t: Tone) {
        // built on first use: with tones off (the default) nothing is generated or kept
        let s = TONES.get_or_init(|| Tones { on: super::unmute_wav(), off: super::mute_wav(), err: super::error_wav() });
        let b = match t {
            Tone::Unmute => &s.on,
            Tone::Mute => &s.off,
            Tone::Error => &s.err,
        };
        unsafe {
            PlaySoundW(b.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }
}

#[cfg(windows)]
pub use imp::{play, Tone};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header() {
        let w = unmute_wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        let n = (RATE * 60 / 1000) as usize * 2;
        assert_eq!(w.len(), 44 + n * 2);
        let riff = u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff, w.len() - 8);
    }

    #[test]
    fn level_and_fades() {
        let w = make_wav(&[(660.0, 60)], 0);
        let s: Vec<i16> = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(s[0], 0);
        let peak = s.iter().map(|v| v.abs()).max().unwrap() as f64 / 32767.0;
        assert!(peak < 0.26 && peak > 0.2, "{}", peak);
        assert!(s[s.len() - 1].abs() < 300);
    }
}
