//! The phone app: the Drone Store's tile in the phone's own home grid
//! (Stage B), and selecting it opens the store (Stage C); plus the read-only and log-only probes that found how
//! (stages A1, A2).
//!
//! The tile and the selection run when the shop is on (shop.rs: the `shop` setting or FPVHOST_SHOP_FORCE). They
//! install three detours (the UI queue's peek, ARRAY_APPENDED's and ARRAY_CLEARED's implementations, each only if its
//! bytes match). On the cellphone script's own thread, at its peek of the CELLPHONE channel, the peek detour appends
//! our tile once the script's fill of the grid has settled (see `Fill`), and decodes the entry the peek returns for
//! the focus/select rule (`Rule`). When the store can open, the selection of our tile is handed to the script as its
//! own back message (`exit_entry`: only the parameter in the caller's copy of the entry changes), so the script puts
//! the phone away itself; the tick then waits for the phone state to leave 9 and opens the store page (shop.rs
//! `Store`). A grid not ready yet is retried at a later peek, a grid that does not
//! match what we know is skipped for that fill; an unsafe state (unreadable or unwritable pointer, a class mismatch on
//! home, the storage or our new objects, a count changed under us, a failed verify) turns the tile off for the session
//! with one line naming the step; the detours then pass through. So does a store that cannot be reached: REFUSALS_OFF
//! skipped fills in a row, phone-state handlers not as listed (at start) or unreadable, or a store that did not open
//! after a selection; `tile_available` then reports false, which gives the shop's F2 its free pass.
//!
//! FPVHOST_PHONE_APP (scripted runs; unset: the tile follows the shop, no probe) is a comma list:
//!
//! * `a1`: no hooks of the probe's own. Each tick, under the UI message queue's own lock, every new entry of the
//!   CELLPHONE channel's ring buffer is logged (type, index, parameter, names where known), the slot's
//!   capacity/count/head when they change, other channels' entries in short form, and once the nursery bounds.
//! * `a2`: `a1` plus log-only detours: the queue peek (H-peek), ARRAY_APPENDED and ARRAY_CLEARED implementations
//!   (H-app, H-clr), REGISTER_OBJECT's implementation (H-reg) and the CREATE_LOCALIZED_TEXT handler. They record into
//!   atomics; the tick logs, and dumps the grid after each fill.
//! * `app=<hex>`: the app id the probe's rule watches (default: ours); e.g. `app=a4feb6f7` (Settings).
//! * `tile`: the tile and the selection without the shop (a selection is then only logged).
//! * `notile`: no tile and no selection, even with the shop on.
//! * `plain`: the tile without Stage D (a copy of the template's picture, no name under the grid), to compare.
//!
//! Stage D (on with the tile unless `plain`): the tile shows the game's own drone-racing picture (`ICON`) and, when it
//! is focused, the name "Drone Store" under the grid. The name is a text label of ours (`LABEL`) that a detour on the
//! game's text lookup (0x1437580D0) answers, the way VISE's TextHook does; the peek after the one that returned our
//! tile's focus writes it to the home object (+0x90 shown, +0x44 and +0x48 the label) and notifies those fields in the
//! order the script's own setter 0x16991 does.
//!
//! Any failed readability check turns the probe off for the session with one line naming the check. Lines start
//! with `larp-fpv: phoneapp:`; the probe's `DONE` comes WATCH_MS after the phone was first out.
//!
//! Host tests: as in shop.rs's top comment, with `mod/src/phoneapp.rs` in place of `mod/src/shop.rs`.

#![cfg_attr(test, allow(dead_code))]
extern crate alloc;

pub const CELLPHONE: u32 = 0xc44a_10d7;
pub const ITEM_FOCUSED: u32 = 0x9847_50e7;
pub const ITEM_UNFOCUSED: u32 = 0xda4d_50f6;
pub const ITEM_SELECTED: u32 = 0xb841_988c;
pub const LAUNCH_FOCUSED_APP: u32 = 0xe15d_e0a1;
/// The header texts 0x49097 creates right after the grid (which one depends on a count).
pub const HEADER_TEXTS: [u32; 3] = [0xcc80_8ddd, 0xb779_d600, 0xa785_3678];
/// UiHomeScreenApp's registered name and class type; the grid item's and its wrapper's class types.
pub const HOME_NAME: u32 = 0x5af9_e133;
pub const HOME_TYPE: u32 = 0x910d_6a0f;
pub const ITEM_TYPE: u32 = 0x5e56_4f80;
pub const WRAPPER_TYPE: u32 = 0x3300_f2b0;
/// Our tile's app id; no stock app uses it.
pub const OUR_APP: u32 = zrox_rt::hash::joaat("larpfpv_drone_store");
/// Size of the nursery the registration code tests against (`lea r8, [rdx+0x1fffff]` at 0x1444CCF0C).
pub const NURSERY_SIZE: usize = 0x20_0000;

/// One ring entry (24 bytes): +0 type, +4 item index, +8 hash parameter, +0x10 unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: u32,
    pub index: u32,
    pub param: u32,
    pub extra: u64,
}

pub fn decode(b: &[u8; 24]) -> Entry {
    let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let mut extra = [0u8; 8];
    extra.copy_from_slice(&b[16..24]);
    Entry { kind: u32_at(0), index: u32_at(4), param: u32_at(8), extra: u64::from_le_bytes(extra) }
}

/// How many entries were pushed since we read up to `next`: the ring's tail is `head + count` (pop only moves the
/// head). `None` if the slot's values are not a ring (then resync).
pub fn new_entries(next: u32, head: u32, count: u32, cap: u32) -> Option<u32> {
    if cap == 0 || head >= cap || count > cap || next >= cap {
        return None;
    }
    let tail = (head + count) % cap;
    Some((tail + cap - next) % cap)
}

pub fn name(h: u32) -> &'static str {
    match h {
        CELLPHONE => "CELLPHONE",
        0x6bad_79f2 => "Feed",
        ITEM_FOCUSED => "ITEM_FOCUSED",
        ITEM_UNFOCUSED => "ITEM_UNFOCUSED",
        ITEM_SELECTED => "ITEM_SELECTED",
        LAUNCH_FOCUSED_APP => "LaunchFocusedApp",
        0x42ab_4b87 => "LaunchSuggestionsView",
        0xf179_81d3 => "SELECT_WIDGET",
        0xde4d_21cb => "TEMP_EXIT_SCREEN",
        0x728e_4b44 => "EXIT",
        0xf3d4_d121 => "exit_app",
        0x8451_f94f => "Invalid",
        0x0094_5ad8 => "fitness",
        0x1a7e_17bc => "gallery",
        0x2558_4db6 => "camera",
        0x29db_e068 => "crypto",
        0x590c_3b27 => "socialmedia",
        0x5e18_de2b => "weather",
        0x6715_8214 => "propertymanagement",
        0x6eaf_6b7d => "news",
        0xa4fe_b6f7 => "settings",
        0xc703_db5f => "taxi",
        0xdaaf_4950 => "contacts",
        _ => "",
    }
}

/// Section 2's rule: our tile focused, then Accept (`LaunchFocusedApp`), or a selection carrying our id.
#[derive(Default)]
pub struct Rule {
    focused: bool,
}

impl Rule {
    /// Feeds one CELLPHONE entry; true when it is the selection of `app`.
    pub fn step(&mut self, e: &Entry, app: u32) -> bool {
        match e.kind {
            ITEM_FOCUSED => self.focused = e.param == app,
            ITEM_UNFOCUSED if e.param == app => self.focused = false,
            ITEM_SELECTED => return e.param == app || (e.param == LAUNCH_FOCUSED_APP && self.focused),
            _ => {}
        }
        false
    }
}

/// The home grid's own back message parameter (B on the home grid: ITEM_SELECTED with it, index 0).
pub const TEMP_EXIT_SCREEN: u32 = 0xde4d_21cb;

/// The entry the script gets instead of the selection of our tile when the store will open: its own back message,
/// so it puts the phone away itself. Only the parameter (bytes 8..12) changes; the index stays, as the exit path
/// (dispatch 0x19F6A9, handler 0x1D7424) never reads it. None: leave the entry as it is (`ours`: the rule's verdict
/// on this entry; `store`: the store can open).
pub fn exit_entry(b: &[u8; 24], ours: bool, store: bool) -> Option<[u8; 24]> {
    if !(ours && store && decode(b).kind == ITEM_SELECTED) {
        return None;
    }
    let mut e = *b;
    e[8..12].copy_from_slice(&TEMP_EXIT_SCREEN.to_le_bytes());
    Some(e)
}

pub fn in_nursery(addr: usize, start: usize) -> bool {
    start != 0 && addr >= start && addr - start < NURSERY_SIZE
}


/// The grid header is sane: 0 < count <= room <= MAX_GRID, count <= length <= MAX_GRID.
pub fn grid_ok(count: u32, length: u32, room: u32) -> bool {
    count > 0 && count <= room && room <= MAX_GRID && count <= length && length <= MAX_GRID
}
pub const MAX_GRID: u32 = 64;

/// The grid element to clone: the last one with a stock icon whose wrapper class has no constructor or value-type
/// flags (`& 0x405C`, VISE's mask; the run's wrappers had 0xC0002). Elements: (wrapper class flags, icon key).
pub fn pick_template(items: &[(u32, u64)]) -> Option<usize> {
    items.iter().rposition(|&(flags, icon)| flags & 0x405c == 0 && icon != 0)
}

/// Stage D: our text label (answered by the text-lookup detour) and its text, the same in every language; the tile's
/// picture, the game's own drone-racing contact picture `CONTACT_DRONE_RACING` (128x128 in data/ttdb/ui/ttdb_ui.ttpf,
/// key = MurmurHash3 x64 low half of the lower-cased name, like the stock `APP_ICON_*`).
pub const LABEL: u32 = zrox_rt::hash::joaat("larpfpv_ct_drone_store");
pub const NAME: &[u8] = b"Drone Store\0";
pub const ICON: u64 = 0xda7a_628a_a3eb_7ace;

/// When to write our name: the peek after the one that returned the focus of our tile (the script's focus handler,
/// which hides the name of an id it does not know, runs in between), once per focus entry, and only while the grid it
/// was focused in stands (same append count, no clear since).
#[derive(Default)]
pub struct Name {
    pending: Option<u32>,
}

impl Name {
    /// At each CELLPHONE peek, before the entry it returns: whether to write the name now.
    pub fn due(&mut self, appends: u32, cleared: bool) -> bool {
        self.pending.take().is_some_and(|a| a == appends && !cleared)
    }

    /// The entry this peek returned (`appends`: the home grid's append count now).
    pub fn entry(&mut self, e: &Entry, appends: u32) {
        match e.kind {
            ITEM_FOCUSED => self.pending = (e.param == OUR_APP).then_some(appends),
            ITEM_UNFOCUSED if e.param == OUR_APP => self.pending = None,
            _ => {}
        }
    }
}

/// The item's field bytes from +8: the object is 0x20 bytes with its 8-byte class pointer (run phoneB's items lie
/// 0x20 apart).
pub const FIELDS: usize = 0x18;

