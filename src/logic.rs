//! Mouse-trigger logic, pure (no Win32), unit-tested on Linux.
//!
//! Two small machines:
//! - `HookBtn` lives in the mouse hook: tap vs hold, and whether a press is SWALLOWED (the app owns the
//!   button) or only OBSERVED (the old behaviour, used when the transmit key is the same mouse button).
//! - `down_act` / `up_act` are the app side (message loop): what to do with the transmit key.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// down -> up under `tap_ms`.
    Tap,
    /// down -> up at or over `tap_ms`.
    Hold,
}

pub fn classify(down: u32, up: u32, tap_ms: u32) -> Release {
    if up.wrapping_sub(down) < tap_ms {
        Release::Tap
    } else {
        Release::Hold
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownOut {
    /// The hook returns 1 for this event (the button never reaches the application under it).
    pub swallow: bool,
    /// Post "button down" to the message loop (swallow mode only).
    pub post: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpOut {
    pub swallow: bool,
    /// (tap or hold, whether the press was swallowed); None = pass through silently.
    pub post: Option<(Release, bool)>,
}

#[derive(Clone, Copy, Debug)]
pub struct HookBtn {
    down_at: Option<u32>,
    btn: u32,
    swallowed: bool,
}

impl HookBtn {
    pub const fn new() -> Self {
        HookBtn { down_at: None, btn: 0, swallowed: false }
    }

    /// Button `btn` went down at tick `t`. `swallow_mode` is decided at this moment only.
    pub fn down(&mut self, btn: u32, t: u32, swallow_mode: bool) -> DownOut {
        self.down_at = Some(t);
        self.btn = btn;
        self.swallowed = swallow_mode;
        DownOut { swallow: swallow_mode, post: swallow_mode }
    }

    /// The matching up. A swallowed down always gets its up swallowed, whatever the mode is now
    /// (and whether League still has focus), otherwise the up would reach the app under the cursor.
    pub fn up(&mut self, btn: u32, t: u32, tap_ms: u32) -> UpOut {
        match self.down_at {
            Some(d) if btn == self.btn => {
                self.down_at = None;
                let sw = self.swallowed;
                self.swallowed = false;
                UpOut { swallow: sw, post: Some((classify(d, t, tap_ms), sw)) }
            }
            _ => UpOut { swallow: false, post: None }, // orphan: its down was never ours, pass it on
        }
    }

    /// A swallowed press is waiting for its up (keep the hook installed).
    pub fn swallow_pending(&self) -> bool {
        self.swallowed
    }

    /// Forget any open press (the watchdog gave up on its up). The next down starts clean.
    pub fn forget(&mut self) {
        self.down_at = None;
        self.swallowed = false;
    }
}

/// What the app does with the transmit key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    /// Send the transmit key down.
    Press,
    /// Send the transmit key up (muted PTT hold ended).
    Release,
    /// muted -> live, keeping the key that is already down.
    Promote,
    /// live -> muted (release).
    Mute,
}

/// Swallowed button down. `live` = current state, `pressing` = Some(was_live at down) while a press is open.
/// Returns the action and the new `pressing`.
pub fn down_act(live: bool, pressing: Option<bool>) -> (Act, Option<bool>) {
    if pressing.is_some() {
        return (Act::None, pressing); // repeated down: ignore
    }
    if live {
        (Act::None, Some(true)) // key is already down
    } else {
        (Act::Press, Some(false)) // PTT feels instant
    }
}

/// Swallowed button up. `live` = the state now (a hold-release must never lift a key that went live meanwhile).
pub fn up_act(pressing: Option<bool>, r: Release, live: bool) -> Act {
    match (pressing, r) {
        (None, _) => Act::None,
        (Some(false), Release::Tap) => if live { Act::None } else { Act::Promote },
        // a toggle while the key was held for push-to-talk made the app live: the key stays down
        (Some(false), Release::Hold) => if live { Act::None } else { Act::Release },
        (Some(true), Release::Tap) => Act::Mute,
        (Some(true), Release::Hold) => Act::None,
    }
}

/// Observe-only mode (transmit key is the same mouse button): what a finished press does.
/// `shared_live` = we are live holding that very button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObserveAct {
    None,
    Toggle,
    /// The physical release dropped the shared key state: press it again.
    Repress,
}

pub fn observe_up(r: Release, shared_live: bool) -> ObserveAct {
    match r {
        Release::Tap => ObserveAct::Toggle,
        Release::Hold if shared_live => ObserveAct::Repress,
        _ => ObserveAct::None,
    }
}

/// The post-release check ("does the key still read down?") may only act when it is still about a released key:
/// the app is muted, no press of ours is open, nothing is held, and the key is the one that was released.
/// (Round 3: a fast mute -> live tap let the late check "release" the key the new live state was holding.)
pub fn confirm_needed<K: PartialEq>(live: bool, pressing: bool, held: Option<K>, confirm: Option<K>, reads_down: bool) -> bool {
    !live && !pressing && held.is_none() && confirm.is_some() && reads_down
}

/// A swallowed press whose up never arrived (hook lost, focus oddities): after `soft` the press is dropped unless
/// the button still reads down; after `hard` it is dropped whatever the key state says.
pub fn press_expired(elapsed_ms: u64, soft_ms: u64, hard_ms: u64, reads_down: bool) -> bool {
    elapsed_ms >= hard_ms || (elapsed_ms >= soft_ms && !reads_down)
}

/// Retry bookkeeping for a refused key-up. A new press of the key (go-live, button down) ends the retry: a late
/// tick must never lift a key that is held on purpose.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReleaseRetry {
    failed: bool,
}

