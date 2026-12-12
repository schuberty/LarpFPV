//! The controller page Z-ROX's menu reads (Z-ROX `runtime.rs`, `pad_share`; Larp maps the same page with
//! `LARP_TRAINER=1`): u32 words magic, version, buttons (GameInput bits), menu open, heartbeat. Without Larp's,
//! `pad_block` maps it and fills it from the game's own controller readings, scripted input included.
//!
//! Host tests: `rustc --edition 2021 --test mod/src/pad_block/share.rs`.

pub const ADDRESS: usize = 0x5A52_4F58_0000;
pub const MAGIC: u32 = 0x5A52_4F58;
pub const VERSION: usize = 4;
pub const BUTTONS: usize = 8;
pub const MENU_OPEN: usize = 12;
pub const HEARTBEAT: usize = 16;
/// D-pad, A, B, LB, RB (GameInput bits): the menu's buttons, kept from the game while it is open (as Larp does).
pub const MENU_BUTTONS: u32 = 0x40 | 0x80 | 0x100 | 0x200 | 0x4 | 0x8 | 0x400 | 0x800;
/// `FPVHOST_PAD_DEBUG` parts, for test runs: no hook (and no page of ours), no page of ours (the hook as before
/// the page existed), our page mapped but nothing published or held, or the hook in from the start and never taken
/// out (as before it was lazy).
pub const NO_HOOK: u8 = 1;
pub const NO_PAGE: u8 = 2;
pub const NO_PUBLISH: u8 = 4;
pub const EAGER: u8 = 8;

/// `FPVHOST_PAD_DEBUG`'s value: comma-separated `nohook`, `nopage`, `nopublish`, `eager`; Err(the first other word).
pub fn debug_flags(v: &str) -> Result<u8, &str> {
    let mut flags = 0;
    for w in v.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        flags |= match w {
            "nohook" => NO_HOOK,
            "nopage" => NO_PAGE,
            "nopublish" => NO_PUBLISH,
            "eager" => EAGER,
            other => return Err(other),
        };
    }
    Ok(flags)
}

/// Why the hook must be in now, or None: out (pad_block.rs, the phone crash). `flying`: a flight is on, paused or
/// not; `settings`: libfpv's settings window is open; `store`: the Drone Store is open; `larp_page`: Larp shares the
/// controller with the menu itself (`LARP_TRAINER=1`), so the store needs no hook.
pub fn wanted(flags: u8, flying: bool, settings: bool, store: bool, larp_page: bool) -> Option<&'static str> {
    if flags & NO_HOOK != 0 {
        None
    } else if flags & EAGER != 0 {
        Some("FPVHOST_PAD_DEBUG eager")
    } else if flying {
        Some("a flight")
    } else if settings {
        Some("libfpv's settings window")
    } else if store && !larp_page {
        Some("the Drone Store (no controller page from Larp)")
    } else {
        None
    }
}

/// The game reads every pad once per input update; ORing the reads of two windows this long keeps one pad's
/// buttons from flickering when the game reads two pads in turn.
const WINDOW_MS: u64 = 50;
/// A menu whose heartbeat stopped this long ago is gone: the hold ends (as Larp's).
const BEAT_STALE_MS: u64 = 1000;

/// After `buttons` were read at `now`: the window's start and the (current, previous) window's buttons, from
/// the last ones. The menu gets `current | previous`.
pub fn merge(at: u64, cur: u32, prev: u32, buttons: u32, now: u64) -> (u64, u32, u32) {
    let gap = now.saturating_sub(at);
    if gap < WINDOW_MS {
        (at, cur | buttons, prev)
    } else {
        (now, buttons, if gap < 2 * WINDOW_MS { cur } else { 0 })
    }
}

/// The buttons to keep from the game: the menu's while it says it is open and its heartbeat last moved
/// (`beat_moved`, 0: never) under BEAT_STALE_MS ago.
pub fn hold(open: bool, beat_moved: u64, now: u64) -> u32 {
    if open && beat_moved != 0 && now.saturating_sub(beat_moved) < BEAT_STALE_MS {
        MENU_BUTTONS
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: (u64, u32, u32), buttons: u32, now: u64) -> ((u64, u32, u32), u32) {
        let n = merge(s.0, s.1, s.2, buttons, now);
        (n, n.1 | n.2)
    }

    #[test]
    fn two_pads_read_in_turn_do_not_flicker() {
        // Pad 1 holds A (0x4), pad 2 nothing; read in turn every 12 ms (two pads at 42 fps).
        let mut s = (0, 0, 0);
        for i in 0..40u64 {
            let (n, seen) = read(s, if i % 2 == 0 { 0x4 } else { 0 }, 1000 + i * 12);
            assert_eq!(seen & 0x4, 0x4, "A lost at read {i}");
            s = n;
        }
    }

    #[test]
    fn a_release_shows_within_two_windows() {
        let (s, seen) = read((0, 0, 0), 0x8, 1000);
        assert_eq!(seen, 0x8);
        let (s, seen) = read(s, 0, 1030);
        assert_eq!(seen, 0x8, "still in the window");
        let (s, _) = read(s, 0, 1060);
        let (_, seen) = read(s, 0, 1110);
        assert_eq!(seen, 0, "released after two windows");
    }

    #[test]
    fn a_long_gap_forgets_the_old_window() {
        let (s, _) = read((0, 0, 0), 0x40, 1000);
        let (_, seen) = read(s, 0, 5000);
        assert_eq!(seen, 0);
    }

    #[test]
    fn debug_words() {
        assert_eq!(debug_flags(""), Ok(0));
        assert_eq!(debug_flags("nohook"), Ok(NO_HOOK));
        assert_eq!(debug_flags(" nopage , nopublish "), Ok(NO_PAGE | NO_PUBLISH));
        assert_eq!(debug_flags("nopage,nohok"), Err("nohok"));
        assert_eq!(debug_flags("eager"), Ok(EAGER));
    }

    #[test]
    fn hook_only_while_needed() {
        assert_eq!(wanted(0, false, false, false, false), None, "lazy: out at start and on foot");
        assert_eq!(wanted(0, true, false, false, true), Some("a flight"));
        assert_eq!(wanted(0, false, true, false, false), Some("libfpv's settings window"));
        assert!(wanted(0, false, false, true, false).is_some(), "the store without Larp's page");
        assert_eq!(wanted(0, false, false, true, true), None, "the store with Larp's page");
        assert!(wanted(EAGER, false, false, false, false).is_some());
        assert_eq!(wanted(NO_HOOK | EAGER, true, true, true, false), None);
    }

    #[test]
    fn hold_only_while_open_and_beating() {
        assert_eq!(hold(true, 1000, 1500), MENU_BUTTONS);
        assert_eq!(hold(false, 1000, 1500), 0);
        assert_eq!(hold(true, 1000, 2000), 0, "heartbeat stale");
        assert_eq!(hold(true, 0, 500), 0, "never beat");
        assert_eq!(MENU_BUTTONS & 0x1, 0, "the pause button stays with the game");
    }
}