/// `new` allocates `u16 [class + 0x70] + 8` bytes, 8-aligned (0x145369255). The instance sizes (class + 0x70) the
/// append was verified against: the item's exactly FIELDS (the bytes it reads and writes from +8); the wrapper's at
/// least 0xC (item reference +8..+0x10, 32-bit word +0x10..+0x14) and at most 0x10 (run phoneB's wrappers lie 0x18
/// apart, which every size 0xC..=0x10 gives, so the run does not single one out).
pub fn sizes_ok(item: u16, wrapper: u16) -> bool {
    item == FIELDS as u16 && (0x0c..=0x10).contains(&wrapper)
}

/// Fills in a row whose append was refused for a lasting reason before the store counts as unreachable.
pub const REFUSALS_OFF: u32 = 3;

/// Lasting refusals in a row (a wrong class, no usable template, the size gate, a full grid: `Stop::Skip`). A fill
/// with our tile on the grid (landed, or already there) starts the count again; a retry, a clear, a stale fill or a
/// young home are not fed in and leave it as it is.
#[derive(Default)]
pub struct Refusals(u32);

impl Refusals {
    /// One more refused fill: whether that makes REFUSALS_OFF in a row.
    pub fn refused(&mut self) -> bool {
        self.0 += 1;
        self.0 >= REFUSALS_OFF
    }

    pub fn on_grid(&mut self) {
        self.0 = 0;
    }
}

/// Our item's field bytes: the template's with our id, no badge, enabled, no pulse; `styled` (Stage D): our label at
/// +4 and our picture at +8, else the template's stay.
pub fn our_fields(template: [u8; FIELDS], styled: bool) -> [u8; FIELDS] {
    let mut f = template;
    f[..4].copy_from_slice(&OUR_APP.to_le_bytes());
    if styled {
        f[4..8].copy_from_slice(&LABEL.to_le_bytes());
        f[8..0x10].copy_from_slice(&ICON.to_le_bytes());
    }
    (f[0x10], f[0x11], f[0x12]) = (0, 1, 0);
    f
}

/// The game's reference-store barrier, as the array store does it (0x143DFDC18..0x143DFDC67): a value in the 2 MB
/// young region stored into a slot within 16 MB of the card base marks the slot's 512-byte card. The card index.
pub fn card(slot: usize, value: usize, young: usize, base: usize) -> Option<usize> {
    let young_value = value >= young && value - young <= NURSERY_SIZE - 1;
    (young_value && slot >= base && slot - base < 0x100_0000).then(|| (slot - base) >> 9)
}

/// Ticks the appended count must stay still before the fill counts as over, and the most a fill may be old.
pub const SETTLE_TICKS: u32 = 2;
pub const STALE_TICKS: u32 = 30;

/// What to do at a CELLPHONE peek.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    Append,
    /// The last append is more than STALE_TICKS old: its home address is too old to use.
    Missed,
    /// The grid was cleared after the fill's last append: nothing to add to.
    Cleared,
}

/// When the grid's fill is over: no append to the home grid for SETTLE_TICKS mod ticks since the last one (the fill
/// is one script call: register, clear, the tiles' appends, the header text), so the script's own fill is complete.
/// Ages count from `last`, the tick the appended detour recorded with the home address. A fill is acted on until
/// `done` (an append that must wait for a later peek leaves it pending); one older than STALE_TICKS, or followed by
/// a clear, is dropped.
#[derive(Default)]
pub struct Fill {
    appends: u32,
    handled: u32,
    noted: u32,
}

impl Fill {
    /// `appends`: the home grid's append count; `last`: the tick of the last one; `cleared`: a clear of the home grid
    /// came after it.
    pub fn step(&mut self, appends: u32, last: u32, cleared: bool, tick: u32) -> Step {
        self.appends = appends;
        if appends == self.handled {
            return Step::Wait;
        }
        let age = tick.wrapping_sub(last);
        let drop = if cleared {
            Step::Cleared
        } else if age > STALE_TICKS {
            Step::Missed
        } else {
            return if age < SETTLE_TICKS { Step::Wait } else { Step::Append };
        };
        self.handled = appends;
        drop
    }

    /// The current fill is dealt with (landed, skipped or off).
    pub fn done(&mut self) {
        self.handled = self.appends;
    }

    /// True once per fill: whether to log that its append has to wait.
    pub fn first_retry(&mut self) -> bool {
        let first = self.noted != self.appends;
        self.noted = self.appends;
        first
    }
}

/// Ticks between two `our tile focused` (or `selected`) lines: the focus event can repeat on every binding update.
pub const LOG_GAP: u32 = 60;

/// Whether a rate-limited line may go out at `tick` (`last`: when the previous one did).
pub fn due(last: &mut Option<u32>, tick: u32) -> bool {
    if last.is_some_and(|t| tick.wrapping_sub(t) < LOG_GAP) {
        return false;
    }
    *last = Some(tick);
    true
}
#[cfg(not(test))]
pub use live::{configure, tick, tile_available};

#[cfg(not(test))]
mod live {
    use super::*;
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::cell::UnsafeCell;
    use core::ffi::c_void;
    use core::fmt::Write;
    use core::ptr::read_volatile;
    use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

    use zrox::{hooks, log, Game};
    use zrox_rt::layout::game::{LOCK_ENTER, LOCK_LEAVE, SUPPORTED};
    use zrox_rt::link::game_addr;