impl ReleaseRetry {
    pub const fn new() -> Self {
        ReleaseRetry { failed: false }
    }
    /// SendInput refused the up.
    pub fn refused(&mut self) {
        self.failed = true;
    }
    /// The up went through.
    pub fn released(&mut self) {
        self.failed = false;
    }
    /// The key was pressed again on purpose.
    pub fn pressed(&mut self) {
        self.failed = false;
    }
    /// Should the retry timer / unlock / resume try the up now?
    pub fn due(&self) -> bool {
        self.failed
    }
}

/// What the keyboard hook does with one event of the toggle key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyOut {
    /// The hook returns 1 (the game never sees the key).
    pub swallow: bool,
    /// Post "toggle" to the message loop.
    pub post: bool,
}

/// The toggle key inside the keyboard hook: one toggle per physical press. The down AND its up are swallowed,
/// autorepeat downs are swallowed without posting, a down with the wrong modifiers passes untouched, and an up
/// whose down was never ours (hook installed mid-press) passes through.
#[derive(Clone, Copy, Debug)]
pub struct KeyTrig {
    held: bool,
}

impl KeyTrig {
    pub const fn new() -> Self {
        KeyTrig { held: false }
    }

    /// `mods_ok` = the modifier keys down right now are exactly the configured ones (only read for a down).
    pub fn event(&mut self, down: bool, mods_ok: bool) -> KeyOut {
        if down {
            if self.held {
                return KeyOut { swallow: true, post: false }; // autorepeat
            }
            if mods_ok {
                self.held = true;
                return KeyOut { swallow: true, post: true };
            }
            return KeyOut { swallow: false, post: false };
        }
        if self.held {
            self.held = false;
            return KeyOut { swallow: true, post: false };
        }
        KeyOut { swallow: false, post: false }
    }

    /// The hook was removed: forget a press whose up we will never see.
    pub fn reset(&mut self) {
        self.held = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X1: u32 = 1;

    #[test]
    fn classify_edges() {
        assert_eq!(classify(1000, 1249, 250), Release::Tap);
        assert_eq!(classify(1000, 1250, 250), Release::Hold, "crossing tap_ms is a hold");
        assert_eq!(classify(u32::MAX - 20, 30, 250), Release::Tap, "tick wrap");
    }

    #[test]
    fn swallow_tap_and_hold() {
        let mut h = HookBtn::new();
        let d = h.down(X1, 1000, true);
        assert_eq!(d, DownOut { swallow: true, post: true });
        assert!(h.swallow_pending());
        assert_eq!(h.up(X1, 1100, 250), UpOut { swallow: true, post: Some((Release::Tap, true)) });
        assert!(!h.swallow_pending());
        h.down(X1, 2000, true);
        assert_eq!(h.up(X1, 2400, 250), UpOut { swallow: true, post: Some((Release::Hold, true)) });
    }

    #[test]
    fn hold_that_crosses_tap_ms_at_the_boundary() {
        let mut h = HookBtn::new();
        h.down(X1, 0, true);
        assert_eq!(h.up(X1, 249, 250).post, Some((Release::Tap, true)));
        h.down(X1, 0, true);
        assert_eq!(h.up(X1, 250, 250).post, Some((Release::Hold, true)));
    }

    #[test]
    fn focus_leaves_mid_press_up_still_swallowed() {
        let mut h = HookBtn::new();
        h.down(X1, 100, true);
        // League loses focus; the mode would now be observe-only, the up must still be swallowed
        assert!(h.swallow_pending());
        let u = h.up(X1, 180, 250);
        assert!(u.swallow);
        assert_eq!(u.post, Some((Release::Tap, true)));
    }

    #[test]
    fn forget_resets_the_press() {
        let mut h = HookBtn::new();
        h.down(X1, 100, true);
        assert!(h.swallow_pending());
        h.forget();
        assert!(!h.swallow_pending());
        // the up that never came, when it finally does, passes through and the next press is clean
        assert_eq!(h.up(X1, 90_000, 250), UpOut { swallow: false, post: None });
        assert_eq!(h.down(X1, 100_000, true), DownOut { swallow: true, post: true });
    }

    #[test]
    fn observe_mode_never_swallows() {
        let mut h = HookBtn::new();
        assert_eq!(h.down(X1, 100, false), DownOut { swallow: false, post: false });
        assert!(!h.swallow_pending());
        assert_eq!(h.up(X1, 150, 250), UpOut { swallow: false, post: Some((Release::Tap, false)) });
    }

    #[test]
    fn orphan_up_passes_through() {
        let mut h = HookBtn::new();
        assert_eq!(h.up(X1, 100, 250), UpOut { swallow: false, post: None });
    }

    #[test]
    fn other_button_up_is_not_ours() {
        let mut h = HookBtn::new();
        h.down(X1, 100, true);
        assert_eq!(h.up(2, 120, 250), UpOut { swallow: false, post: None });
        assert!(h.swallow_pending());
    }

    #[test]
    fn app_transitions() {
        // muted + tap: key down at once, then promoted live (key kept)
        let (a, p) = down_act(false, None);
        assert_eq!((a, p), (Act::Press, Some(false)));
        assert_eq!(up_act(p, Release::Tap, false), Act::Promote);
        // muted + hold: PTT; release at the end
        let (a, p) = down_act(false, None);
        assert_eq!(a, Act::Press);
        assert_eq!(up_act(p, Release::Hold, false), Act::Release);
        // live + tap: mute
        let (a, p) = down_act(true, None);
        assert_eq!((a, p), (Act::None, Some(true)));
        assert_eq!(up_act(p, Release::Tap, true), Act::Mute);
        // live + hold: stay live
        let (_, p) = down_act(true, None);
        assert_eq!(up_act(p, Release::Hold, true), Act::None);
    }

    #[test]
    fn app_edge_cases() {
        assert_eq!(up_act(None, Release::Tap, false), Act::None);
        // R9: a PTT hold during which a toggle made us live must not lift the key when the button comes up
        assert_eq!(up_act(Some(false), Release::Hold, true), Act::None);
        // repeated down while a press is open does nothing and keeps the first state
        assert_eq!(down_act(false, Some(false)), (Act::None, Some(false)));
        assert_eq!(down_act(true, Some(true)), (Act::None, Some(true)));
    }

    #[test]
    fn shared_button_fallback() {
        assert_eq!(observe_up(Release::Tap, false), ObserveAct::Toggle);
        assert_eq!(observe_up(Release::Tap, true), ObserveAct::Toggle);
        assert_eq!(observe_up(Release::Hold, true), ObserveAct::Repress);
        assert_eq!(observe_up(Release::Hold, false), ObserveAct::None);
    }

    #[test]
    fn key_press_is_one_toggle() {
        let mut k = KeyTrig::new();
        assert_eq!(k.event(true, true), KeyOut { swallow: true, post: true });
        // autorepeat downs: swallowed, never posted again
        for _ in 0..5 {
            assert_eq!(k.event(true, true), KeyOut { swallow: true, post: false });
        }
        assert_eq!(k.event(false, true), KeyOut { swallow: true, post: false });
        // the next press toggles again
        assert_eq!(k.event(true, true), KeyOut { swallow: true, post: true });
        assert_eq!(k.event(false, true), KeyOut { swallow: true, post: false });
    }

    #[test]
    fn key_modifiers_must_match() {
        let mut k = KeyTrig::new();
        assert_eq!(k.event(true, false), KeyOut { swallow: false, post: false });
        // its up was never ours: passes through
        assert_eq!(k.event(false, false), KeyOut { swallow: false, post: false });
        // modifiers released before the key: the up is still swallowed (the down was)
        assert_eq!(k.event(true, true), KeyOut { swallow: true, post: true });
        assert_eq!(k.event(false, false), KeyOut { swallow: true, post: false });
    }

    #[test]
    fn key_orphan_up_and_reset() {
        let mut k = KeyTrig::new();
        assert_eq!(k.event(false, true), KeyOut { swallow: false, post: false });
        k.event(true, true);
        k.reset(); // hook removed while the key was down
        // after a re-install the next press must toggle again, not be taken for autorepeat
        assert_eq!(k.event(true, true), KeyOut { swallow: true, post: true });
    }

    #[test]
    fn late_confirm_never_releases_a_new_live_key() {
        // plain case: muted, nothing held, key still reads down -> re-send the up
        assert!(confirm_needed(false, false, None, Some(0x23), true));
        assert!(!confirm_needed(false, false, None, Some(0x23), false));
        // the bug: tapped live again within the delay -> the check must stay out of the way
        assert!(!confirm_needed(true, false, Some(0x23), Some(0x23), true));
        // a swallowed button press is open (key held for push-to-talk)
        assert!(!confirm_needed(false, true, Some(0x23), Some(0x23), true));
        assert!(!confirm_needed(false, false, Some(0x23), Some(0x23), true));
        // nothing was released
        assert!(!confirm_needed::<u16>(false, false, None, None, true));
    }

    #[test]
    fn press_watchdog_is_key_state_based() {
        assert!(!press_expired(30_000, 60_000, 600_000, false));
        assert!(press_expired(60_000, 60_000, 600_000, false)); // lost up: let go after 60 s
        assert!(!press_expired(120_000, 60_000, 600_000, true)); // a real long hold is not cut
        assert!(press_expired(600_000, 60_000, 600_000, true)); // hard cap
    }

    #[test]
    fn refused_up_retry_stops_at_the_next_press() {
        let mut r = ReleaseRetry::new();
        assert!(!r.due());
        r.refused();
        assert!(r.due());
        r.pressed(); // R3: went live again while the old up was still being retried
        assert!(!r.due());
        r.refused();
        r.released();
        assert!(!r.due());
    }
}