    const PHONE_STATE: (u64, usize) = (0xa056_7ffc_02a3_0d36, 0x04c1_35f0); // Ped -> int
    /// _IS_PED_MOBILE_PHONE_ACTIVE: with PHONE_STATE, what shop.rs's phone watch needs (`shop::phone_out` is None
    /// without both); as in shop.rs `game_side`.
    const PHONE_ACTIVE: (u64, usize) = (0x7030_af24_5d52_aa90, 0x04c1_8200); // Ped -> BOOL
    /// _GET_MOBILE_PHONE_STATE_FOR_PED while the phone is out (runs phoneA/phoneB: 5 or -1 once put away).
    const PHONE_OUT: i32 = 9;
    /// `new(out, class)`, the script heap's object allocator, and the array store (with its reference barrier).
    const NEW: (u32, &[u8]) = (0x007c_d470, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x5c, 0x24, 0x28, 0x48, 0x89, 0xce, 0x48, 0x89, 0xd7]);
    const ARRAY_STORE: (u32, &[u8]) = (0x03df_dbb0, &[0x4c, 0x8b, 0x49, 0x20, 0x48, 0x89, 0xc8, 0x45, 0x8b, 0x51, 0x6c, 0x41, 0xf6, 0xc2, 0x1c, 0x74, 0x50]);
    /// The array store's barrier for a reference element: the young start (0x14ABCE178), the card base (0x14ABCE1E8),
    /// the 16 MB window and the card table (0x14ABCE1F8).
    const BARRIER: (u32, &[u8]) = (0x03df_dc18, &[
        0x48, 0x8b, 0x15, 0x59, 0x05, 0xdd, 0x06, 0x4c, 0x8d, 0x8a, 0xff, 0xff, 0x1f, 0x00, 0x4c, 0x39, 0xc2, 0x0f, 0x96, 0xc2, 0x4d, 0x39, 0xc1,
        0x41, 0x0f, 0x93, 0xc0, 0x41, 0x20, 0xd0, 0x41, 0x80, 0xf8, 0x01, 0x75, 0x67, 0x48, 0x8d, 0x44, 0xc8, 0x28, 0x48, 0x2b, 0x05, 0xa0, 0x05,
        0xdd, 0x06, 0x0f, 0x92, 0xc1, 0x48, 0x3d, 0x00, 0x00, 0x00, 0x01, 0x0f, 0x93, 0xc2, 0x08, 0xca, 0x75, 0x4b, 0x48, 0x8b, 0x0d, 0x99, 0x05,
        0xdd, 0x06, 0x48, 0xc1, 0xe8, 0x09, 0xc6, 0x04, 0x01, 0x01,
    ]);
    const CARD_BASE: u32 = 0x0abc_e1e8;
    const CARDS: u32 = 0x0abc_e1f8;
    /// _EVENTS_UI_NOTIFY_ARRAY_APPENDED and _EVENTS_UI_NOTIFY_FIELD_CHANGED: (hash, handler RVA).
    const NOTIFY_APPENDED: (u64, usize) = (0xbda2_d65c_b47b_15be, 0x044c_c7c0);
    const NOTIFY_FIELD: (u64, usize) = (0x635b_9dbe_c306_df1d, 0x044c_c9a0);
    /// The text lock: both callers of the text lookup (0x140B85CFB, 0x140C3F5D9: `lea r14, [lock]`, then LOCK_ENTER)
    /// hold it around it, so the lookup's detour goes in under it, with no thread inside.
    const TEXT_LOCK_SITES: [(u32, [u8; 7]); 2] = [
        (0x00b8_5cfb, [0x4c, 0x8d, 0x35, 0xb6, 0xe7, 0xfb, 0x09]),
        (0x00c3_f5d9, [0x4c, 0x8d, 0x35, 0xd8, 0x4e, 0xf0, 0x09]),
    ];
    const TEXT_LOCK: u32 = 0x0ab4_44b8;
    /// The table id VISE's TextHook reports for a label it answers (`text_any_table`).
    const TEXT_ANY_TABLE: u64 = 0xffff_fffe_a5b6_7fd4;
    /// The table-handle setter `(handle*, new, 0)` the lookup calls on its found path (0x14375829E): releases the old
    /// handle, stores the new one, and takes no reference when the new one is the default handle at DEFAULT_TABLE
    /// (which the text system's init sets to TEXT_ANY_TABLE through this same setter, 0x14375E101).
    const TABLE_SET: (u32, &[u8]) = (0x009b_30d0, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x40, 0x4c, 0x8b, 0x39, 0x48, 0x89, 0xd6, 0x48, 0x89, 0xcf]);
    const DEFAULT_TABLE: u32 = 0x0ab4_44d8;
    /// How long the phone may take to go away after the exit message, and how old (ticks) a selection may be when
    /// the tick first sees it (one left over from a paused tick is dropped).
    const CLOSE_MS: u64 = 3000;
    const FRESH_TICKS: u32 = 2;
    /// Ticks after `open_menu` when the store must be open (Z-ROX handles the request after this tick).
    const OPEN_TICKS: u32 = 2;
    /// `mov rax, [rip+0x5953881]; ret` at 0x1444D1120: the queue manager's getter; the pointer lives at QUEUE_MGR.
    const QUEUE_GETTER: (u32, [u8; 8]) = (0x044d_1120, [0x48, 0x8b, 0x05, 0x81, 0x38, 0x95, 0x05, 0xc3]);
    const QUEUE_MGR: u32 = 0x09e2_49a8;
    /// `mov rdx, [rip+0x6701270]` and `lea r8, [rdx+0x1fffff]` in REGISTER_OBJECT's handler: the nursery start global.
    const NURSERY_SITES: [(u32, [u8; 7]); 2] = [
        (0x044c_cf01, [0x48, 0x8b, 0x15, 0x70, 0x12, 0x70, 0x06]),
        (0x044c_cf0c, [0x4c, 0x8d, 0x82, 0xff, 0xff, 0x1f, 0x00]),
    ];
    const NURSERY_START: u32 = 0x0abc_e178;
    const MAX_GROUPS: u32 = 256;
    const MAX_CAP: u32 = 4096;
    const GROUP: usize = 0x210;
    const LINES_PER_TICK: u32 = 100;
    const MAX_ITEMS: u32 = 64;
    const WATCH_MS: u64 = 120_000;
    /// Without any phone-out, the run ends this long after the first tick with a player.
    const NO_PHONE_MS: u64 = 150_000;

    struct Hook {
        name: &'static str,
        rva: u32,
        bytes: &'static [u8],
        f: *const c_void,
        orig: &'static AtomicUsize,
    }
    static ORIG: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

    /// Off for the session (a failed check); the hooks pass through.
    static OFF: AtomicBool = AtomicBool::new(false);
    /// The hooks record (stage a2 with every hook in).
    static RECORDING: AtomicBool = AtomicBool::new(false);
    /// The tile and the selection are on: the one flag both the tick and the detours follow (set by `configure`,
    /// confirmed by `start`, cleared for the session by an unsafe state). BUSY: the peek detour is in the tile's code
    /// (also keeps our own append out of the appended count); TICK counts mod ticks for `Fill`.
    static TILE: AtomicBool = AtomicBool::new(false);
    /// TILE is final for the session: `configure` left it off, or `start` has run (before that TILE is only the wish).
    static DECIDED: AtomicBool = AtomicBool::new(false);
    static BUSY: AtomicBool = AtomicBool::new(false);
    static TICK: AtomicU32 = AtomicU32::new(0);
    /// Our tile was selected (at tick SELECTED_AT); the tick opens the store once the phone is away. STORE: the store
    /// can open this run (shop.rs `active`, copied at configure for the detour's thread).
    static SELECTED: AtomicBool = AtomicBool::new(false);
    static SELECTED_AT: AtomicU32 = AtomicU32::new(0);
    static STORE: AtomicBool = AtomicBool::new(false);
    /// Stage D: STYLED, our picture and label on the tile; NAME, the name under the grid (its text detour is in and
    /// no check failed); NAMES counts the writes, for stage a2's dump.
    static STYLED: AtomicBool = AtomicBool::new(false);
    static NAME_ON: AtomicBool = AtomicBool::new(false);
    static NAMES: AtomicU32 = AtomicU32::new(0);
    /// Stage a2: landings of our tile and the index of the last one, for the tick's dump after the append.
    static LANDINGS: AtomicU32 = AtomicU32::new(0);
    static LANDED_AT: AtomicU32 = AtomicU32::new(0);
    /// The class instance sizes were logged (once per session, when the gate first passes).
    static SIZES_SAID: AtomicBool = AtomicBool::new(false);
    static PEEKS: AtomicU32 = AtomicU32::new(0);
    static PEEK_HITS: AtomicU32 = AtomicU32::new(0);
    static PEEK_SCRIPT: AtomicU32 = AtomicU32::new(0);
    static APPENDS: AtomicU32 = AtomicU32::new(0);
    static CLEARS: AtomicU32 = AtomicU32::new(0);
    /// The home grid's last event: the tick of its last append, and whether a clear came after it (`Fill`).
    static APPEND_TICK: AtomicU32 = AtomicU32::new(0);
    static CLEARED: AtomicBool = AtomicBool::new(false);
    static GRID_HOME: AtomicUsize = AtomicUsize::new(0);
    static REGS: AtomicU32 = AtomicU32::new(0);
    static REG_HOME: AtomicUsize = AtomicUsize::new(0);
    static TEXT: AtomicU32 = AtomicU32::new(0);

    struct Chan {
        key: u32,
        cap: u32,
        buf: usize,
        next: u32,
        head: u32,
        count: u32,
    }

    struct State {
        probe: bool,
        /// Our selection was acted on then; the store opens once the phone is away.
        closing: Option<u64>,
        /// The tick `open_menu` was asked at; OPEN_TICKS later the store must be open.
        opening: Option<u32>,
        a2: bool,
        app: u32,
        started: bool,
        nursery: usize,
        chans: Vec<Chan>,
        rule: Rule,
        cell_entries: u32,
        phone_since: u64,
        player_since: u64,
        done: bool,
        /// The last queue summary logged, and whether this tick's scan found a CELLPHONE slot.
        queue_seen: String,
        cell_slot: bool,
        cell_absent: bool,
        seen_appends: u32,
        fill_pending: bool,
        fills: u32,
        landings: u32,
        last_home: usize,
        script_logged: bool,
        regs_logged: u32,
        names: u32,
        budget: u32,
        dropped: u32,
    }

    struct Slot(UnsafeCell<Option<State>>);
    unsafe impl Sync for Slot {}
    static STATE: Slot = Slot(UnsafeCell::new(None));

    fn state() -> &'static mut Option<State> {
        // SAFETY: home thread only.
        unsafe { &mut *STATE.0.get() }
    }

    fn readable(addr: usize, len: usize) -> bool {
        addr != 0 && zrox_rt::sys::query(addr).is_some_and(|r| r.readable() && addr + len <= r.base + r.size)
    }

    fn rd<T: Copy>(addr: usize) -> Option<T> {
        // SAFETY: the OS reports the whole range readable.
        readable(addr, core::mem::size_of::<T>()).then(|| unsafe { read_volatile(addr as *const T) })
    }

    fn code_is(rva: u32, bytes: &[u8]) -> bool {
        // SAFETY: inside the mapped game image (the patcher only links this mod into 1.0.2.1).
        (0..bytes.len()).all(|i| unsafe { read_volatile((game_addr(rva) + i) as *const u8) } == bytes[i])
    }

    /// The class type of the object at `obj` (class pointer at +0, type at class+0x18).
    fn class_type(obj: usize) -> Option<u32> {
        rd::<usize>(obj).and_then(|c| rd::<u32>(c + 0x18))
    }

    impl State {
        fn line(&mut self) -> bool {
            if self.budget == 0 {
                self.dropped += 1;
                return false;
            }
            self.budget -= 1;
            true
        }

        fn fail(&mut self, check: &str) {
            OFF.store(true, Relaxed);
            log!("larp-fpv: phoneapp: off: {check} failed");
        }
    }

    /// Reads FPVHOST_PHONE_APP once while the mod registers (after shop::configure): inert with the shop off and the
    /// variable unset.
    pub fn configure() {
        let v = zrox_rt::win32::env_var("FPVHOST_PHONE_APP").unwrap_or_default();
        let words: Vec<&str> = v.split(',').map(str::trim).filter(|w| !matches!(*w, "" | "0")).collect();
        let mut app = OUR_APP;
        for h in words.iter().filter_map(|w| w.strip_prefix("app=")) {
            match u32::from_str_radix(h.trim_start_matches("0x"), 16) {
                Ok(id) => app = id,
                Err(_) => log!("larp-fpv: phoneapp: app {h:?} ignored (hex)"),
            }
        }
        let has = |w: &str| words.contains(&w);
        let a2 = has("a2");
        let probe = a2 || has("a1");
        let tile = (crate::shop::active() || has("tile")) && !has("notile");
        DECIDED.store(!tile, Relaxed);
        if !probe && !tile {
            return;
        }
        let styled = tile && !has("plain");
        log!("larp-fpv: phoneapp: on ({}), probe {}, tile {tile} (id {OUR_APP:#010x}), stage D {styled}, probe app {app:#010x}", v.trim(), if a2 { "a2" } else if probe { "a1" } else { "off" });
        TILE.store(tile, Relaxed);
        STYLED.store(styled, Relaxed);
        STORE.store(crate::shop::active(), Relaxed);
        *state() = Some(State {
            probe,
            closing: None,
            opening: None,
            a2,
            app,
            started: false,
            nursery: 0,
            chans: Vec::new(),
            rule: Rule::default(),
            cell_entries: 0,
            phone_since: 0,
            player_since: 0,
            done: false,
            queue_seen: String::new(),
            cell_slot: false,
            cell_absent: false,
            seen_appends: 0,
            fill_pending: false,
            fills: 0,
            landings: 0,
            last_home: 0,
            script_logged: false,
            regs_logged: 0,
            names: 0,
            budget: 0,
            dropped: 0,
        });
    }

    /// Whether the Drone Store tile works this session: None until `start` has run (the first ticks), then true only
    /// with its checks passed and its detours in, false from configure (no tile) or any session-off on.
    pub fn tile_available() -> Option<bool> {
        DECIDED.load(Relaxed).then(|| TILE.load(Relaxed))
    }

    /// One mod tick (lib.rs).
    pub fn tick(game: &Game<'_>) {
        let Some(s) = state().as_mut() else { return };
        TICK.fetch_add(1, Relaxed);
        if !s.started {
            s.started = true;
            start(game, s);
            DECIDED.store(true, Relaxed);
        }
        if TILE.load(Relaxed) {
            select(game, s);
        }
        if !s.probe || OFF.load(Relaxed) || s.done {
            return;
        }
        s.budget = LINES_PER_TICK;
        if s.dropped > 0 {
            log!("larp-fpv: phoneapp: {} lines not logged (rate limit)", s.dropped);
            s.dropped = 0;
        }
        if s.nursery == 0 && NURSERY_SITES.iter().all(|(rva, b)| code_is(*rva, b)) {
            s.nursery = rd::<usize>(game_addr(NURSERY_START)).unwrap_or(0);
            if s.nursery != 0 {
                log!("larp-fpv: phoneapp: nursery {:#x}..{:#x}", s.nursery, s.nursery + NURSERY_SIZE);
            }
        }
        read_queue(s);
        if OFF.load(Relaxed) {
            return;
        }
        if RECORDING.load(Relaxed) {
            report_hooks(s);
        }
        let now = game.now_ms();
        let player = game.player().is_ok();
        if s.player_since == 0 && player {
            s.player_since = now;
        }
        let out = player && phone_out(game);
        let absent = out && !s.cell_slot;
        if absent && !s.cell_absent && s.line() {
            log!("larp-fpv: phoneapp: phone out but the queue has no CELLPHONE slot");
        }
        s.cell_absent = absent;
        if s.phone_since == 0 && out {
            s.phone_since = now;
            log!("larp-fpv: phoneapp: phone out");
        }
        let why = if s.phone_since != 0 && now >= s.phone_since + WATCH_MS {
            ""
        } else if s.phone_since == 0 && s.player_since != 0 && now >= s.player_since + NO_PHONE_MS {
            "no_phone_out_150s "
        } else {
            return;
        };
        s.done = true;
        let stage = if RECORDING.swap(false, Relaxed) { "a2" } else { "a1" }; // the hooks stop recording here
        log!(
            "larp-fpv: phoneapp: DONE {stage} {why}cellphone_entries={} fills={} appends={} clears={} peeks={} peek_hits={} registers={}",
            s.cell_entries,
            s.fills,
            APPENDS.load(Relaxed),
            CLEARS.load(Relaxed),
            PEEKS.load(Relaxed),
            PEEK_HITS.load(Relaxed),
            REGS.load(Relaxed)
        );
    }

    /// The first tick: the checks and the detours.
    fn start(game: &Game<'_>, s: &mut State) {
        if s.probe && !code_is(QUEUE_GETTER.0, QUEUE_GETTER.1.as_slice()) {
            s.fail("queue getter bytes at 0x1444D1120");
        }
        let mut tile = TILE.swap(false, Relaxed); // on again only once its detours are in
        if tile {
            let missing = [
                (!crate::peds::checked(game, NOTIFY_APPENDED), "NOTIFY_ARRAY_APPENDED handler"),
                (!code_is(NEW.0, NEW.1), "new() bytes"),
                (!code_is(ARRAY_STORE.0, ARRAY_STORE.1), "array store bytes"),
                (!code_is(BARRIER.0, BARRIER.1), "array store barrier bytes"),
                // Without them the store's wait for the phone to go away can never end: off before any rewrite.
                (STORE.load(Relaxed) && !(crate::peds::checked(game, PHONE_STATE) && crate::peds::checked(game, PHONE_ACTIVE)), "phone state handlers"),
            ];
            if let Some((_, what)) = missing.iter().find(|m| m.0) {
                log!("larp-fpv: phoneapp: tile off: {what} not as on 1.0.2.1");
                tile = false;
            }
        }
        if !(s.a2 || tile) {
            return;
        }
        game.command_count(); // build Z-ROX's command index while the text handler's bytes are still the game's
        // The text handler can also run outside the script lock: a small residual race, as camera_guard accepts.
        let all = zrox_rt::engine::script_locked(|| install_hooks(if s.a2 { &[0, 1, 2, 3, 4] } else { &[0, 1, 2] }));
        if !all && tile {
            log!("larp-fpv: phoneapp: tile off: its detours are not in");
            tile = false;
        }
        RECORDING.store(all && s.a2, Relaxed);
        TILE.store(all && tile, Relaxed);
        if tile && STYLED.load(Relaxed) {
            // Our label must be no label of the game's (else it would read our text there too).
            let name = if !crate::peds::checked(game, NOTIFY_FIELD) {
                log!("larp-fpv: phoneapp: name off: NOTIFY_FIELD_CHANGED handler not as on 1.0.2.1");
                false
            } else if !TEXT_LOCK_SITES.iter().all(|(rva, b)| code_is(*rva, b)) {
                log!("larp-fpv: phoneapp: name off: the text lock sites are not as on 1.0.2.1");
                false
            } else if !code_is(TABLE_SET.0, TABLE_SET.1) {
                log!("larp-fpv: phoneapp: name off: the table handle setter is not as on 1.0.2.1");
                false
            } else if let Some(t) = game.text(LABEL) {
                log!("larp-fpv: phoneapp: name off: label {LABEL:#010x} is the game's ({t:?})");
                false
            } else {
                // SAFETY: the game's own recursive lock functions (patcher-verified sites) on the lock checked above.
                let enter: extern "C" fn(usize) = unsafe { core::mem::transmute(game_addr(LOCK_ENTER.rva)) };
                let leave: extern "C" fn(usize) = unsafe { core::mem::transmute(game_addr(LOCK_LEAVE.rva)) };
                enter(game_addr(TEXT_LOCK));
                let ok = install_hooks(&[5]);
                leave(game_addr(TEXT_LOCK));
                ok
            };
            NAME_ON.store(name, Relaxed);
            if name {
                log!("larp-fpv: phoneapp: name on: label {LABEL:#010x} reads {:?}; picture {ICON:#018x}", game.text(LABEL));
            }
        }
    }

    /// _GET_MOBILE_PHONE_STATE_FOR_PED of the player (None: the handler is not the listed one).
    fn phone_state(game: &Game<'_>) -> Option<i32> {
        if !crate::peds::checked(game, PHONE_STATE) {
            return None;
        }
        let mut a = zrox::commands::Args::new();
        a.handle(zrox::commands::player_ped(game));
        // SAFETY: (Ped) -> int; checked handler.
        unsafe { game.call_by_hash(PHONE_STATE.0, &a, 1) }.map(|r| r.i32())
    }

    /// The phone is out (state 9; _IS_PED_MOBILE_PHONE_ACTIVE is true only while it comes out).
    fn phone_out(game: &Game<'_>) -> bool {
        phone_state(game) == Some(PHONE_OUT)
    }

    /// Stage C in the tick: our tile was selected, so B closes the phone the way the player would, and once it is
    /// away the store opens.
    fn select(game: &Game<'_>, s: &mut State) {
        let (now, tick) = (game.now_ms(), TICK.load(Relaxed));
        if let Some(at) = s.opening {
            if tick.wrapping_sub(at) < OPEN_TICKS {
                return;
            }
            s.opening = None;
            // Z-ROX's open_menu reports nothing: a handler error (the shop without a readable record) or a menu that
            // cannot be shown leaves the menu closed, with a `menu:` line of its own.
            if !game.menu_open() {
                TILE.store(false, Relaxed);
                log!("larp-fpv: phoneapp: tile off: the store did not open after a selection (see the `menu:` line); the detours pass through for the rest of the session");
                return;
            }
        }
        // The detour already turned the selection into the exit message (the phone was out: its home grid sent it);
        // here only a selection the tick sees late is dropped, as the phone may have been closed and reopened since.
        if SELECTED.swap(false, Relaxed) && s.closing.is_none() {
            let age = TICK.load(Relaxed).wrapping_sub(SELECTED_AT.load(Relaxed));
            if age > FRESH_TICKS {
                log!("larp-fpv: phoneapp: our tile's selection is {age} ticks old: dropped, no store");
            } else {
                s.closing = Some(now);
            }
        }
        let Some(since) = s.closing else { return };
        // The shop's watch (shop::tick runs after this tick, so it reads as of the previous tick).
        match crate::shop::phone_out() {
            Some(true) if now < since + CLOSE_MS => {}
            Some(true) => {
                s.closing = None;
                log!("larp-fpv: phoneapp: the phone was still out {CLOSE_MS} ms after the exit message: store not opened");
            }
            None => {
                s.closing = None;
                TILE.store(false, Relaxed);
                log!("larp-fpv: phoneapp: tile off: the phone state cannot be read, so the store can never open after a selection; the detours pass through for the rest of the session");
            }
            Some(false) => {
                s.closing = None;
                log!("larp-fpv: phoneapp: phone away {} ms after the exit message: store asked to open", now - since);
                game.open_menu();
                s.opening = Some(tick);
            }
        }
    }

    /// Copies every new ring entry of every channel under the queue lock, then logs them.
    fn read_queue(s: &mut State) {
        let Some(mgr) = rd::<usize>(game_addr(QUEUE_MGR)) else { return s.fail("queue manager pointer") };
        s.cell_slot = false;
        if mgr == 0 {
            return note_queue(s, String::from("mgr=0")); // the UI is not up yet
        }
        if !readable(mgr, 0x38) {
            return s.fail("queue manager");
        }
        // SAFETY: the game's own recursive lock functions (patcher-verified sites), on the lock the queue code takes.
        let enter: extern "C" fn(usize) = unsafe { core::mem::transmute(game_addr(LOCK_ENTER.rva)) };
        let leave: extern "C" fn(usize) = unsafe { core::mem::transmute(game_addr(LOCK_LEAVE.rva)) };
        let mut new: Vec<(u32, Entry)> = Vec::new();
        let mut slots: Vec<(u32, u32, u32, u32, usize)> = Vec::new();
        let mut seen = String::from("mgr=nonzero ");
        enter(mgr + 8);
        let failed = collect(s, mgr, &mut new, &mut slots, &mut seen);
        leave(mgr + 8);
        if let Err(check) = failed {
            return s.fail(check);
        }
        note_queue(s, seen);
        for (key, cap, count, head, buf) in slots {
            if key == CELLPHONE && s.line() {
                log!("larp-fpv: phoneapp: CELLPHONE slot cap={cap} count={count} head={head} buf={buf:#x}");
            }
            if count == cap && s.line() {
                log!("larp-fpv: phoneapp: chan {key:#010x}({}) ring full (count=cap={cap}): pushes since the last read may be unseen", name(key));
            }
        }
        for (key, e) in new {
            if key != CELLPHONE {
                if s.line() {
                    log!("larp-fpv: phoneapp: chan {key:#010x}({}) type={:#010x}({})", name(key), e.kind, name(e.kind));
                }
                continue;
            }
            s.cell_entries += 1;
            if s.line() {
                log!(
                    "larp-fpv: phoneapp: CELLPHONE entry #{} type={:#010x}({}) index={} param={:#010x}({}) extra={:#x}",
                    s.cell_entries,
                    e.kind,
                    name(e.kind),
                    e.index,
                    e.param,
                    name(e.param),
                    e.extra
                );
            }
            if s.rule.step(&e, s.app) && s.line() {
                log!("larp-fpv: phoneapp: rule: selection of app {:#010x} (the store would open)", s.app);
            }
        }
    }

    /// Logs what the queue reader sees, when it changed.
    fn note_queue(s: &mut State, seen: String) {
        if seen != s.queue_seen {
            if s.line() {
                log!("larp-fpv: phoneapp: queue {seen}");
            }
            s.queue_seen = seen;
        }
    }

    /// Under the queue lock: the bounded scan of the channel map (see the notes for the layout).
    fn collect(
        s: &mut State,
        mgr: usize,
        new: &mut Vec<(u32, Entry)>,
        slots: &mut Vec<(u32, u32, u32, u32, usize)>,
        seen: &mut String,
    ) -> Result<(), &'static str> {
        let groups = rd::<u32>(mgr + 0x28).ok_or("queue group count")?;
        let table = rd::<usize>(mgr + 0x30).ok_or("queue table pointer")?;
        if groups == 0 {
            seen.push_str("groups=0");
            return Ok(());
        }
        if groups > MAX_GROUPS || !readable(table, groups as usize * GROUP) {
            return Err("queue table");
        }
        let (mut with_cap, mut list) = (0, String::new());
        for g in 0..groups as usize {
            for i in 0..16 {
                // SAFETY: inside the table checked above.
                let ctrl = unsafe { read_volatile((table + g * GROUP + i) as *const u8) };
                if ctrl & 0x80 != 0 {
                    continue; // empty or deleted
                }
                let slot = table + g * GROUP + 0x10 + i * 0x20;
                // SAFETY: inside the table checked above.
                let (key, cap, count, head, buf) = unsafe {
                    (
                        read_volatile(slot as *const u32),
                        read_volatile((slot + 8) as *const u32),
                        read_volatile((slot + 0xc) as *const u32),
                        read_volatile((slot + 0x10) as *const u32),
                        read_volatile((slot + 0x18) as *const usize),
                    )
                };
                s.cell_slot |= key == CELLPHONE;
                let _ = write!(list, " {key:#010x}({})={cap}/{count}/{head}", name(key));
                if cap == 0 {
                    continue; // a channel that never held a message
                }
                with_cap += 1;
                if cap > MAX_CAP || !readable(buf, cap as usize * 24) {
                    return Err("queue ring buffer");
                }
                let c = match s.chans.iter().position(|c| c.key == key) {
                    Some(at) => &mut s.chans[at],
                    None => {
                        s.chans.push(Chan { key, cap, buf, next: head, head: u32::MAX, count: u32::MAX });
                        s.chans.last_mut().unwrap()
                    }
                };
                if c.cap != cap || c.buf != buf {
                    (c.cap, c.buf, c.next) = (cap, buf, head); // the ring was replaced
                }
                if (c.head, c.count) != (head, count) {
                    (c.head, c.count) = (head, count);
                    slots.push((key, cap, count, head, buf));
                }
                let Some(n) = new_entries(c.next, head, count, cap) else { return Err("queue ring indices") };
                for k in 0..n {
                    let at = (c.next + k) % cap;
                    // SAFETY: inside the ring checked above.
                    let b = unsafe { read_volatile((buf + at as usize * 24) as *const [u8; 24]) };
                    new.push((key, decode(&b)));
                }
                c.next = (c.next + n) % cap;
            }
        }
        let _ = write!(seen, "groups={groups} slots_with_cap={with_cap} slots(cap/count/head):{list}");
        Ok(())
    }

    // --- Stage a2: log-only detours ------------------------------------------------------------------------------

    type Raw = unsafe extern "system" fn(usize, usize, usize, usize) -> usize;

    unsafe fn original(i: usize, a: usize, b: usize, c: usize, d: usize) -> usize {
        let f: Raw = core::mem::transmute(ORIG[i].load(Acquire));
        f(a, b, c, d)
    }

    fn recording() -> bool {
        RECORDING.load(Relaxed) && !OFF.load(Relaxed)
    }

    /// Queue peek implementation (mgr, channel, out) -> bool in al.
    unsafe extern "system" fn h_peek(a: usize, b: usize, c: usize, d: usize) -> usize {
        let r = original(0, a, b, c, d);
        if b as u32 != CELLPHONE {
            return r;
        }
        if TILE.load(Relaxed) && !BUSY.swap(true, Acquire) {
            tile_peek(r as u8 != 0, c);
            BUSY.store(false, Release);
        }
        if recording() {
            PEEKS.fetch_add(1, Relaxed);
            if r as u8 != 0 {
                PEEK_HITS.fetch_add(1, Relaxed);
            }
            if PEEK_SCRIPT.load(Relaxed) == 0 {
                PEEK_SCRIPT.store(zrox_rt::script::current().unwrap_or(u32::MAX), Relaxed);
            }
        }
        r
    }

    /// The home object's field base if `field` is its grid (`home + 0x28`). Unreadable owners are other objects.
    fn grid_home(field: usize) -> Option<usize> {
        let home = field.checked_sub(0x28)?;
        (class_type(home.checked_sub(8)?) == Some(HOME_TYPE)).then_some(home)
    }

    /// `grid_home` without the OS query for the known home's own field (these detours see every array notify of the
    /// game); the address alone is trusted only to be recorded: `append` class-checks home before using it.
    fn home_of(field: usize) -> Option<usize> {
        let known = GRID_HOME.load(Relaxed);
        if known != 0 && field == known + 0x28 {
            return Some(known);
        }
        grid_home(field)
    }

    /// ARRAY_APPENDED implementation (field address).
    unsafe extern "system" fn h_app(a: usize, b: usize, c: usize, d: usize) -> usize {
        if (recording() || TILE.load(Relaxed)) && !BUSY.load(Relaxed) {
            if let Some(home) = home_of(a) {
                GRID_HOME.store(home, Relaxed);
                APPEND_TICK.store(TICK.load(Relaxed), Relaxed);
                CLEARED.store(false, Relaxed);
                APPENDS.fetch_add(1, Release);
            }
        }
        original(1, a, b, c, d)
    }

    /// ARRAY_CLEARED implementation (field address).
    unsafe extern "system" fn h_clr(a: usize, b: usize, c: usize, d: usize) -> usize {
        if (recording() || TILE.load(Relaxed)) && !BUSY.load(Relaxed) {
            if let Some(home) = home_of(a) {
                GRID_HOME.store(home, Relaxed);
                CLEARED.store(true, Relaxed);
                CLEARS.fetch_add(1, Relaxed);
            }
        }
        original(2, a, b, c, d)
    }

    /// REGISTER_OBJECT implementation (name, &object).
    unsafe extern "system" fn h_reg(a: usize, b: usize, c: usize, d: usize) -> usize {
        if recording() && a as u32 == HOME_NAME {
            if let Some(obj) = rd::<usize>(b) {
                if class_type(obj) == Some(HOME_TYPE) {
                    REG_HOME.store(obj + 8, Relaxed);
                    REGS.fetch_add(1, Relaxed);
                }
            }
        }
        original(3, a, b, c, d)
    }

    /// CREATE_LOCALIZED_TEXT handler (native call context: argument array at +0).
    unsafe extern "system" fn h_text(a: usize, b: usize, c: usize, d: usize) -> usize {
        if recording() {
            // Read the way the handler itself reads them; no query on this hot path.
            let args = read_volatile(a as *const usize);
            if args != 0 {
                for k in 0..3 {
                    let v = read_volatile((args + 8 * k) as *const u64) as u32;
                    if HEADER_TEXTS.contains(&v) {
                        TEXT.store(v, Relaxed);
                    }
                }
            }
        }
        original(4, a, b, c, d)
    }

    // --- Stage D: our name's text --------------------------------------------------------------------------------

    /// A text entry as the game's text lookup returns it: a table whose slot 1 `(entry, int, record)` puts the text's
    /// address at record + 0x18 (0x14375D2B3 reads it from there), as VISE's TextHook answers.
    #[repr(C)]
    struct TextEntry {
        vtable: &'static [unsafe extern "system" fn(usize, i32, usize) -> bool; 6],
        text: *const u8,
    }
    unsafe impl Sync for TextEntry {}
    unsafe extern "system" fn entry_text(_: usize, _: i32, record: usize) -> bool {
        if record == 0 {
            return false;
        }
        core::ptr::write_volatile((record + 0x18) as *mut *const u8, NAME.as_ptr());
        true
    }
    unsafe extern "system" fn entry_other(_: usize, _: i32, _: usize) -> bool {
        false
    }
    static ENTRY_TABLE: [unsafe extern "system" fn(usize, i32, usize) -> bool; 6] = [entry_other, entry_text, entry_other, entry_other, entry_other, entry_other];
    static ENTRY: TextEntry = TextEntry { vtable: &ENTRY_TABLE, text: NAME.as_ptr() };

    /// The game's text lookup (table*, label, exact, table_found*) -> entry: ours for LABEL, the game's otherwise.
    unsafe extern "system" fn h_lookup(a: usize, b: usize, c: usize, d: usize) -> usize {
        // Only while the default handle is ours: else the setter would take a reference on table index 0xFFFFFFFE.
        if b as u32 == LABEL && NAME_ON.load(Relaxed) && rd::<u64>(game_addr(DEFAULT_TABLE)) == Some(TEXT_ANY_TABLE) {
            if a != 0 {
                core::ptr::write_volatile(a as *mut u64, TEXT_ANY_TABLE); // raw, as the original (0x143758257)
            }
            if d != 0 {
                // `d` may hold a counted handle: the game's setter releases it (the text lock it takes is held).
                let set: extern "C" fn(usize, u64, u32) = core::mem::transmute(game_addr(TABLE_SET.0));
                set(d, TEXT_ANY_TABLE, 0);
            }
            return &ENTRY as *const TextEntry as usize;
        }
        original(5, a, b, c, d)
    }

    /// The name under the grid, as the script's setter 0x16991 does it for an app it knows: +0x90 shown, notify;
    /// +0x44 and +0x48 (narration) the label, notify +0x48 then +0x44. On the cellphone script's thread, BUSY held.
    fn write_name() -> Result<(), &'static str> {
        let home = GRID_HOME.load(Relaxed);
        if home.checked_sub(8).and_then(class_type) != Some(HOME_TYPE) {
            return Err("home class check");
        }
        write(home + 0x90, 1u8)?;
        notify(NOTIFY_FIELD, home + 0x90);
        write(home + 0x44, LABEL)?;
        write(home + 0x48, LABEL)?;
        notify(NOTIFY_FIELD, home + 0x48);
        notify(NOTIFY_FIELD, home + 0x44);
        NAMES.fetch_add(1, Release);
        Ok(())
    }

    // --- Stage B and C: the tile, on the cellphone script's thread ----------------------------------------------

    /// The peek detour's own state: touched only under BUSY.
    struct HookState {
        fill: Fill,
        rule: Rule,
        name: Name,
        refusals: Refusals,
        focus_log: Option<u32>,
        select_log: Option<u32>,
    }
    struct HookSlot(UnsafeCell<HookState>);
    unsafe impl Sync for HookSlot {}
    static HOOK: HookSlot = HookSlot(UnsafeCell::new(HookState {
        fill: Fill { appends: 0, handled: 0, noted: 0 },
        rule: Rule { focused: false },
        name: Name { pending: None },
        refusals: Refusals(0),
        focus_log: None,
        select_log: None,
    }));

    /// Called by the peek detour for the CELLPHONE channel, BUSY held: the entry for the rule, then the append.
    unsafe fn tile_peek(got: bool, out: usize) {
        let h = &mut *HOOK.0.get();
        let tick = TICK.load(Relaxed);
        // The script handled the previous entry since the last peek: if it was our focus, the name is ours to set.
        if h.name.due(APPENDS.load(Acquire), CLEARED.load(Relaxed)) && NAME_ON.load(Relaxed) {
            if let Err(why) = write_name() {
                NAME_ON.store(false, Relaxed);
                log!("larp-fpv: phoneapp: name off: {why} failed; the tile stays, without a name");
            }
        }
        if got && out != 0 {
            // The peek just wrote these 24 bytes.
            let b = read_volatile(out as *const [u8; 24]);
            let e = decode(&b);
            if e.kind == ITEM_FOCUSED && e.param == OUR_APP && due(&mut h.focus_log, tick) {
                log!("larp-fpv: phoneapp: our tile focused (index {})", e.index);
            }
            h.name.entry(&e, APPENDS.load(Acquire));
            let ours = h.rule.step(&e, OUR_APP);
            // The home grid just sent this selection, so the phone is out: the rewrite is the act of closing it.
            let outcome = match exit_entry(&b, ours, STORE.load(Relaxed)) {
                None if !ours => None,
                None => Some("the shop is off this run: entry left as it is, no store"),
                Some(_) if !writable(out, 24) => Some("the entry is not writable: left as it is, no store"),
                Some(x) => {
                    // SAFETY: the OS reports [out, out + 24) writable; only the parameter changes.
                    core::ptr::write_volatile((out + 8) as *mut [u8; 4], [x[8], x[9], x[10], x[11]]);
                    SELECTED_AT.store(tick, Relaxed);
                    SELECTED.store(true, Relaxed);
                    Some("handed to the script as TEMP_EXIT_SCREEN; the store opens once the phone is away")
                }
            };
            if let Some(what) = outcome {
                if due(&mut h.select_log, tick) {
                    log!("larp-fpv: phoneapp: our tile selected ({}, index {}): {what}", name(e.param), e.index);
                }
            }
        }
        let appends = APPENDS.load(Acquire);
        match h.fill.step(appends, APPEND_TICK.load(Relaxed), CLEARED.load(Relaxed), tick) {
            Step::Wait => {}
            Step::Missed => log!("larp-fpv: phoneapp: tile: no append within {STALE_TICKS} ticks of the fill's last one; not added this time"),
            Step::Cleared => log!("larp-fpv: phoneapp: tile: the grid was cleared after its fill; not added this time"),
            Step::Append => match append() {
                Ok(added) => {
                    h.fill.done();
                    match added {
                        Added::Landed(count) => {
                            h.refusals.on_grid();
                            log!("larp-fpv: phoneapp: tile landed, count {count} -> {}", count + 1);
                            LANDED_AT.store(count, Relaxed);
                            LANDINGS.fetch_add(1, Release);
                        }
                        Added::There => h.refusals.on_grid(),
                        Added::Young => {}
                    }
                }
                Err(Stop::Retry(why)) => {
                    if h.fill.first_retry() {
                        log!("larp-fpv: phoneapp: tile: retry: {why}; trying again at the next peek");
                    }
                }
                Err(Stop::Skip(why)) => {
                    h.fill.done();
                    log!("larp-fpv: phoneapp: tile: skipped: {why}; not added for this fill");
                    if h.refusals.refused() {
                        TILE.store(false, Relaxed);
                        log!("larp-fpv: phoneapp: tile off: refused on {REFUSALS_OFF} fills in a row, the store cannot be reached; the detours pass through for the rest of the session");
                    }
                }
                Err(Stop::Off(why)) => {
                    h.fill.done();
                    TILE.store(false, Relaxed);
                    log!("larp-fpv: phoneapp: tile off: {why} failed; the detours pass through for the rest of the session");
                }
            },
        }
    }

    /// How an append ended without a Stop: ours landed (count before), ours is already there, or home is young.
    enum Added {
        Landed(u32),
        There,
        Young,
    }

    /// Why the append did not land.
    enum Stop {
        /// Nothing to do now (no write); the same fill is tried again at a later peek.
        Retry(&'static str),
        /// A lasting refusal: our knowledge of the grid does not fit this fill (no write); the next fill tries again,
        /// and REFUSALS_OFF of them in a row switch the tile off (`Refusals`).
        Skip(&'static str),
        /// Unsafe: the tile is off for the session.
        Off(&'static str),
    }

    impl From<&'static str> for Stop {
        fn from(why: &'static str) -> Self {
            Stop::Off(why)
        }
    }

    /// The grid as read from home: (list, storage, count, changes, length, room), checked.
    struct Grid {
        list: usize,
        storage: usize,
        count: u32,
        changes: u32,
        length: u32,
        room: u32,
    }

    /// The grid, checked. A header that is not append-ready (count 0 between the script's clear and its appends, or
    /// out of bounds) is a Retry; anything unreadable or a home of another class is Off.
    fn grid(home: usize) -> Result<Grid, Stop> {
        if home.checked_sub(8).and_then(class_type) != Some(HOME_TYPE) {
            return Err(Stop::Off("home class check"));
        }
        let list = rd::<usize>(home + 0x28).ok_or("grid list read")?;
        let storage = rd::<usize>(list + 8).ok_or("grid storage read")?;
        let (Some(count), Some(changes), Some(length), Some(room)) = (rd::<u32>(list + 0x10), rd::<u32>(list + 0x14), rd::<u32>(storage + 8), rd::<u32>(storage + 0xc)) else {
            return Err(Stop::Off("grid header read"));
        };
        if !grid_ok(count, length, room) {
            return Err(Stop::Retry("grid header not append-ready (count 0 or out of bounds)"));
        }
        if !readable(storage + 0x28, room as usize * 8) {
            return Err(Stop::Off("grid storage read"));
        }
        Ok(Grid { list, storage, count, changes, length, room })
    }

    /// The grid again after a call that may allocate: anything but the same count, append-ready, is unsafe now.
    fn grid_again(home: usize, count: u32, step: &'static str) -> Result<Grid, Stop> {
        match grid(home) {
            Ok(g) if g.count == count => Ok(g),
            Ok(_) | Err(Stop::Retry(_)) => Err(Stop::Off(step)),
            Err(e) => Err(e),
        }
    }

    /// The wrapper at grid index `i` and its item, both class-checked: (wrapper, wrapper class, item). A class that is
    /// not the expected one is a Skip (our knowledge of the grid is wrong), an unreadable pointer Off.
    fn element(g: &Grid, i: u32) -> Result<(usize, usize, usize), Stop> {
        let w = rd::<usize>(g.storage + 0x28 + 8 * i as usize).ok_or("grid element read")?;
        let wclass = rd::<usize>(w).ok_or("wrapper read")?;
        if rd::<u32>(wclass + 0x18).ok_or("wrapper class read")? != WRAPPER_TYPE {
            return Err(Stop::Skip("wrapper class check failed"));
        }
        let item = rd::<usize>(w + 8).ok_or("wrapper item read")?;
        if class_type(item).ok_or("item class read")? != ITEM_TYPE {
            return Err(Stop::Skip("item class check failed"));
        }
        if !readable(item + 8, FIELDS) {
            return Err(Stop::Off("item fields read"));
        }
        Ok((w, wclass, item))
    }

    fn writable(addr: usize, len: usize) -> bool {
        zrox_rt::sys::query(addr).is_some_and(|r| r.writable() && addr + len <= r.base + r.size)
    }

    fn write<T: Copy>(addr: usize, v: T) -> Result<(), &'static str> {
        if !writable(addr, core::mem::size_of::<T>()) {
            return Err("write range check");
        }
        // SAFETY: the OS reports the range writable; every caller class-checked the object first.
        unsafe { core::ptr::write_volatile(addr as *mut T, v) };
        Ok(())
    }

    /// `new(&out, class)`: a fresh object of `class` on the script heap of the running script.
    fn new(class: usize) -> Result<usize, &'static str> {
        let mut out = 0usize;
        // SAFETY: bytes checked at start; (void** out, class*), as the script VM calls it.
        let f: extern "C" fn(*mut usize, usize) = unsafe { core::mem::transmute(game_addr(NEW.0)) };
        f(&mut out, class);
        if out == 0 { Err("allocation") } else { Ok(out) }
    }

    fn notify(handler: (u64, usize), field: usize) {
        let mut a = zrox::commands::Args::new();
        a.u64(field as u64);
        // SAFETY: checked handler (hash and RVA) at start; it takes the field's address, as the script passes it.
        unsafe { zrox_rt::command::invoke(game_addr(handler.1 as u32), &a, 0) };
    }

    /// The append (notes section 3): Added, or a Stop as above. Nothing is committed before the count write; the
    /// parked wrapper past the count is harmless.
    fn append() -> Result<Added, Stop> {
        let home = GRID_HOME.load(Relaxed);
        let young = rd::<usize>(game_addr(NURSERY_START)).ok_or("young start read")?;
        if in_nursery(home, young) {
            log!("larp-fpv: phoneapp: tile: home {home:#x} is young (it may move): not added this time");
            return Ok(Added::Young);
        }
        let g = grid(home)?;
        let mut items = Vec::new();
        for i in 0..g.count {
            let (_, wclass, item) = element(&g, i)?;
            if rd::<u32>(item + 8) == Some(OUR_APP) {
                log!("larp-fpv: phoneapp: tile already in the grid at {i} (count {})", g.count);
                return Ok(Added::There);
            }
            items.push((rd::<u32>(wclass + 0x6c).ok_or("wrapper flags read")?, rd::<u64>(item + 0x10).ok_or("item icon read")?));
        }
        if g.count >= g.room {
            return Err(Stop::Skip("grid full"));
        }
        let t = pick_template(&items).ok_or(Stop::Skip("no usable template"))? as u32;
        let (_, wclass, titem) = element(&g, t)?;
        let iclass = rd::<usize>(titem).ok_or("item class read")?;
        let (isz, wsz) = (rd::<u16>(iclass + 0x70).ok_or("item class size read")?, rd::<u16>(wclass + 0x70).ok_or("wrapper class size read")?);
        if !sizes_ok(isz, wsz) {
            log!("larp-fpv: phoneapp: tile: refused: instance sizes item {isz:#x} wrapper {wsz:#x} are not the layout this code writes (item 0x18, wrapper 0xc..=0x10)");
            return Err(Stop::Skip("instance size gate"));
        }
        if !SIZES_SAID.swap(true, Relaxed) {
            log!("larp-fpv: phoneapp: tile: instance sizes item {isz:#x} wrapper {wsz:#x} (the gate passed)");
        }
        let count = g.count;

        // The wrapper first, parked past the count (invisible) with the game's own store and barrier.
        let w = new(wclass)?;
        // `new` does not clear the payload (bump allocator 0x144F67640, no constructor for this class: flags byte
        // +0x6D has no 0x40), so the item reference is null before the collector can see the wrapper in the array.
        if rd::<usize>(w) != Some(wclass) {
            return Err(Stop::Off("new wrapper class check"));
        }
        write(w + 8, 0usize)?;
        let g = grid_again(home, count, "grid count after the wrapper's allocation")?;
        // The store's reference path (element type flags `& 0x1c == 0`) is the one that stores a pointer.
        let kind = rd::<usize>(g.storage + 0x20).and_then(|t| rd::<u32>(t + 0x6c)).ok_or("grid element type read")?;
        if kind & 0x1c != 0 {
            return Err(Stop::Off("grid element type check"));
        }
        // SAFETY: bytes checked at start; (array, index, value), index < room checked by `grid`.
        let store: extern "C" fn(usize, u32, usize) = unsafe { core::mem::transmute(game_addr(ARRAY_STORE.0)) };
        store(g.storage, count, w);
        write(g.storage + 8, g.length.max(count + 1))?; // the collector scans up to the length

        let item = new(iclass)?;
        let g = grid_again(home, count, "grid count after the item's allocation")?;
        let live = rd::<usize>(g.storage + 0x28 + 8 * count as usize).ok_or("parked wrapper read")?;
        if rd::<usize>(live) != Some(wclass) || class_type(item) != Some(ITEM_TYPE) {
            return Err(Stop::Off("parked wrapper or new item class check"));
        }
        // After the store a changed template means the grid changed under us: off, never skip.
        let (tw, _, titem) = element(&g, t).map_err(|_| Stop::Off("template after the allocations"))?; // the template again: the allocations may have moved it
        let fields = rd::<[u8; FIELDS]>(titem + 8).ok_or("template fields read")?;
        let word = rd::<u32>(tw + 0x10).ok_or("template word read")?;
        write(item + 8, our_fields(fields, STYLED.load(Relaxed)))?;
        write(live + 8, item)?;
        // Re-read here, after both allocations: a collection in them may have moved the young region.
        let (young, base, cards) = (
            rd::<usize>(game_addr(NURSERY_START)).ok_or("young start read")?,
            rd::<usize>(game_addr(CARD_BASE)).ok_or("card base read")?,
            rd::<usize>(game_addr(CARDS)).ok_or("card table read")?,
        );
        if let Some(c) = card(live + 8, item, young, base) {
            write(cards + c, 1u8)?;
        }
        write(live + 0x10, word)?;

        // Nothing above allocates; the count and our element once more before the count is committed.
        let g = grid_again(home, count, "grid count before the commit")?;
        if !matches!(element(&g, count), Ok((wr, _, it)) if wr == live && it == item && rd::<u32>(it + 8) == Some(OUR_APP)) {
            return Err(Stop::Off("our element check before the count"));
        }
        write(g.storage + 8, g.length.max(count + 1))?;
        write(g.list + 0x10, count + 1)?;
        write(g.list + 0x14, g.changes.wrapping_add(1))?;
        notify(NOTIFY_APPENDED, home + 0x28);
        Ok(Added::Landed(count))
    }

    /// Installs the detours `which` of the list; true if all of them went in.
    fn install_hooks(which: &[usize]) -> bool {
        let list = [
            Hook { name: "peek", rva: 0x0403_5e90, bytes: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d, 0x71, 0x08, 0x49, 0x89, 0xce], f: h_peek as *const c_void, orig: &ORIG[0] },
            Hook { name: "appended", rva: 0x044d_1310, bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x60, 0x48, 0x8d, 0x54, 0x24, 0x20, 0x48, 0xc7, 0x02, 0x00, 0x00, 0x00, 0x00], f: h_app as *const c_void, orig: &ORIG[1] },
            Hook { name: "cleared", rva: 0x05a7_4bb0, bytes: &[0x56, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x54, 0x24, 0x20, 0x48, 0xc7, 0x02, 0x00, 0x00, 0x00, 0x00], f: h_clr as *const c_void, orig: &ORIG[2] },
            Hook { name: "register", rva: 0x059d_4340, bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x70, 0x89, 0x4c, 0x24, 0x2c], f: h_reg as *const c_void, orig: &ORIG[3] },
            Hook { name: "create_text", rva: 0x0375_89b0, bytes: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xce], f: h_text as *const c_void, orig: &ORIG[4] },
            Hook { name: "text_lookup", rva: 0x0375_80d0, bytes: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x78], f: h_lookup as *const c_void, orig: &ORIG[5] },
        ];
        for h in which.iter().map(|&i| &list[i]) {
            // SAFETY: detour_prologue checks the bytes; each list is whole position-independent instructions.
            let r = unsafe { hooks::detour_prologue(hooks::game_base(), SUPPORTED.size_of_image as usize, h.rva, h.bytes, h.f, Some(h.orig)) };
            match r {
                Ok(Some(_)) => log!("larp-fpv: phoneapp: hook {} installed at {:#x}", h.name, h.rva),
                Ok(None) => {
                    log!("larp-fpv: phoneapp: hook {} at {:#x} already redirected by someone else; the hooks stay pass-through", h.name, h.rva);
                    return false;
                }
                Err(e) => {
                    log!("larp-fpv: phoneapp: hook {} at {:#x} failed ({e}); the hooks stay pass-through", h.name, h.rva);
                    return false;
                }
            }
        }
        true
    }

    /// Logs what the hooks recorded; dumps the grid once a fill has settled (appends stopped for a tick).
    fn report_hooks(s: &mut State) {
        let script = PEEK_SCRIPT.load(Relaxed);
        if script != 0 && !s.script_logged {
            s.script_logged = true;
            log!("larp-fpv: phoneapp: peek hook: first CELLPHONE peek on script id {script:#x}");
        }
        let regs = REGS.load(Relaxed);
        if regs != s.regs_logged {
            s.regs_logged = regs;
            let home = REG_HOME.load(Relaxed);
            log!("larp-fpv: phoneapp: register: home {home:#x} (registration {regs}), nursery {}", in_nursery(home, s.nursery));
        }
        let appends = APPENDS.load(Relaxed);
        if appends != s.seen_appends {
            s.seen_appends = appends;
            s.fill_pending = true;
        } else if s.fill_pending {
            s.fill_pending = false;
            dump(s);
        }
        let names = NAMES.load(Acquire);
        if names != s.names {
            s.names = names;
            let home = GRID_HOME.load(Relaxed);
            let (label, narration, shown) = (rd::<u32>(home + 0x44), rd::<u32>(home + 0x48), rd::<u8>(home + 0x90));
            log!("larp-fpv: phoneapp: name #{names} written: home {home:#x} +0x44={label:x?} +0x48={narration:x?} +0x90={shown:?} (ours {LABEL:#010x}, text {:?})", zrox_rt::engine::text(LABEL));
        }
        // The fill's dump is taken before our append: show the grid and our item after it too.
        let landings = LANDINGS.load(Acquire);
        if landings != s.landings {
            s.landings = landings;
            let at = LANDED_AT.load(Relaxed);
            log!("larp-fpv: phoneapp: after our append #{landings} (index {at}):");
            grid_lines(s, GRID_HOME.load(Relaxed), Some(at as usize));
        }
    }

    fn dump(s: &mut State) {
        s.fills += 1;
        let home = GRID_HOME.load(Relaxed);
        let text = TEXT.swap(0, Relaxed);
        let moved = if s.last_home == 0 { "first" } else if s.last_home == home { "no" } else { "yes" };
        s.last_home = home;
        log!(
            "larp-fpv: phoneapp: fill #{} home={home:#x} moved={moved} nursery={} registered_home={:#x} text={text:#010x} clears={} appends={}",
            s.fills,
            in_nursery(home, s.nursery),
            REG_HOME.load(Relaxed),
            CLEARS.load(Relaxed),
            APPENDS.load(Relaxed)
        );
        grid_lines(s, home, None);
    }

    /// The grid line and the item lines (all, or only index `only`).
    fn grid_lines(s: &mut State, home: usize, only: Option<usize>) {
        // Read from the home thread while the script may run: values can be torn, never written.
        let Some(list) = rd::<usize>(home + 0x28) else { return s.fail("grid list pointer") };
        let Some(storage) = rd::<usize>(list + 8) else { return s.fail("grid storage pointer") };
        let (Some(count), Some(changes), Some(length), Some(room)) = (rd::<u32>(list + 0x10), rd::<u32>(list + 0x14), rd::<u32>(storage + 8), rd::<u32>(storage + 0xc)) else {
            return s.fail("grid header");
        };
        log!(
            "larp-fpv: phoneapp: grid list={list:#x} storage={storage:#x} count={count} changes={changes} length={length} room={room} list_nursery={} storage_nursery={}",
            in_nursery(list, s.nursery),
            in_nursery(storage, s.nursery)
        );
        for i in (0..count.min(MAX_ITEMS) as usize).filter(|i| only.is_none_or(|o| o == *i)) {
            let Some(wrapper) = rd::<usize>(storage + 0x28 + 8 * i) else { return s.fail("grid element") };
            let wclass = rd::<usize>(wrapper).unwrap_or(0);
            let (Some(wtype), Some(wflags), Some(item), Some(word)) = (rd::<u32>(wclass + 0x18), rd::<u32>(wclass + 0x6c), rd::<usize>(wrapper + 8), rd::<u64>(wrapper + 0x10)) else {
                return s.fail("grid wrapper");
            };
            let (Some(itype), Some(f)) = (class_type(item), rd::<[u8; 0x13]>(item + 8)) else { return s.fail("grid item") };
            let word32 = |o: usize| u32::from_le_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
            let icon = u64::from(word32(8)) | u64::from(word32(12)) << 32;
            if s.line() {
                log!(
                    "larp-fpv: phoneapp: item {i} wrapper={wrapper:#x} wtype={wtype:#010x} wflags={wflags:#x} word={word:#x} item={item:#x} itype={itype:#010x} id={:#010x}({}) p4={:#010x} icon={icon:#018x} dot={} enabled={} pulse={}",
                    word32(0),
                    name(word32(0)),
                    word32(4),
                    f[0x10],
                    f[0x11],
                    f[0x12]
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: u32, param: u32) -> Entry {
        Entry { kind, index: 0, param, extra: 0 }
    }

    #[test]
    fn decodes_the_24_byte_entry() {
        let mut b = [0u8; 24];
        b[..4].copy_from_slice(&ITEM_FOCUSED.to_le_bytes());
        b[4..8].copy_from_slice(&14u32.to_le_bytes());
        b[8..12].copy_from_slice(&0xa4fe_b6f7u32.to_le_bytes());
        b[16..24].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        assert_eq!(decode(&b), Entry { kind: ITEM_FOCUSED, index: 14, param: 0xa4fe_b6f7, extra: 0x1122_3344_5566_7788 });
    }

    #[test]
    fn counts_pushes_across_the_wrap() {
        assert_eq!(new_entries(0, 0, 0, 16), Some(0));
        assert_eq!(new_entries(0, 0, 3, 16), Some(3)); // three pending
        assert_eq!(new_entries(3, 3, 0, 16), Some(0)); // all popped, nothing new
        assert_eq!(new_entries(14, 15, 3, 16), Some(4)); // tail wrapped to 2
        assert_eq!(new_entries(0, 16, 0, 16), None);
        assert_eq!(new_entries(0, 0, 17, 16), None);
        assert_eq!(new_entries(0, 0, 0, 0), None);
        assert_eq!(new_entries(5, 5, 16, 16), Some(0)); // a full ring is still a ring (tail == head)
        assert_eq!(new_entries(0, 0, 15, 16), Some(15)); // cap - 1 pending
    }

    #[test]
    fn rule_needs_focus_then_launch() {
        let app = 0x1234_5678;
        let mut r = Rule::default();
        assert!(!r.step(&entry(ITEM_SELECTED, LAUNCH_FOCUSED_APP), app), "launch without our focus");
        assert!(!r.step(&entry(ITEM_FOCUSED, app), app));
        assert!(r.step(&entry(ITEM_SELECTED, LAUNCH_FOCUSED_APP), app));
        assert!(!r.step(&entry(ITEM_FOCUSED, 0xa4fe_b6f7), app));
        assert!(!r.step(&entry(ITEM_SELECTED, LAUNCH_FOCUSED_APP), app), "focus moved away");
        assert!(!r.step(&entry(ITEM_FOCUSED, app), app));
        assert!(!r.step(&entry(ITEM_UNFOCUSED, app), app));
        assert!(!r.step(&entry(ITEM_SELECTED, LAUNCH_FOCUSED_APP), app), "unfocused");
        assert!(r.step(&entry(ITEM_SELECTED, app), app), "a selection carrying our id");
        assert!(!r.step(&entry(ITEM_FOCUSED, app), app));
        assert!(!r.step(&entry(ITEM_UNFOCUSED, 0xa4fe_b6f7), app), "another tile unfocused");
        assert!(r.step(&entry(ITEM_SELECTED, LAUNCH_FOCUSED_APP), app), "ours stays focused");
        assert!(!r.step(&entry(ITEM_SELECTED, 0xde4d_21cb), app), "back");
    }

    #[test]
    fn nursery_window() {
        assert!(in_nursery(0x1000, 0x1000));
        assert!(in_nursery(0x1000 + NURSERY_SIZE - 1, 0x1000));
        assert!(!in_nursery(0x1000 + NURSERY_SIZE, 0x1000));
        assert!(!in_nursery(0xfff, 0x1000));
        assert!(!in_nursery(0x1000, 0));
    }

    #[test]
    fn names_the_known_hashes() {
        assert_eq!(name(CELLPHONE), "CELLPHONE");
        assert_eq!(name(LAUNCH_FOCUSED_APP), "LaunchFocusedApp");
        assert_eq!(name(0), "");
    }

    #[test]
    fn our_id() {
        assert_eq!(OUR_APP, 0x0ce8_15cf);
        assert_eq!(name(OUR_APP), "");
    }

    #[test]
    fn grid_bounds() {
        assert!(grid_ok(12, 16, 16)); // runs phoneA/phoneB
        assert!(grid_ok(12, 12, 16));
        assert!(!grid_ok(0, 16, 16));
        assert!(!grid_ok(17, 16, 16));
        assert!(!grid_ok(12, 11, 16));
        assert!(!grid_ok(12, 16, 65));
        assert!(!grid_ok(12, 65, 64));
    }

    #[test]
    fn template_is_the_last_stock_icon() {
        let wrapper = 0xc_0002; // every wrapper's class flags in the runs
        assert_eq!(pick_template(&[(wrapper, 1), (wrapper, 2), (wrapper, 0)]), Some(1));
        assert_eq!(pick_template(&[(wrapper, 1), (0x4000 | wrapper, 2)]), Some(0), "a constructor flag");
        assert_eq!(pick_template(&[(0x10, 1)]), None, "a value-type flag");
        assert_eq!(pick_template(&[]), None);
    }

    #[test]
    fn our_fields_keep_label_and_icon() {
        let mut t = [0xaau8; FIELDS];
        t[0x10..0x13].copy_from_slice(&[1, 0, 1]);
        let f = our_fields(t, false);
        assert_eq!(f.len() + 8, 0x20, "the item object is 0x20 bytes with its header");
        assert_eq!(&f[..4], &OUR_APP.to_le_bytes());
        assert_eq!(&f[4..0x10], &t[4..0x10]);
        assert_eq!(&f[0x10..0x13], &[0, 1, 0]);
        assert_eq!(&f[0x13..], &t[0x13..]);
        let d = our_fields(t, true);
        assert_eq!(&d[..4], &OUR_APP.to_le_bytes());
        assert_eq!(&d[4..8], &LABEL.to_le_bytes());
        assert_eq!(&d[8..0x10], &ICON.to_le_bytes());
        assert_eq!(&d[0x10..], &f[0x10..]);
    }

    #[test]
    fn stage_d_constants() {
        assert_eq!(LABEL, zrox_rt::hash::joaat("LARPFPV_CT_DRONE_STORE"));
        assert_ne!(LABEL, OUR_APP);
        assert_eq!(NAME.last(), Some(&0), "a C string");
        assert_eq!(&NAME[..NAME.len() - 1], b"Drone Store");
        assert!(NAME[..NAME.len() - 1].iter().all(|b| (0x20..0x7f).contains(b)));
        assert_eq!(ICON, 0xda7a_628a_a3eb_7ace, "CONTACT_DRONE_RACING");
    }

    #[test]
    fn name_after_our_focus_once() {
        let e = |kind, param| Entry { kind, index: 12, param, extra: 0 };
        let mut n = Name::default();
        assert!(!n.due(12, false), "nothing focused yet");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        assert!(n.due(12, false), "the next peek writes");
        assert!(!n.due(12, false), "once per focus entry");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        n.entry(&e(ITEM_FOCUSED, 0xa4fe_b6f7), 12);
        assert!(!n.due(12, false), "focus moved on before the write");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        n.entry(&e(ITEM_UNFOCUSED, OUR_APP), 12);
        assert!(!n.due(12, false), "unfocused");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        n.entry(&e(ITEM_UNFOCUSED, 0xa4fe_b6f7), 12);
        assert!(n.due(12, false), "another tile's unfocus leaves ours pending");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        assert!(!n.due(12, true), "a clear came");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 12);
        assert!(!n.due(24, false), "another fill since");
        n.entry(&e(ITEM_FOCUSED, OUR_APP), 24);
        n.entry(&e(ITEM_SELECTED, LAUNCH_FOCUSED_APP), 24);
        assert!(n.due(24, false), "other entries leave it pending");
    }

    #[test]
    fn our_selection_becomes_the_exit_message() {
        let raw = |kind: u32, index: u32, param: u32| {
            let mut b = [0x5au8; 24];
            b[..4].copy_from_slice(&kind.to_le_bytes());
            b[4..8].copy_from_slice(&index.to_le_bytes());
            b[8..12].copy_from_slice(&param.to_le_bytes());
            b
        };
        let b = raw(ITEM_SELECTED, 12, LAUNCH_FOCUSED_APP);
        let x = exit_entry(&b, true, true).expect("ours, store on");
        assert_eq!(decode(&x), Entry { kind: ITEM_SELECTED, index: 12, param: TEMP_EXIT_SCREEN, extra: decode(&b).extra });
        assert_eq!(&x[..8], &b[..8], "type and index stay");
        assert_eq!(&x[12..], &b[12..], "the rest stays");
        assert_eq!(&x[8..12], &[0xcb, 0x21, 0x4d, 0xde]);
        assert_eq!(exit_entry(&raw(ITEM_SELECTED, 12, OUR_APP), true, true).map(|x| decode(&x).param), Some(TEMP_EXIT_SCREEN));
        assert_eq!(exit_entry(&b, true, false), None, "no store: untouched");
        assert_eq!(exit_entry(&b, false, true), None, "not ours: untouched");
        assert_eq!(exit_entry(&raw(ITEM_FOCUSED, 12, OUR_APP), true, true), None, "only a selection");
        // With the rule: our focus, then Accept.
        let mut r = Rule::default();
        let focus = raw(ITEM_FOCUSED, 12, OUR_APP);
        assert_eq!(exit_entry(&focus, r.step(&decode(&focus), OUR_APP), true), None);
        assert!(exit_entry(&b, r.step(&decode(&b), OUR_APP), true).is_some());
        let settings = raw(ITEM_SELECTED, 11, LAUNCH_FOCUSED_APP);
        r.step(&decode(&raw(ITEM_FOCUSED, 11, 0xa4fe_b6f7)), OUR_APP);
        assert_eq!(exit_entry(&settings, r.step(&decode(&settings), OUR_APP), true), None, "a stock app's selection");
    }

    #[test]
    fn size_gate() {
        assert!(sizes_ok(0x18, 0x0c));
        assert!(sizes_ok(0x18, 0x10));
        assert!(!sizes_ok(0x13, 0x10), "the append reads and writes 0x18 field bytes: only that instance");
        assert!(!sizes_ok(0x17, 0x10));
        assert!(!sizes_ok(0x12, 0x10));
        assert!(!sizes_ok(0x19, 0x10), "an item object past 0x20 bytes: another layout");
        assert!(!sizes_ok(0x20, 0x10));
        assert!(!sizes_ok(0x18, 0x0b), "the wrapper's word not inside");
        assert!(!sizes_ok(0x18, 0x11), "a wrapper object past 0x18 bytes");
        assert!(!sizes_ok(0, 0));
    }

    #[test]
    fn lasting_refusals_in_a_row() {
        let mut r = Refusals::default();
        assert!(!r.refused());
        assert!(!r.refused());
        r.on_grid();
        assert!(!r.refused(), "our tile on the grid starts the count again");
        assert!(!r.refused());
        assert!(r.refused(), "REFUSALS_OFF in a row");
        assert_eq!(REFUSALS_OFF, 3);
    }

    #[test]
    fn rate_limited_lines() {
        let mut last = None;
        assert!(due(&mut last, 5), "the first line goes out");
        assert!(!due(&mut last, 5 + LOG_GAP - 1));
        assert!(due(&mut last, 5 + LOG_GAP));
        let mut last = Some(u32::MAX - 1);
        assert!(!due(&mut last, 3), "across the wrap");
        assert!(due(&mut last, LOG_GAP));
    }

    #[test]
    fn barrier_as_the_array_store() {
        let (young, base) = (0x12_fd40_0000, 0x13_0000_0000);
        assert_eq!(card(base + 0x1234, young, young, base), Some(0x1234 >> 9));
        assert_eq!(card(base + 0x1234, young + NURSERY_SIZE - 1, young, base), Some(9));
        assert_eq!(card(base + 0x1234, young + NURSERY_SIZE, young, base), None, "an old value");
        assert_eq!(card(base + 0x1234, young - 1, young, base), None);
        assert_eq!(card(base - 8, young, young, base), None, "a slot below the card base");
        assert_eq!(card(base + 0x100_0000, young, young, base), None, "a slot past 16 MB");
    }

    #[test]
    fn fill_settles_once_per_fill() {
        let mut f = Fill::default();
        assert_eq!(f.step(0, 0, false, 1), Step::Wait, "nothing appended yet");
        assert_eq!(f.step(0, 0, false, 9), Step::Wait);
        assert_eq!(f.step(5, 10, false, 10), Step::Wait, "appends coming in");
        assert_eq!(f.step(12, 10, false, 10), Step::Wait);
        assert_eq!(f.step(12, 10, false, 11), Step::Wait, "one tick still");
        assert_eq!(f.step(12, 10, false, 12), Step::Append);
        f.done();
        assert_eq!(f.step(12, 10, false, 13), Step::Wait, "each fill once");
        assert_eq!(f.step(24, 50, false, 50), Step::Wait, "the next open");
        assert_eq!(f.step(24, 50, false, 51 + STALE_TICKS), Step::Missed, "no peek while it was fresh");
        assert_eq!(f.step(24, 50, false, 90), Step::Wait);
        assert_eq!(f.step(36, u32::MAX, false, u32::MAX), Step::Wait);
        assert_eq!(f.step(36, u32::MAX, false, 1), Step::Append, "the tick counter wraps");
    }

    #[test]
    fn fill_age_counts_from_the_last_append() {
        // The first peek after the fill comes late: the age is the append's, not the peek's.
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, false, 11 + STALE_TICKS), Step::Missed, "first peek past STALE_TICKS");
        assert_eq!(f.step(12, 10, false, 12 + STALE_TICKS), Step::Wait, "dropped once");
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, false, 10 + STALE_TICKS), Step::Append, "first peek exactly at STALE_TICKS");
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, false, 11), Step::Wait, "first peek inside SETTLE_TICKS");
        assert_eq!(f.step(12, 10, false, 10 + SETTLE_TICKS), Step::Append);
    }

    #[test]
    fn a_clear_after_the_fill_cancels_it() {
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, false, 11), Step::Wait);
        assert_eq!(f.step(12, 10, true, 12), Step::Cleared, "cleared between fill and peek");
        assert_eq!(f.step(12, 10, false, 13), Step::Wait, "that fill stays dropped");
        assert_eq!(f.step(24, 20, false, 22), Step::Append, "the next fill (its appends reset the clear)");
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, true, 50), Step::Cleared, "a clear wins over staleness");
    }

    #[test]
    fn fill_stays_pending_until_done() {
        let mut f = Fill::default();
        assert_eq!(f.step(12, 10, false, 12), Step::Append);
        assert!(f.first_retry(), "one retry line per fill");
        assert_eq!(f.step(12, 10, false, 13), Step::Append, "not ready yet: tried again");
        assert!(!f.first_retry());
        assert_eq!(f.step(12, 10, false, 11 + STALE_TICKS), Step::Missed, "retries end at STALE_TICKS");
        assert_eq!(f.step(24, 50, false, 52), Step::Append);
        assert!(f.first_retry(), "the next fill logs again");
        f.done();
        assert_eq!(f.step(24, 50, false, 53), Step::Wait);
    }

    #[test]
    fn rule_over_the_run_entries() {
        // phoneB's sequence: open (focus on tile 0), Gallery, accept, back; then ours.
        let e = |kind, index, param| Entry { kind, index, param, extra: 0 };
        let mut r = Rule::default();
        let run = [
            e(ITEM_FOCUSED, 0, 0),
            e(ITEM_FOCUSED, 0, 0xde4c_1007),
            e(ITEM_FOCUSED, 6, 0x1a7e_17bc),
            e(ITEM_SELECTED, 0, LAUNCH_FOCUSED_APP),
            e(ITEM_SELECTED, 0, 0xde4d_21cb),
        ];
        assert!(run.iter().all(|x| !r.step(x, OUR_APP)), "stock selections are not ours");
        assert!(!r.step(&e(ITEM_FOCUSED, 12, OUR_APP), OUR_APP));
        assert!(r.step(&e(ITEM_SELECTED, 0, LAUNCH_FOCUSED_APP), OUR_APP));
    }
}
