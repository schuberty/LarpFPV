//! Buying the drone (plan drone-shop, tasks T1, T3-T5): the purchase state, its record file, the F2 gate, the Drone
//! Store (a Z-ROX menu opened by selecting the Drone Store tile on the phone, phoneapp.rs), the payment from wallet cash, and the parcel
//! to pick up with the game's interact control. Off
//! unless the `[mod]` setting `shop` is on (larp_fpv.toml, default off), or FPVHOST_SHOP_FORCE is set
//! (scripted test runs: `1`, plus `state=<record>` such as `state=delivered` or `state=ordered 2` to start there); off,
//! the mod behaves as without it. The override still writes the real record file, and without `state=` a Buy spends
//! real cash from the loaded save.
//!
//! The record is `shop.txt` in the mod's folder, written atomically on every transition. A missing file (or a missing
//! folder) is a first use (`NotOwned`); a file there that cannot be read disables the shop for the session (flying
//! allowed, logged); a malformed one counts as `Owned`. A failed write leaves the state as it was, so Buy stops before
//! any spend.
//!
//! "Never charged twice" rests on `paying` being on disk before the spend. Z-ROX's write (`sys::write_file_atomic`)
//! calls FlushFileBuffers on the temporary file (its result unchecked) and renames it with MoveFileExW
//! MOVEFILE_WRITE_THROUGH, so a game crash keeps it. After a power loss, the rename itself may be lost where the
//! write-through flag is not honoured (under Wine/Proton the move becomes a plain rename with no folder sync): the old
//! record would come back, and the game's own save would decide whether the cash was spent.
//!
//! Host tests, without the game: `cargo build -p zrox` in the `zrox/` workspace (not from mod/, whose profile sets
//! `panic = "abort"`, which the test harness cannot link), then `rustc --edition 2021 --test mod/src/shop.rs` with
//! `-L dependency=<dir>` for every `zrox/target/debug/build/*/*/out` (cargo 1.100 puts the rlibs there; older cargo:
//! `zrox/target/debug/deps`) and `--extern zrox=<the libzrox-*.rlib> --extern zrox_rt=<the libzrox_rt-*.rlib>`.

// The host tests compile this file as its own crate, without the game side.
#![cfg_attr(test, allow(dead_code))]
extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

use zrox::{Error, Game, Mod, Result};
#[cfg(not(test))]
use zrox::log;
// Z-ROX's log writer needs the game's Windows imports; the host tests check the formatting only.
#[cfg(test)]
macro_rules! log {
    ($($t:tt)*) => {
        let _ = format!($($t)*);
    };
}

/// The drone's price in wallet cash (plan Revision 5).
pub const PRICE: u32 = 500;
/// Where the parcel goes, beside Jason's mailbox. None: beside the player when it arrives.
// The mailbox position was measured in probe run M1b (2026-12-12): the mailbox prop nearest Jason's house,
// prop_am_mailbox_res_01a at (-2325.84, -5551.07, 1.82), heading 159.9 deg. The parcel is the game's small drone
// prop (model.rs), lying on the gravel at the foot of the post, 1 m behind it.
const MAILBOX: Option<[f32; 3]> = Some([-2325.50, -5550.13, 1.93]);
/// The parcel is placed at the mailbox only while the player is this close (the world there is loaded).
const NEAR_MAILBOX_M: f32 = 100.0;
/// Failed placements at one spot before the next (mailbox, then beside the player, then handed over: R4).
const PLACE_TRIES: u32 = 5;
const PLACE_RETRY_MS: u64 = 5000;
/// How long the parcel's model may take to load before the placement counts as failed.
const LOAD_MS: u64 = 20_000;
/// A blip the game dropped or refused is added again at most this often.
const BLIP_RETRY_MS: u64 = 10_000;
/// The paid result that could not be written is written again this often.
const WRITE_RETRY_MS: u64 = 5000;
/// From the player's position (about hip height) to the parcel on the ground.
const PICKUP_M: f32 = 2.0;
/// Whether help lines name buttons with the game's own tokens (`~INPUT_...~`, which the game turns into the button's
/// glyph, as the kbm example's prompts rely on) or in plain words. Only a game run shows which one renders.
const BUTTON_TOKENS: bool = true;
const PICKUP_LINE: &str = if BUTTON_TOKENS { "Press ~INPUT_CONTEXT~ to pick up your drone" } else { "Press the interact button to pick up your drone" };
/// What the store sells: name and price.
// shortcut: every item shares the drone's purchase state and record; give each its own once a second item is added.
const ITEMS: [(&str, u32); 1] = [("FPV drone", PRICE)];
/// The placed parcel is read back this long after placement (its drawable arrives about a second after creation).
const CHECK_MS: u64 = 3000;
/// The pickup line is shown again this often near the parcel: just under the game's time for its 7 words (5.04 s).
const LINE_EVERY_MS: u64 = 4500;
/// A message after an order or a pickup is not replaced by the pickup line for this long.
const MESSAGE_MS: u64 = 4000;
/// How long the cash is watched for the exact drop after the spend; it only decides the log line (R1).
const PAY_WAIT_MS: u64 = 3000;
/// The in-game wait from the order to the parcel at the mailbox.
const DELIVERY_MIN: u32 = 180;
/// The countdown is written when it has moved this far since the last write (and on every state change).
const WRITE_EVERY_MIN: u32 = 10;
/// The longest clock step between two ticks that counts; a longer one, or any step back, is a jump (a save loading,
/// a reload, sleeping) and counts as no time. Measured (runs F1, G1b, G2): an in-game minute takes 7.2-7.4 real
/// seconds and the shop ticks every 30 ms or so, so running time steps 0 or 1 minute; 5 still counts a 35 s hitch.
const MAX_STEP_MIN: u32 = 5;
/// The parcel is placed only once the world has run steadily this long: the same player ped, and the clock counting
/// at least STEADY_MIN in normal steps with no jump. At 7.2-7.4 s per in-game minute any 15 s holds two minute steps,
/// so a running world opens the gate 15-22 s after its last jump, a loading screen or a paused clock never does.
const STEADY_MS: u64 = 15_000;
const STEADY_MIN: u32 = 2;
const DAY_MIN: u32 = 24 * 60;
const RECORD: &str = "shop.txt";
const VERSION: &str = "1";
/// The refusal's help text shows at most this often.
const HELP_EVERY_MS: u64 = 4000;
/// _GET_MOBILE_PHONE_STATE_FOR_PED with the phone held out (home grid or an app), and while it is put away.
const PHONE_OUT: i32 = 9;
const PHONE_AWAY: i32 = 5;

/// Whether the phone is out, from the player's _GET_MOBILE_PHONE_STATE_FOR_PED and _IS_PED_MOBILE_PHONE_ACTIVE (true
/// while the phone comes out or goes away), read every tick. The state is the ped's phone task (rage.tools), not the
/// phone's screen: it is 9 from every opening and 5 or -1 from every close, but in run F1 (storeflow, the opening
/// after a store visit) it fell to -1 90 ms after the opening, still in the opening animation, with the phone on
/// screen for the next 28 s. A fall during the opening animation therefore keeps the phone counted out until a close
/// shows: `active` rising again, or state 5.
// shortcut: a real close during the opening animation that skips state 5 counts as out until the next phone action;
// replace with the phone's own screen state once a run shows which signal follows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhoneWatch {
    out: bool,
    /// Out, and _IS_PED_MOBILE_PHONE_ACTIVE has not been false since the opening.
    opening: bool,
    /// Counted out although the state is not 9.
    held: bool,
    active: bool,
}

impl PhoneWatch {
    /// One tick's reading; whether the phone counts as out.
    pub fn step(&mut self, state: i32, active: bool) -> bool {
        let rose = !core::mem::replace(&mut self.active, active) && active;
        if state == PHONE_OUT {
            self.opening = (self.opening || !self.out) && active;
            self.out = true;
            self.held = false;
        } else if self.held {
            if rose || state == PHONE_AWAY {
                (self.out, self.held) = (false, false);
            }
        } else if self.out && self.opening && active && state != PHONE_AWAY {
            self.held = true;
        } else {
            self.out = false;
        }
        self.out
    }

    pub fn held(&self) -> bool {
        self.held
    }
}

/// Every shop notice. Z-ROX's `help_text` hands its milliseconds to the game's timed text, which reads seconds (the
/// game's untimed UI_SHOW_TEXT turns its 720 ms per word into seconds with a 0.001 factor before the same call), so a
/// 4000 ms notice stayed 4000 s; `notify` lets the game time the text by its words. The hint box queues its texts:
/// the clear first lets the newest state replace whatever notice is up or waiting.
fn notice(game: &Game<'_>, text: &str) {
    let _ = game.clear_help_text();
    let _ = game.notify(text);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    NotOwned,
    /// Buy wrote this before the spend; found at start it means the game stopped in between.
    Paying { price: u32, cash_before: u32 },
    Ordered { remaining_min: u32 },
    Delivered,
    Owned,
}

/// What the cash showed after the spend command was invoked (R1: every outcome ends in `Ordered`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payment {
    /// Exactly `cash_before - price`.
    Exact,
    /// Any other change, as `cash - cash_before`.
    Delta(i64),
    Timeout,
    PedChanged,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The game (re)started with this record.
    Start,
    /// Buy with this much cash.
    Buy { price: u32, cash: u32 },
    /// The spend command was provably not invoked (its handler check failed).
    NotSpent,
    /// The spend command was invoked.
    Paid(Payment),
    /// In-game minutes passed (see `elapsed`).
    Minutes(u32),
    /// The parcel was picked up, or could not be placed (R4).
    PickedUp,
}

/// The one transition function.
pub fn next(s: State, e: Event) -> State {
    use {Event as E, State as S};
    match (s, e) {
        // Never spend twice: an interrupted payment yields the drone (R1).
        (S::Paying { .. }, E::Start | E::Paid(_)) => S::Ordered { remaining_min: DELIVERY_MIN },
        // Only Buy's own caller may send this: a Paying found at start never gets it, and T5 must keep Buy refused in Paying.
        (S::Paying { .. }, E::NotSpent) => S::NotOwned,
        (S::NotOwned, E::Buy { price, cash }) if cash >= price => S::Paying { price, cash_before: cash },
        (S::Ordered { remaining_min }, E::Minutes(m)) => match remaining_min.saturating_sub(m) {
            0 => S::Delivered,
            r => S::Ordered { remaining_min: r },
        },
        (S::Delivered, E::PickedUp) => S::Owned,
        (s, _) => s,
    }
}

/// In-game minutes from `last` to `now` (minutes of the day), across midnight too, or None for a jump: only normal
/// running time counts (steps up to MAX_STEP_MIN), so the clock set by a loading save (run G2: 276 minutes at load
/// delivered a 2-minute order) or a reload counts nothing and can pause the wait but never strand it. A deliberate
/// time skip in the game (sleeping) does not shorten the wait either.
pub fn elapsed(last: u32, now: u32) -> Option<u32> {
    let d = (now + DAY_MIN - last % DAY_MIN) % DAY_MIN;
    (d <= MAX_STEP_MIN).then_some(d)
}

pub fn encode(s: State) -> String {
    match s {
        State::NotOwned => format!("{VERSION} not_owned\n"),
        State::Paying { price, cash_before } => format!("{VERSION} paying {price} {cash_before}\n"),
        State::Ordered { remaining_min } => format!("{VERSION} ordered {remaining_min}\n"),
        State::Delivered => format!("{VERSION} delivered\n"),
        State::Owned => format!("{VERSION} owned\n"),
    }
}

/// None for anything `encode` does not write. A remaining wait above DELIVERY_MIN is cut to it.
pub fn parse(text: &str) -> Option<State> {
    let w: Vec<&str> = text.split_whitespace().collect();
    let num = |s: &str| s.parse::<u32>().ok();
    Some(match w[..] {
        [VERSION, "not_owned"] => State::NotOwned,
        [VERSION, "paying", p, c] => State::Paying { price: num(p)?, cash_before: num(c)? },
        [VERSION, "ordered", m] => State::Ordered { remaining_min: num(m)?.min(DELIVERY_MIN) },
        [VERSION, "delivered"] => State::Delivered,
        [VERSION, "owned"] => State::Owned,
        _ => return None,
    })
}

/// The record file as read.
pub enum Record {
    Missing,
    Unreadable,
    Text(String),
}

pub struct Shop {
    /// None: the record could not be read; nothing changes and nothing is spent this session.
    state: Option<State>,
    /// What the record file holds.
    saved: Option<State>,
    /// The clock (minute of the day) at the last tick; set at load, so a reload pauses the wait (R5).
    last: u32,
    /// A way out of `Paying` whose write failed: the start's recovery, the `NotSpent` revert or the spend's outcome.
    /// `resolve` applies it again on a later tick until it is written; none of them invokes the spend.
    unsaved: Option<Event>,
    /// The last write failed: the next failures are not logged until a write works.
    write_failing: bool,
}

impl Shop {
    /// Reads the record (resolving a `Paying` left by a stopped game) and the clock.
    pub fn load(read: impl FnOnce() -> Record, write: &mut impl FnMut(&str) -> bool, clock: impl FnOnce() -> u32) -> Shop {
        let state = match read() {
            Record::Missing => Some(State::NotOwned),
            Record::Unreadable => {
                log!("larp-fpv: shop: {RECORD} is there but cannot be read: no buying this session, flying allowed");
                None
            }
            Record::Text(t) => Some(parse(&t).unwrap_or_else(|| {
                log!("larp-fpv: shop: {RECORD} is malformed ({:?}): counted as owned", t.trim());
                State::Owned
            })),
        };
        log!("larp-fpv: shop: on, record {state:?}");
        let mut shop = Shop { state, saved: state, last: clock(), unsaved: None, write_failing: false };
        shop.resolve(Event::Start, write);
        shop
    }

    pub fn state(&self) -> Option<State> {
        self.state
    }

    /// Applies an event and writes the record when the kind of state changed or the countdown moved WRITE_EVERY_MIN
    /// since the last write. A failed write keeps the state as it was. Whether the new state stands.
    pub fn apply(&mut self, e: Event, write: &mut impl FnMut(&str) -> bool) -> bool {
        let Some(from) = self.state else { return false };
        let to = next(from, e);
        if to == from {
            if matches!(e, Event::Buy { .. }) {
                log!("larp-fpv: shop: {e:?} refused in {from:?}");
            }
            return false;
        }
        let must_write = match (self.saved, to) {
            (Some(State::Ordered { remaining_min: was }), State::Ordered { remaining_min: now }) => was.saturating_sub(now) >= WRITE_EVERY_MIN,
            _ => true,
        };
        if must_write {
            if !write(&encode(to)) {
                if !core::mem::replace(&mut self.write_failing, true) {
                    log!("larp-fpv: shop: {e:?}: writing {RECORD} failed; staying {from:?} (further failures not logged until a write works)");
                }
                return false;
            }
            self.write_failing = false;
            self.saved = Some(to);
            log!("larp-fpv: shop: {from:?} -> {to:?} ({e:?})");
        } else if matches!(to, State::Ordered { remaining_min } if remaining_min < WRITE_EVERY_MIN) {
            // Near the end every step is logged, so a short wait shows each one (the record still every WRITE_EVERY_MIN).
            log!("larp-fpv: shop: {from:?} -> {to:?} ({e:?}), record not rewritten");
        }
        self.state = Some(to);
        true
    }

    /// Buy (step 7 with R1, R2): the preconditions, `Paying` written and confirmed, only then one call of `spend`,
    /// which says whether the spend command was invoked. Err: why nothing was charged.
    pub fn buy(
        &mut self,
        account: Option<bool>,
        cash: Option<u32>,
        write: &mut impl FnMut(&str) -> bool,
        spend: impl FnOnce() -> bool,
    ) -> core::result::Result<(), &'static str> {
        let cash = match may_buy(self.state, account, cash) {
            Ok(c) => c,
            Err(why) => {
                log!("larp-fpv: shop: Buy refused: {why} (state {:?}, account {account:?}, cash {cash:?})", self.state);
                return Err(why);
            }
        };
        if !self.apply(Event::Buy { price: PRICE, cash }, write) {
            log!("larp-fpv: shop: Buy refused: the order could not be saved; nothing charged");
            return Err("The order could not be saved. Nothing was charged.");
        }
        if !spend() {
            self.resolve(Event::NotSpent, write);
            return Err("The payment could not be made. Nothing was charged.");
        }
        Ok(())
    }

    /// Applies `e`, a way out of `Paying`; if it cannot be written while still `Paying`, `unsaved` keeps it for another
    /// call on a later tick (never a second spend).
    pub fn resolve(&mut self, e: Event, write: &mut impl FnMut(&str) -> bool) -> bool {
        let ok = self.apply(e, write);
        self.unsaved = (!ok && matches!(self.state, Some(State::Paying { .. }))).then_some(e);
        ok
    }

    /// One mod tick: the delivery countdown by the in-game clock (`elapsed`), counted only while `gate` (given the
    /// clock's step, None for a jump) says the world runs steadily (`Steady`, the gate that also guards placement):
    /// runs H1, H2 delivered from two minutes of the scenic load-in camera before the player had control. The step.
    pub fn tick(&mut self, clock: impl FnOnce() -> u32, gate: impl FnOnce(Option<u32>) -> bool, write: &mut impl FnMut(&str) -> bool) -> Option<u32> {
        let now = clock();
        let last = core::mem::replace(&mut self.last, now);
        let m = elapsed(last, now);
        let open = gate(m);
        match m {
            None => {
                log!("larp-fpv: shop: clock jumped {:02}:{:02} -> {:02}:{:02}: not counted", last / 60, last % 60, now / 60, now % 60);
            }
            Some(m @ 1..) if open && matches!(self.state, Some(State::Ordered { .. })) => {
                self.apply(Event::Minutes(m), write);
            }
            _ => {}
        }
        m
    }
}

/// The help text F2 is refused with, or None if flying is allowed.
pub fn refusal(on: bool, state: Option<State>) -> Option<&'static str> {
    if !on {
        return None;
    }
    match state? {
        State::Owned => None,
        State::NotOwned => Some("FPV drone: you don't own one yet. Order it from the drone shop on your phone."),
        State::Paying { .. } => Some("FPV drone: your payment is going through."),
        State::Ordered { .. } => Some("FPV drone: your order is on its way."),
        State::Delivered => Some("FPV drone: your parcel is waiting at the mailbox."),
    }
}

/// Whether F2 flies although `refusal` says no: the store's tile is off for the session (`tile` Some(false), from
/// phoneapp::tile_available; None, not decided yet, still refuses), so the store cannot be reached. The record stays.
pub fn free_pass(on: bool, state: Option<State>, tile: Option<bool>) -> bool {
    tile == Some(false) && refusal(on, state).is_some()
}

/// Buy's preconditions: the cash to pay from, or why not. `account` is whether the player has a bank account and
/// `cash` the wallet cash, each None when unreadable.
pub fn may_buy(state: Option<State>, account: Option<bool>, cash: Option<u32>) -> core::result::Result<u32, &'static str> {
    match (state, account, cash) {
        (Some(State::NotOwned), Some(true), Some(c)) if c >= PRICE => Ok(c),
        (Some(State::NotOwned), Some(true), Some(_)) => Err("Not enough cash."),
        (Some(State::NotOwned), Some(true), None) => Err("Your cash cannot be read."),
        (Some(State::NotOwned), Some(false), _) => Err("No bank account yet."),
        (Some(State::NotOwned), None, _) => Err("Your bank account cannot be checked."),
        _ => Err("Nothing to order now."),
    }
}

/// What selecting a store row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreAction {
    Order,
    BringParcel,
    Nothing,
}

/// The store page's rows in `state`, each with what selecting it does: one row per item, plus "Bring the parcel to
/// me" while the parcel waits. `account` and `cash` as for `may_buy` (only NotOwned uses them); `at_mailbox` whether
/// the parcel goes to the mailbox (else it was left beside the player).
pub fn store_rows(state: State, account: Option<bool>, cash: Option<u32>, at_mailbox: bool) -> Vec<(zrox::Row, StoreAction)> {
    let (description, action) = match state {
        State::NotOwned => match (may_buy(Some(state), account, cash), cash) {
            (Ok(c), _) => (format!("Select to order. You have ${c} in cash."), StoreAction::Order),
            (Err(why), Some(c)) => (format!("{why} You have ${c} in cash."), StoreAction::Nothing),
            (Err(why), None) => (String::from(why), StoreAction::Nothing),
        },
        State::Paying { .. } => (String::from("Your payment is going through."), StoreAction::Nothing),
        State::Ordered { .. } => (String::from("Your order is on its way."), StoreAction::Nothing),
        State::Delivered if at_mailbox => (String::from("Your parcel is waiting at Jason's mailbox."), StoreAction::Nothing),
        State::Delivered => (String::from("Your parcel is waiting where you were when it came (see the map)."), StoreAction::Nothing),
        State::Owned => (String::from("You own it."), StoreAction::Nothing),
    };
    let mut rows: Vec<_> = ITEMS.iter().map(|(name, price)| (zrox::Row::action(*name).detail(format!("${price}")).description(description.clone()), action)).collect();
    if state == State::Delivered {
        rows.push((zrox::Row::action("Bring the parcel to me").description("The courier brings the parcel to where you stand."), StoreAction::BringParcel));
    }
    rows
}

/// The payment as observed `waited_ms` after the spend, or None to look again on the next tick. Every outcome ends in
/// `Ordered` (R1); this only names it for the log.
pub fn payment(cash_before: u32, price: u32, cash: Option<u32>, same_ped: bool, waited_ms: u64) -> Option<Payment> {
    match cash {
        _ if !same_ped => Some(Payment::PedChanged),
        Some(c) if Some(c) == cash_before.checked_sub(price) => Some(Payment::Exact),
        _ if waited_ms < PAY_WAIT_MS => None,
        Some(c) if c == cash_before => Some(Payment::Timeout),
        Some(c) => Some(Payment::Delta(i64::from(c) - i64::from(cash_before))),
        None => Some(Payment::Unreadable),
    }
}

/// Where the parcel goes after `failures` failed placements (R4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Mailbox([f32; 3]),
    BesidePlayer,
    /// No place worked: the drone is handed over (Owned).
    GiveUp,
}

pub fn parcel_spot(mailbox: Option<[f32; 3]>, failures: u32) -> Spot {
    let beside_until = if mailbox.is_some() { 2 * PLACE_TRIES } else { PLACE_TRIES };
    match mailbox {
        Some(m) if failures < PLACE_TRIES => Spot::Mailbox(m),
        _ if failures < beside_until => Spot::BesidePlayer,
        _ => Spot::GiveUp,
    }
}

/// Whether the player (position as the game gives it, about hip height) can pick up the parcel on the ground.
pub fn in_reach(player: zrox::Vec3, parcel: zrox::Vec3) -> bool {
    player.distance(parcel) <= PICKUP_M
}

/// After a failed read of the record: the listings of the mod's folder, `mods` and the folder above, innermost first,
/// each with the name looked for in it (as None when that listing failed). The first listing that works decides: the
/// name absent is a first use (the mod's folder may not exist yet either), present is a file that cannot be read.
pub fn missing_or_unreadable<'a>(mut levels: impl Iterator<Item = (Option<Vec<String>>, &'a str)>) -> Record {
    match levels.find_map(|(list, name)| list.map(|l| l.iter().any(|n| n.eq_ignore_ascii_case(name)))) {
        Some(false) => Record::Missing,
        _ => Record::Unreadable,
    }
}

/// A control's rising edge: a press held from before (say, from before reaching the parcel) does not count again.
#[derive(Clone, Copy, Debug, Default)]
pub struct Edge {
    down: bool,
}

impl Edge {
    /// This tick's reading, stored every tick; whether it just went down.
    pub fn rose(&mut self, down: bool) -> bool {
        !core::mem::replace(&mut self.down, down) && down
    }
}

/// Whether the world runs steadily enough to place the parcel (STEADY_MS). Run G2 placed it 1.9 s in, during Larp's
/// boot screen, 17 m from where the player turned out to be: the player ped then was another one (its handle changed
/// by 8.2 s) and not yet in the save's car, so the vehicle test passed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steady {
    since: u64,
    minutes: u32,
    ped: Option<zrox::ScriptHandle>,
}

impl Steady {
    /// One tick: the clock's step from `Shop::tick` (None: a jump) and the player ped (None: no player). Whether open.
    pub fn step(&mut self, step: Option<u32>, ped: Option<zrox::ScriptHandle>, now: u64) -> bool {
        match step {
            Some(m) if ped.is_some() && ped == self.ped => self.minutes += m,
            _ => *self = Steady { since: now, minutes: 0, ped },
        }
        self.ped.is_some() && self.minutes >= STEADY_MIN && now >= self.since + STEADY_MS
    }
}

// --- In the game ---------------------------------------------------------------------------------------------------

struct Live {
    on: bool,
    shop: Option<Shop>,
    help_at: u64,
    /// FPVHOST_SHOP_FORCE's `state=`: the record text used instead of the file's at load.
    forced: Option<String>,
    /// The "store not available, drone free" notice was shown this session.
    free_said: bool,
    /// FPVHOST_SHOP_FORCE's `spot=`: the parcel's spot instead of MAILBOX (None inside: beside the player).
    spot: Option<Option<[f32; 3]>>,
}

struct Slot(UnsafeCell<Live>);
unsafe impl Sync for Slot {}
static LIVE: Slot = Slot(UnsafeCell::new(Live { on: false, shop: None, help_at: 0, forced: None, free_said: false, spot: None }));

fn live() -> &'static mut Live {
    // SAFETY: home thread only, like lib.rs's FLIGHT.
    unsafe { &mut *LIVE.0.get() }
}

/// Reads the `shop` setting (and FPVHOST_SHOP_FORCE) while the mod registers.
pub fn configure(module: &mut Mod) {
    // Scripted test runs only: the shop on whatever the setting says.
    if let Some(v) = zrox_rt::win32::env_var("FPVHOST_SHOP_FORCE").filter(|v| !matches!(v.trim(), "" | "0")) {
        let l = live();
        l.forced = v.split(',').find_map(|s| s.trim().strip_prefix("state=")).map(|t| format!("{VERSION} {t}\n"));
        if let Some(t) = v.split(',').find_map(|s| s.trim().strip_prefix("spot=")) {
            l.spot = parse_spot(t);
            log!("larp-fpv: shop: spot={t}: parcel spot {} (Some: that point as the mailbox, None: beside the player), was {MAILBOX:?}", l.spot.map_or(String::from("not understood, unchanged"), |o| format!("{o:?}")));
        }
        log!(
            "larp-fpv: shop: FPVHOST_SHOP_FORCE={v}: shop on for this run, record {:?}; writes the real {RECORD}, and without state= a Buy spends real cash from the loaded save",
            l.forced.as_deref().unwrap_or("from the file")
        );
        l.on = true;
        #[cfg(not(test))]
        module.menu_without_key(Store);
        return;
    }
    if module.setting_bool("shop") != Some(true) {
        return;
    }
    live().on = true;
    #[cfg(not(test))]
    module.menu_without_key(Store);
}

/// FPVHOST_SHOP_FORCE's `spot=`: `player` (beside the player) or `x/y/z`; None if neither.
pub fn parse_spot(t: &str) -> Option<Option<[f32; 3]>> {
    if t.trim() == "player" {
        return Some(None);
    }
    let v: Vec<f32> = t.split('/').map(|n| n.trim().parse::<f32>().ok().filter(|f| f.is_finite())).collect::<Option<_>>()?;
    <[f32; 3]>::try_from(v).ok().map(Some)
}

/// Where the parcel goes: MAILBOX, or the test run's `spot=`.
fn mailbox() -> Option<[f32; 3]> {
    live().spot.unwrap_or(MAILBOX)
}

/// Whether the shop is on this run (phoneapp.rs puts the store's tile on the phone then).
pub fn active() -> bool {
    live().on
}

fn minute_of_day(game: &Game<'_>) -> u32 {
    let (h, m) = game.clock();
    h * 60 + m
}

/// The last write failed: logged once per run of failures.
static WRITE_FAILING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn write_record(game: &Game<'_>, text: &str) -> bool {
    let r = game.write_mod_file(RECORD, text.as_bytes());
    let failing = WRITE_FAILING.swap(r.is_err(), core::sync::atomic::Ordering::Relaxed);
    if let (Err(e), false) = (&r, failing) {
        log!("larp-fpv: shop: {RECORD}: {e}");
    }
    r.is_ok()
}

fn read_record(game: &Game<'_>) -> Record {
    if let Some(t) = &live().forced {
        return Record::Text(t.clone());
    }
    match game.read_mod_text(RECORD) {
        Ok(t) => Record::Text(t),
        // Z-ROX reports every failed read as not found: the folder listings tell a missing file from an unreadable one.
        // Listed directly, since `mod_files` turns a failed listing into an empty folder.
        Err(_) => {
            let (dir, package) = (zrox_rt::sys::exe_dir(), game.mod_info().name);
            let folder = format!("mods\\{package}");
            let levels = [(folder.as_str(), RECORD), ("mods", package.as_str()), ("", "mods")];
            missing_or_unreadable(levels.into_iter().map(|(rel, name)| {
                let list = zrox_rt::sys::list_dir(&zrox_rt::sys::WidePath::join(&[&dir], rel));
                (list.map(|l| l.into_iter().map(|e| e.name).collect()), name)
            }))
        }
    }
}

/// The shop while it is on, loaded on first use once a player exists (a loading screen's clock is no starting point).
fn shop(game: &Game<'_>) -> Option<&'static mut Shop> {
    let l = live();
    if !l.on {
        return None;
    }
    if l.shop.is_none() && game.player().is_ok() {
        l.shop = Some(Shop::load(|| read_record(game), &mut |t: &str| write_record(game, t), || minute_of_day(game)));
    }
    l.shop.as_mut()
}

/// One mod tick (lib.rs). Without a player (a loading screen) the clock moves on without counting.
#[cfg(not(test))]
pub fn tick(game: &Game<'_>) {
    let Some(s) = shop(game) else { return };
    let (g, now) = (here(), game.now_ms());
    if game.player().is_err() {
        s.last = minute_of_day(game);
        steady(g, None, None, now);
        if game.menu_open() {
            game.close_menu();
        }
        return;
    }
    let was = s.state();
    let ped = zrox::commands::player_ped(game);
    s.tick(|| minute_of_day(game), |step| steady(g, step, Some(ped), now), &mut |t: &str| write_record(game, t));
    if was != s.state() && s.state() == Some(State::Delivered) {
        // Sent before any blip exists: says nothing about the map.
        notice(game, "Drone Shop: your FPV drone has been delivered. Take out your phone to see where the parcel is.");
    }
    watch_phone(game, g);
    settle(game, s, g, now);
    parcel(game, s, g, now);
    prompt(game, s, g, now);
}

/// Steps the gate for the countdown and the placement (`Steady`) and logs when it opens or closes. Whether open.
#[cfg(not(test))]
fn steady(g: &mut Here, step: Option<u32>, ped: Option<zrox::ScriptHandle>, now: u64) -> bool {
    let open = g.steady.step(step, ped, now);
    if open != core::mem::replace(&mut g.ready, open) {
        log!("larp-fpv: shop: world gate {} (clock step {step:?}, ped {ped:x?})", if open { "open: the world runs steadily, countdown and placement on" } else { "closed" });
    }
    open
}

/// Takes the parcel and its blip away (the mod unloads).
#[cfg(not(test))]
pub fn unload(game: &Game<'_>) {
    clear(game, here());
}

// The game side of the store, the payment and the parcel. Script commands as (hash, handler RVA on 1.0.2.1); the
// calls and their argument forms are the ones a probe showed working in the game on 2026-12-12.
#[cfg(not(test))]
mod game_side {
    pub const INVENTORY_ID_FROM_PED: (u64, usize) = (0x5c09_919c_ec2d_cb5d, 0x03e8_a2d0); // Ped -> int
    pub const ITEM_QUANTITY: (u64, usize) = (0x0368_8421_1878_0fa2, 0x03e8_a820); // int inventory, Hash item, BOOL -> int
    pub const SPEND_ITEM: (u64, usize) = (0xc18c_6fa3_d796_192a, 0x03e8_b4d0); // int inventory, spend* -> int transaction
    /// The Cash item, and bank_checking (1 once the story gave the player a bank account).
    pub const CASH: u32 = 0x7c40_7083;
    pub const BANK_CHECKING: u32 = 0x33d9_3b8c;
    /// The spend object's type record hash, the fee item "Base" (price 1) and the tag every script spend has at +0x1C.
    pub const SPEND_TYPE: u64 = 0x23d1_4701_18d0_f6ad;
    pub const FEE_BASE: u32 = 0x8f09_ccf8;
    pub const SPEND_TAG: u32 = 0x0390_94f0;
    pub const STORE_PAGE: u32 = 1;
    pub const PHONE_STATE: (u64, usize) = (0xa056_7ffc_02a3_0d36, 0x04c1_35f0); // Ped -> int
    pub const PHONE_ACTIVE: (u64, usize) = (0x7030_af24_5d52_aa90, 0x04c1_8200); // Ped -> BOOL
    pub const PHONE_TASK: (u64, usize) = (0x7d0d_a88a_d501_ad08, 0x04bd_18b0); // IS_PED_RUNNING_MOBILE_PHONE_TASK: Ped, BOOL -> BOOL
    pub const REQUEST_MODEL: (u64, usize) = (0x9db9_03cf_05d7_01c5, 0x0446_1060); // u64
    pub const HAS_MODEL_LOADED: (u64, usize) = (0x622a_2e49_ed7c_4747, 0x0446_95e0); // u64 -> BOOL
}
#[cfg(not(test))]
use game_side::*;

#[cfg(not(test))]
struct Here {
    /// The spend was invoked for this player ped at this time; the cash is watched from the next tick.
    pay: Option<(zrox::ScriptHandle, u64)>,
    /// The placement gate, and whether it was open on the last tick.
    steady: Steady,
    ready: bool,
    /// When the placed parcel is read back once (`check_parcel`).
    check_at: Option<u64>,
    /// The interact control's rising edge, for the pickup.
    context: Edge,
    /// The state the open store page was built for.
    shown: Option<State>,
    /// The store or pickup line is shown again from then.
    line_at: u64,
    /// The pickup line is (or may still be) on screen: cleared once when the player is no longer near.
    line_up: bool,
    parcel: Option<crate::model::Model>,
    parcel_at: Option<zrox::Vec3>,
    /// The blip and the position it was made for (None: the game refused it there).
    blip: Option<(Option<zrox::Blip>, zrox::Vec3)>,
    /// When the blip was last added or checked.
    blip_at: u64,
    failures: u32,
    tried: u64,
    /// When the parcel's model was first requested for the placement under way.
    requested: Option<u64>,
    /// When the unsaved paid result is written again.
    retry_at: u64,
    phone: PhoneWatch,
    /// What `phone_out` answers (None: the phone commands are not the listed handlers), and the readings last logged.
    phone_out: Option<bool>,
    phone_seen: Option<(i32, bool, Option<bool>, bool)>,
}

#[cfg(not(test))]
struct HereSlot(UnsafeCell<Here>);
#[cfg(not(test))]
unsafe impl Sync for HereSlot {}
#[cfg(not(test))]
static HERE: HereSlot = HereSlot(UnsafeCell::new(Here { pay: None, steady: Steady { since: 0, minutes: 0, ped: None }, ready: false, check_at: None, context: Edge { down: false }, shown: None, line_at: 0, line_up: false, parcel: None, parcel_at: None, blip: None, blip_at: 0, failures: 0, tried: 0, requested: None, retry_at: 0, phone: PhoneWatch { out: false, opening: false, held: false, active: false }, phone_out: Some(false), phone_seen: None }));

#[cfg(not(test))]
fn here() -> &'static mut Here {
    // SAFETY: home thread only, like LIVE.
    unsafe { &mut *HERE.0.get() }
}

/// The spend object (+0x00 type record pointer, +0x08 reason, +0x10 currency, +0x14 item, +0x18 count, +0x1C tag)
/// and its type record. Static: the game may keep the pointer past the call (the transaction is queued).
#[cfg(not(test))]
#[repr(C, align(16))]
struct Spend {
    object: [u32; 32],
    record: [u64; 4],
}
#[cfg(not(test))]
struct SpendSlot(UnsafeCell<Spend>);
#[cfg(not(test))]
unsafe impl Sync for SpendSlot {}
#[cfg(not(test))]
static SPEND: SpendSlot = SpendSlot(UnsafeCell::new(Spend { object: [0; 32], record: [0; 4] }));

/// Whether the phone is out as of the shop's last tick (`PhoneWatch`); None: the phone commands are not the listed
/// handlers. For the pickup and for phoneapp.rs's wait before the store opens.
#[cfg(not(test))]
pub fn phone_out() -> Option<bool> {
    here().phone_out
}

/// Steps the phone watch, and logs every change of the readings with the player handle they were read for.
#[cfg(not(test))]
fn watch_phone(game: &Game<'_>, g: &mut Here) {
    if !(crate::peds::checked(game, PHONE_STATE) && crate::peds::checked(game, PHONE_ACTIVE)) {
        if g.phone_out.take().is_some() {
            log!("larp-fpv: shop: the phone commands are not at the listed RVAs: the phone counts as away");
        }
        return;
    }
    let ped = zrox::commands::player_ped(game);
    let mut a = zrox::commands::Args::new();
    a.handle(ped);
    // SAFETY: (Ped) -> int and (Ped) -> BOOL; checked handlers.
    let (state, active) = unsafe { (game.call_by_hash(PHONE_STATE.0, &a, 1), game.call_by_hash(PHONE_ACTIVE.0, &a, 1)) };
    let (state, active) = (state.map_or(-1, |r| r.i32()), active.is_some_and(|r| r.bool()));
    // Only for the log: whether the ped's phone task still runs when the state says otherwise.
    let task = crate::peds::checked(game, PHONE_TASK).then(|| {
        a.bool(false);
        // SAFETY: (Ped, BOOL) -> BOOL; checked handler.
        unsafe { game.call_by_hash(PHONE_TASK.0, &a, 1) }.is_some_and(|r| r.bool())
    });
    let out = g.phone.step(state, active);
    g.phone_out = Some(out);
    if g.phone_seen.replace((state, active, task, out)) != Some((state, active, task, out)) {
        let why = if g.phone.held() { ", held out against the state (it fell during the opening animation)" } else { "" };
        log!("larp-fpv: shop: phone state {state} active {active} task {task:?} ped {ped:x?}: {}{why}", if out { "out" } else { "away" });
    }
}

#[cfg(not(test))]
fn write<'a>(game: &'a Game<'_>) -> impl FnMut(&str) -> bool + 'a {
    move |t: &str| write_record(game, t)
}

/// Asks the game to load a model and says whether it is loaded; None if either handler is not the expected one.
#[cfg(not(test))]
fn request_model(game: &Game<'_>, hash: u64) -> Option<bool> {
    if !(crate::peds::checked(game, REQUEST_MODEL) && crate::peds::checked(game, HAS_MODEL_LOADED)) {
        return None;
    }
    // SAFETY: (u64 model hash) and (u64 model hash) -> BOOL; checked handlers.
    let loaded = unsafe {
        game.call_by_hash(REQUEST_MODEL.0, zrox::commands::Args::new().u64(hash), 0);
        game.call_by_hash(HAS_MODEL_LOADED.0, zrox::commands::Args::new().u64(hash), 1)
    };
    Some(loaded.is_some_and(|r| r.bool()))
}

/// The player's inventory id (negative on this build; 0 and -1 mean none).
#[cfg(not(test))]
fn inventory(game: &Game<'_>, ped: zrox::ScriptHandle) -> Option<i32> {
    if !crate::peds::checked(game, INVENTORY_ID_FROM_PED) {
        return None;
    }
    let mut a = zrox::commands::Args::new();
    a.handle(ped);
    // SAFETY: (Ped) -> int; checked handler.
    unsafe { game.call_by_hash(INVENTORY_ID_FROM_PED.0, &a, 1) }.map(|r| r.i32()).filter(|&i| i != 0 && i != -1)
}

#[cfg(not(test))]
fn quantity(game: &Game<'_>, inv: i32, item: u32) -> Option<u32> {
    if !crate::peds::checked(game, ITEM_QUANTITY) {
        return None;
    }
    let mut a = zrox::commands::Args::new();
    a.i32(inv).u32(item).bool(false);
    // SAFETY: (int, Hash, BOOL) -> int; checked handler.
    unsafe { game.call_by_hash(ITEM_QUANTITY.0, &a, 1) }.and_then(|r| u32::try_from(r.i32()).ok())
}

/// `count` x the fee item "Base" from the wallet (the currency field is ignored by the game).
#[cfg(not(test))]
fn spend(game: &Game<'_>, inv: i32, count: u32) {
    // SAFETY: home thread only; nothing else holds SPEND.
    let s = unsafe { &mut *SPEND.0.get() };
    s.record = [0, 0, SPEND_TYPE, 0];
    let rec = s.record.as_mut_ptr() as u64;
    s.object = [0; 32];
    s.object[..8].copy_from_slice(&[rec as u32, (rec >> 32) as u32, zrox_rt::hash::joaat("purchased"), 0, zrox_rt::hash::joaat("cash"), FEE_BASE, count, SPEND_TAG]);
    log!("larp-fpv: shop: spend {count}: object at {:#x}: {:08x?}, record at {rec:#x}: {:016x?}", s.object.as_ptr() as usize, &s.object[..10], s.record);
    let mut a = zrox::commands::Args::new();
    a.i32(inv).ptr(s.object.as_mut_ptr());
    // SAFETY: (int inventory, spend*) -> int; the caller checked the handler; the object and its record are static.
    let r = unsafe { game.call_by_hash(SPEND_ITEM.0, &a, 1) };
    log!("larp-fpv: shop: spend {count} invoked (inventory {inv}), returned {:?}", r.map(|r| r.u64()));
}

/// Buy (Shop::buy) with the game's inventory, cash and spend command.
#[cfg(not(test))]
fn buy(game: &Game<'_>, s: &mut Shop, g: &mut Here, ped: zrox::ScriptHandle, now: u64) {
    let inv = inventory(game, ped);
    let account = inv.and_then(|i| quantity(game, i, BANK_CHECKING)).map(|q| q > 0);
    let cash = inv.and_then(|i| quantity(game, i, CASH));
    // may_buy's Ok means the inventory was read.
    let spent = s.buy(account, cash, &mut write(game), || match inv.filter(|_| crate::peds::checked(game, SPEND_ITEM)) {
        Some(inv) => {
            spend(game, inv, PRICE);
            true
        }
        None => {
            log!("larp-fpv: shop: the spend command is not at the listed RVA: not invoked");
            false
        }
    });
    match spent {
        Ok(()) => {
            g.pay = Some((ped, now));
            notice(game, "Drone Shop: paying...");
        }
        Err(why) => {
            notice(game, &format!("Drone Shop: {why}"));
        }
    }
}

/// The ticks after the spend: the cash decides only the log line; every outcome is Ordered (R1). A way out of Paying
/// that could not be written (this outcome, the start's recovery or the NotSpent revert) is written again every
/// WRITE_RETRY_MS.
#[cfg(not(test))]
fn settle(game: &Game<'_>, s: &mut Shop, g: &mut Here, now: u64) {
    let Some(State::Paying { price, cash_before }) = s.state() else {
        g.pay = None;
        return;
    };
    let retry = s.unsaved.is_some();
    let e = match s.unsaved {
        Some(_) if now < g.retry_at => return,
        Some(e) => e,
        None => {
            let Some((ped, at)) = g.pay else { return };
            let me = zrox::commands::player_ped(game);
            let cash = inventory(game, me).and_then(|i| quantity(game, i, CASH));
            let waited = now.saturating_sub(at);
            let Some(p) = payment(cash_before, price, cash, me == ped, waited) else { return };
            g.pay = None;
            log!("larp-fpv: shop: payment {p:?}: cash {cash_before} before, {cash:?} {waited} ms after the spend");
            Event::Paid(p)
        }
    };
    g.retry_at = now + WRITE_RETRY_MS;
    if s.resolve(e, &mut write(game)) {
        // The NotSpent revert already had its notice from Buy.
        if e != Event::NotSpent {
            notice(game, &format!("Drone Shop: order placed, ${price} paid. Your FPV drone is on its way."));
        }
    } else if !retry {
        // Paying stays in the file: retried here, and the next start resolves it to Ordered, never spending again.
        log!("larp-fpv: shop: payment: the record still says paying; written again every {WRITE_RETRY_MS} ms (or the next start makes it ordered)");
    }
}

/// Delivered: the parcel prop and its blip, placed with retries (R4); anything else: both removed.
#[cfg(not(test))]
fn parcel(game: &Game<'_>, s: &mut Shop, g: &mut Here, now: u64) {
    use zrox::Vec3;
    if s.state() != Some(State::Delivered) {
        clear(game, g);
        return;
    }
    let Ok(me) = game.player() else { return };
    let Ok(at) = me.position() else { return };
    let spot = parcel_spot(mailbox(), g.failures);
    // Placed only once the world runs (Steady), from the position read on this tick.
    if g.ready && !g.parcel.as_ref().is_some_and(|m| m.alive()) && now >= g.tried + PLACE_RETRY_MS {
        let target = match spot {
            Spot::GiveUp => {
                g.tried = now;
                log!("larp-fpv: shop: the parcel could not be placed {} times: handed over", g.failures);
                if s.apply(Event::PickedUp, &mut write(game)) {
                    notice(game, "Drone Shop: the courier handed you the drone directly. F2 flies it.");
                    log!("larp-fpv: shop: DONE owned (handed over)");
                }
                return;
            }
            Spot::Mailbox([x, y, z]) => Some(Vec3::new(x, y, z)).filter(|m| at.distance(*m) < NEAR_MAILBOX_M),
            // On the ground 1.2 m to the player's right, else left, on foot only (not beside a moving car). A side is
            // taken only if a line at hip height reaches it (not into a wall); the ground is looked for from 0.5 m
            // above hip height (about 1.5 m above the ground, under porch roofs and awnings) down.
            Spot::BesidePlayer => matches!(me.vehicle(), Ok(None)).then_some(()).and_then(|()| {
                let right = zrox_rt::math::basis(me.heading().unwrap_or(0.0))[0] * 1.2;
                let clear = |t: Vec3| matches!(game.raycast(at, t, zrox::query::Hits::MAP, Some(&me.entity())), Ok(None));
                let t = [at + right, at - right].into_iter().find(|t| clear(*t))?;
                let hit = game.raycast(t + Vec3::UP * 0.5, t - Vec3::UP * 10.0, zrox::query::Hits::MAP, Some(&me.entity()));
                Some(Vec3::new(t.x, t.y, hit.ok().flatten().map_or(at.z - 1.0, |h| h.position.z)))
            }),
        };
        // Requested first: created without a request, this prop was alive but not drawn. Asked each tick
        // until loaded; refused (handler) or not loaded in LOAD_MS counts as a failed placement.
        let loaded = target.and_then(|_| request_model(game, crate::model::HASH));
        let since = *g.requested.get_or_insert(now);
        if target.is_none() {
            // Far from the spot or in a vehicle: looked at again after PLACE_RETRY_MS, not every tick.
            g.requested = None;
            g.tried = now;
        } else if loaded == Some(false) && now < since + LOAD_MS {
            // Still loading.
        } else if let Some(t) = target {
            g.requested = None;
            g.tried = now;
            let rows = zrox_rt::math::basis(me.heading().unwrap_or(0.0));
            let prop = match loaded {
                // Model::create lowers by the drone's DROP; the parcel sits on the ground.
                Some(true) => zrox_rt::engine::lookup_model(crate::model::HASH).and_then(|_| crate::model::Model::create(crate::model::HASH, t + Vec3::UP * crate::model::DROP, rows)),
                Some(false) => {
                    log!("larp-fpv: shop: the parcel model did not load in {LOAD_MS} ms");
                    None
                }
                None => {
                    log!("larp-fpv: shop: REQUEST_MODEL or HAS_MODEL_LOADED is not the expected handler");
                    None
                }
            };
            match prop {
                Some(m) => {
                    log!("larp-fpv: shop: parcel placed ({spot:?}) at ({:.2}, {:.2}, {:.2}) as {:#x}, player at ({:.2}, {:.2}, {:.2})", t.x, t.y, t.z, m.address(), at.x, at.y, at.z);
                    g.parcel = Some(m);
                    g.parcel_at = Some(t);
                    g.check_at = Some(now + CHECK_MS);
                }
                None => {
                    g.failures += 1;
                    log!("larp-fpv: shop: parcel placement {} failed ({spot:?})", g.failures);
                }
            }
        }
    }
    if g.check_at.is_some_and(|c| now >= c) {
        g.check_at = None;
        check_parcel(game, g, at);
    }
    // The blip marks the parcel, or the mailbox until the parcel is there.
    let mark = g.parcel_at.or(match spot {
        Spot::Mailbox([x, y, z]) => Some(Vec3::new(x, y, z)),
        _ => None,
    });
    // A blip the game dropped (a save reload) or refused is added again every BLIP_RETRY_MS.
    let check = now >= g.blip_at + BLIP_RETRY_MS;
    let gone = check && !g.blip.and_then(|(b, _)| b).is_some_and(|b| game.blip_exists(b));
    if check {
        g.blip_at = now;
    }
    if let Some(p) = mark.filter(|p| gone || g.blip.map(|(_, q)| q) != Some(*p)) {
        g.blip_at = now;
        if let Some((Some(b), _)) = g.blip.take() {
            let _ = game.remove_blip(b);
        }
        let b = game.add_blip(zrox::BlipType::LOCATION, p);
        log!("larp-fpv: shop: parcel blip at ({:.2}, {:.2}, {:.2}): {:?}", p.x, p.y, p.z, b.as_ref().map(|b| b.id()));
        if let Ok(b) = b {
            let _ = game.set_blip_name(b, "FPV drone parcel");
        }
        g.blip = Some((b.ok(), p));
    }
}

/// One line a few seconds after placement, to tell a prop that is not drawn, hidden or under the ground: where it is,
/// whether it is alive and has its drawable, the map's ground under it, and where the player is.
#[cfg(not(test))]
fn check_parcel(game: &Game<'_>, g: &Here, player: zrox::Vec3) {
    use zrox::Vec3;
    let Some(m) = g.parcel.as_ref() else { return };
    let alive = m.alive();
    // SAFETY: read only while the slot check says it is still our live object.
    let (at, drawable) = if alive { unsafe { (Some(zrox_rt::engine::position(m.address())), zrox_rt::engine::rd::<usize>(m.address() + zrox_rt::layout::game::ENTITY_DRAWABLE) != 0) } } else { (None, false) };
    let ground = at.and_then(|p| game.raycast(p + Vec3::UP * 1.0, p - Vec3::UP * 10.0, zrox::query::Hits::MAP, None).ok().flatten().map(|h| h.position.z));
    log!(
        "larp-fpv: shop: parcel check: alive {alive}, drawable {drawable}, at {:?} (placed at {:?}), map ground under it {:?}, player at ({:.2}, {:.2}, {:.2}), {:.1} m away",
        at.map(|p| (p.x, p.y, p.z)),
        g.parcel_at.map(|p| (p.x, p.y, p.z)),
        ground,
        player.x,
        player.y,
        player.z,
        at.map_or(f32::NAN, |p| p.distance(player))
    );
}

#[cfg(not(test))]
fn clear(game: &Game<'_>, g: &mut Here) {
    if let Some(m) = g.parcel.take() {
        m.remove();
        log!("larp-fpv: shop: parcel removed");
    }
    if let Some((Some(b), _)) = g.blip.take() {
        let _ = game.remove_blip(b);
    }
    g.blip = None;
    g.parcel_at = None;
}

/// At the parcel, on foot, with the phone away and the store closed: the pickup line, and a press of the interact control
/// picks it up (a press, not a hold: the control reads pressed for only about 0.24 s however long the button is held,
/// run G2). An open store page is built again when the state moves on (paid, delivered, handed over).
#[cfg(not(test))]
fn prompt(game: &Game<'_>, s: &mut Shop, g: &mut Here, now: u64) {
    use zrox::controls;
    let Some(state) = s.state() else { return };
    let Ok(me) = game.player() else { return };
    if game.menu_open() && g.shown != Some(state) {
        game.open_menu();
    }
    let overlay = crate::bridge::get().is_ok_and(|b| b.overlay_open());
    let near = state == State::Delivered
        && matches!(me.vehicle(), Ok(None))
        && g.parcel.as_ref().is_some_and(|m| m.alive())
        && matches!((me.position(), g.parcel_at), (Ok(p), Some(q)) if in_reach(p, q))
        && phone_out() != Some(true)
        && !game.menu_open();
    let press = g.context.rose(state == State::Delivered && controls::pressed(game, controls::CONTEXT));
    if near && !overlay && press {
        log!("larp-fpv: shop: pickup pressed at the parcel");
        g.line_at = now + MESSAGE_MS;
        // The notice below replaces the line; nothing of ours left to clear.
        g.line_up = false;
        if s.apply(Event::PickedUp, &mut write(game)) {
            clear(game, g);
            notice(game, "Drone Shop: you picked up your FPV drone. F2 flies it.");
            log!("larp-fpv: shop: DONE owned (picked up)");
        } else {
            notice(game, "Drone Shop: the pickup could not be saved. Try again.");
        }
    }
    if near && now >= g.line_at {
        g.line_at = now + LINE_EVERY_MS;
        g.line_up = true;
        notice(game, PICKUP_LINE);
    } else if !near && core::mem::take(&mut g.line_up) {
        // Out of reach, phone out, store open or no longer Delivered: the line goes at once, cleared only this once.
        let _ = game.clear_help_text();
        g.line_at = 0;
    }
}

/// The parcel may be alive but out of reach (under water, say): placed again beside the player, with the same rules
/// and failure count (R4), so a spot that keeps failing still ends in the hand-over.
#[cfg(not(test))]
fn bring_parcel(g: &mut Here) {
    if let Some(m) = g.parcel.take() {
        m.remove();
    }
    g.parcel_at = None;
    if mailbox().is_some() {
        g.failures = g.failures.max(PLACE_TRIES);
    }
    g.tried = 0;
    log!("larp-fpv: shop: parcel to be placed again beside the player (failures {})", g.failures);
}

/// The store's rows now, with the cash and bank account read only where the state needs them.
#[cfg(not(test))]
fn rows_now(game: &Game<'_>, state: State, g: &Here) -> Vec<(zrox::Row, StoreAction)> {
    let (account, cash) = match state {
        State::NotOwned => {
            let inv = inventory(game, zrox::commands::player_ped(game));
            (inv.and_then(|i| quantity(game, i, BANK_CHECKING)).map(|q| q > 0), inv.and_then(|i| quantity(game, i, CASH)))
        }
        _ => (None, None),
    };
    store_rows(state, account, cash, matches!(parcel_spot(mailbox(), g.failures), Spot::Mailbox(_)))
}

/// The Drone Store: a Z-ROX menu page, opened by phoneapp.rs once the player selected its tile and the phone is away.
#[cfg(not(test))]
struct Store;

#[cfg(not(test))]
impl zrox::MenuHandler for Store {
    fn open(&mut self, game: &Game<'_>) -> Result<zrox::Page> {
        let state = shop(game).and_then(|s| s.state()).ok_or(Error::NotFound)?;
        let g = here();
        g.shown = Some(state);
        Ok(zrox::Page::new(STORE_PAGE, "Drone Store", rows_now(game, state, g).into_iter().map(|(r, _)| r).collect()))
    }

    fn event(&mut self, game: &Game<'_>, menu: &mut zrox::Menu, event: zrox::menu::Event) -> Result<()> {
        let (Some(s), g) = (shop(game), here()) else { return Ok(()) };
        match event {
            zrox::menu::Event::Selected { row, .. } => {
                let Some(state) = s.state() else { return Ok(()) };
                let now = game.now_ms();
                let action = rows_now(game, state, g).get(row).map(|r| r.1);
                log!("larp-fpv: shop: store row {row} selected in {state:?}: {action:?}");
                match action {
                    Some(StoreAction::Order) => {
                        g.line_at = now + MESSAGE_MS;
                        buy(game, s, g, zrox::commands::player_ped(game), now);
                    }
                    Some(StoreAction::BringParcel) => {
                        g.line_at = now + MESSAGE_MS;
                        bring_parcel(g);
                        notice(game, "Drone Shop: the courier brings your parcel to you.");
                    }
                    Some(StoreAction::Nothing) | None => {}
                }
                if let (Some(p), Some(st)) = (menu.page_mut(), s.state()) {
                    p.set_rows(rows_now(game, st, g).into_iter().map(|(r, _)| r).collect());
                    g.shown = Some(st);
                }
            }
            zrox::menu::Event::Closed => log!("larp-fpv: shop: store closed"),
            _ => {}
        }
        Ok(())
    }
}

/// F2's gate: refused (with a help text, at most every HELP_EVERY_MS) while the shop is on and the drone not owned.
/// Allowed instead once the store's tile is off for the session (`free_pass`), with one notice per session.
pub fn gate(game: &Game<'_>) -> Result<()> {
    let state = shop(game).and_then(|s| s.state());
    #[cfg(not(test))]
    if free_pass(live().on, state, crate::phoneapp::tile_available()) {
        if !core::mem::replace(&mut live().free_said, true) {
            log!("larp-fpv: shop: the Drone Store tile is off this session: F2 flies for free in {state:?} until the next start (record unchanged)");
            notice(game, "Drone Shop: the Drone Store is not available in this session. Your FPV drone is free until the next start.");
        }
        return Ok(());
    }
    let Some(text) = refusal(live().on, state) else { return Ok(()) };
    let now = game.now_ms();
    if now >= live().help_at {
        live().help_at = now + HELP_EVERY_MS;
        log!("larp-fpv: shop: F2 refused in {state:?}");
        notice(game, text);
    }
    Err(Error::Refused(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [State; 5] = [
        State::NotOwned,
        State::Paying { price: 1500, cash_before: 2000 },
        State::Ordered { remaining_min: 42 },
        State::Delivered,
        State::Owned,
    ];

    fn ordered(m: u32) -> State {
        State::Ordered { remaining_min: m }
    }

    /// A shop loaded from a record of `state` at `clock`.
    fn shop_in(state: State, clock: u32) -> Shop {
        Shop::load(|| Record::Text(encode(state)), &mut |_: &str| true, || clock)
    }

    /// A shop in `Paying` as Buy leaves it (load would resolve a recorded Paying).
    fn paying_shop(paying: State) -> Shop {
        Shop { state: Some(paying), saved: Some(paying), last: 0, unsaved: None, write_failing: false }
    }

    #[test]
    fn buy_spends_only_after_paying_is_written() {
        let mut spends = 0;
        // The write fails: no spend, still NotOwned.
        let mut s = Shop::load(|| Record::Missing, &mut |_: &str| true, || 0);
        assert!(s.buy(Some(true), Some(PRICE), &mut |_: &str| false, || { spends += 1; true }).is_err());
        assert_eq!((spends, s.state()), (0, Some(State::NotOwned)));
        // Preconditions fail: no write, no spend.
        assert_eq!(s.buy(Some(true), Some(PRICE - 1), &mut |_: &str| panic!("no write"), || { spends += 1; true }), Err("Not enough cash."));
        assert_eq!(spends, 0);
        // The spend command was not invoked (handler check failed): NotSpent, back to NotOwned.
        let mut written = Vec::new();
        assert!(s.buy(Some(true), Some(800), &mut |t: &str| { written.push(String::from(t)); true }, || { spends += 1; false }).is_err());
        assert_eq!((spends, s.state()), (1, Some(State::NotOwned)));
        assert_eq!(written, ["1 paying 500 800\n", "1 not_owned\n"]);
        // The normal path: Paying written first, then exactly one spend, and Paying stays for the payment's ticks.
        let written = core::cell::RefCell::new(Vec::new());
        let mut at_spend = Vec::new();
        assert_eq!(
            s.buy(Some(true), Some(800), &mut |t: &str| { written.borrow_mut().push(String::from(t)); true }, || { spends += 1; at_spend.push(written.borrow().len()); true }),
            Ok(())
        );
        assert_eq!((spends, at_spend), (2, vec![1]), "one spend, after the one write");
        assert_eq!(written.into_inner(), ["1 paying 500 800\n"]);
        assert_eq!(s.state(), Some(State::Paying { price: PRICE, cash_before: 800 }));
        // Paying: a second Buy is refused before any write or spend.
        assert!(s.buy(Some(true), Some(800), &mut |_: &str| panic!("no write"), || panic!("no second spend")).is_err());
    }

    #[test]
    fn a_paid_result_that_cannot_be_written_is_kept_for_a_retry() {
        let paying = State::Paying { price: PRICE, cash_before: 800 };
        let mut s = paying_shop(paying);
        assert!(!s.resolve(Event::Paid(Payment::Exact), &mut |_: &str| false));
        assert_eq!((s.state(), s.unsaved), (Some(paying), Some(Event::Paid(Payment::Exact))));
        assert!(!s.resolve(Event::Paid(Payment::Exact), &mut |_: &str| false), "still failing");
        assert_eq!(s.unsaved, Some(Event::Paid(Payment::Exact)));
        let mut written = Vec::new();
        assert!(s.resolve(Event::Paid(Payment::Exact), &mut |t: &str| { written.push(String::from(t)); true }));
        assert_eq!((s.state(), s.unsaved), (Some(ordered(DELIVERY_MIN)), None));
        assert_eq!(written, [encode(ordered(DELIVERY_MIN))]);
        // Outside Paying nothing is kept.
        assert!(!s.resolve(Event::Paid(Payment::Exact), &mut |_: &str| false));
        assert_eq!(s.unsaved, None);
    }

    #[test]
    fn transitions() {
        use Event as E;
        let paying = State::Paying { price: 1500, cash_before: 2000 };
        assert_eq!(next(State::NotOwned, E::Buy { price: 1500, cash: 2000 }), paying);
        assert_eq!(next(State::NotOwned, E::Buy { price: 1500, cash: 1500 }), State::Paying { price: 1500, cash_before: 1500 });
        assert_eq!(next(State::NotOwned, E::Buy { price: 1500, cash: 1499 }), State::NotOwned, "cash below price");
        assert_eq!(next(paying, E::NotSpent), State::NotOwned);
        assert_eq!(next(paying, E::Start), ordered(DELIVERY_MIN));
        assert_eq!(next(ordered(30), E::Minutes(10)), ordered(20));
        assert_eq!(next(ordered(30), E::Minutes(30)), State::Delivered);
        assert_eq!(next(ordered(30), E::Minutes(u32::MAX)), State::Delivered);
        assert_eq!(next(State::Delivered, E::PickedUp), State::Owned);
        // Buy only from NotOwned: no second spend can start.
        for s in ALL.into_iter().filter(|s| *s != State::NotOwned) {
            assert_eq!(next(s, E::Buy { price: 1, cash: 1_000_000 }), s, "{s:?}");
        }
        // Start changes only Paying.
        for s in ALL.into_iter().filter(|s| !matches!(s, State::Paying { .. })) {
            assert_eq!(next(s, E::Start), s, "{s:?}");
        }
        assert_eq!(next(State::Owned, E::PickedUp), State::Owned);
        assert_eq!(next(State::NotOwned, E::Minutes(5)), State::NotOwned);
    }

    #[test]
    fn no_way_back_to_not_owned_and_paid_only_in_paying() {
        let pay = [Payment::Exact, Payment::Delta(-3), Payment::Timeout, Payment::PedChanged, Payment::Unreadable];
        let events = [Event::Start, Event::Buy { price: 1500, cash: 2000 }, Event::NotSpent, Event::Minutes(1), Event::PickedUp];
        for s in ALL {
            for e in events.into_iter().chain(pay.map(Event::Paid)) {
                let to = next(s, e);
                let paying = matches!(s, State::Paying { .. });
                if to == State::NotOwned {
                    assert!(s == State::NotOwned || (paying && e == Event::NotSpent), "{s:?} --{e:?}--> NotOwned");
                }
                if matches!(e, Event::Paid(_)) && !paying {
                    assert_eq!(to, s, "{e:?} outside Paying");
                }
            }
        }
    }

    #[test]
    fn every_payment_outcome_after_the_spend_ends_ordered() {
        let paying = State::Paying { price: 1500, cash_before: 2000 };
        for p in [Payment::Exact, Payment::Delta(-3), Payment::Delta(0), Payment::Delta(250), Payment::Timeout, Payment::PedChanged, Payment::Unreadable] {
            assert_eq!(next(paying, Event::Paid(p)), ordered(DELIVERY_MIN), "{p:?}");
            let mut s = paying_shop(paying);
            assert!(s.apply(Event::Paid(p), &mut |_: &str| true));
            assert_eq!(s.state(), Some(ordered(DELIVERY_MIN)));
        }
        let mut s = paying_shop(paying);
        assert!(s.apply(Event::NotSpent, &mut |_: &str| true));
        assert_eq!(s.state(), Some(State::NotOwned), "spend not invoked");
    }

    #[test]
    fn paying_found_at_start_is_ordered_and_written() {
        let mut written = Vec::new();
        let s = Shop::load(|| Record::Text(String::from("1 paying 1500 2000\n")), &mut |t: &str| { written.push(String::from(t)); true }, || 600);
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN)));
        assert_eq!(written, [encode(ordered(DELIVERY_MIN))]);
        // The write fails: still Paying in memory (and in the file), resolved again next start; F2 refused meanwhile.
        let s = Shop::load(|| Record::Text(String::from("1 paying 1500 2000\n")), &mut |_: &str| false, || 600);
        assert_eq!(s.state(), Some(State::Paying { price: 1500, cash_before: 2000 }));
    }

    #[test]
    fn a_failed_recovery_write_at_start_is_retried() {
        // The start's Paying -> Ordered cannot be written once: still Paying, kept for a retry, no Buy meanwhile.
        let mut s = Shop::load(|| Record::Text(String::from("1 paying 500 800\n")), &mut |_: &str| false, || 600);
        assert_eq!((s.state(), s.unsaved), (Some(State::Paying { price: 500, cash_before: 800 }), Some(Event::Start)));
        assert!(s.buy(Some(true), Some(9000), &mut |_: &str| panic!("no write"), || panic!("no spend")).is_err());
        let mut written = Vec::new();
        assert!(s.resolve(Event::Start, &mut |t: &str| { written.push(String::from(t)); true }));
        assert_eq!((s.state(), s.unsaved), (Some(ordered(DELIVERY_MIN)), None));
        assert_eq!(written, [encode(ordered(DELIVERY_MIN))]);
        // The order proceeds without a restart.
        s.tick(|| 601, |_| true, &mut |_: &str| true);
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN - 1)));
    }

    #[test]
    fn a_failed_not_spent_write_is_retried_without_a_second_spend() {
        let mut s = Shop::load(|| Record::Missing, &mut |_: &str| true, || 0);
        let mut spends = 0;
        let mut writes = 0;
        // Paying is written, the spend is not invoked, the revert's write fails.
        let r = s.buy(Some(true), Some(800), &mut |_: &str| { writes += 1; writes == 1 }, || { spends += 1; false });
        assert!(r.is_err());
        assert_eq!((s.state(), s.unsaved), (Some(State::Paying { price: PRICE, cash_before: 800 }), Some(Event::NotSpent)));
        assert!(s.buy(Some(true), Some(800), &mut |_: &str| panic!("no write"), || panic!("no second spend")).is_err());
        assert!(!s.resolve(Event::NotSpent, &mut |_: &str| false), "fails again");
        assert_eq!(s.unsaved, Some(Event::NotSpent));
        assert!(s.resolve(Event::NotSpent, &mut |_: &str| true));
        assert_eq!((s.state(), s.unsaved, spends), (Some(State::NotOwned), None, 1));
    }

    #[test]
    fn the_pickup_press_rearms() {
        let mut e = Edge::default();
        // Press, release, press again.
        assert_eq!([true, true, false, true].map(|d| e.rose(d)), [true, false, false, true]);
        // A press out of reach uses its edge there; the next press at the parcel picks it up.
        let mut e = Edge::default();
        let mut s = shop_in(State::Delivered, 0);
        let pickup = |s: &mut Shop, e: &mut Edge, down: bool, near: bool, ok: bool| {
            if e.rose(down) && near {
                s.apply(Event::PickedUp, &mut |_: &str| ok);
            }
        };
        pickup(&mut s, &mut e, true, false, true);
        pickup(&mut s, &mut e, false, false, true);
        assert_eq!(s.state(), Some(State::Delivered));
        // The first press at the parcel cannot be saved; the next one is.
        pickup(&mut s, &mut e, true, true, false);
        assert_eq!(s.state(), Some(State::Delivered));
        pickup(&mut s, &mut e, true, true, true);
        assert_eq!(s.state(), Some(State::Delivered), "still the same press");
        pickup(&mut s, &mut e, false, true, true);
        pickup(&mut s, &mut e, true, true, true);
        assert_eq!(s.state(), Some(State::Owned));
    }

    #[test]
    fn a_failed_write_stops_buy_before_the_spend() {
        let mut s = Shop::load(|| Record::Missing, &mut |_: &str| true, || 0);
        assert!(!s.apply(Event::Buy { price: 10, cash: 20 }, &mut |_: &str| false));
        assert_eq!(s.state(), Some(State::NotOwned), "reverted: the caller spends only on true and Paying");
        let mut written = Vec::new();
        assert!(s.apply(Event::Buy { price: 10, cash: 20 }, &mut |t: &str| { written.push(String::from(t)); true }));
        assert_eq!(s.state(), Some(State::Paying { price: 10, cash_before: 20 }));
        assert_eq!(written, ["1 paying 10 20\n"]);
    }

    #[test]
    fn the_record_as_read() {
        assert_eq!(Shop::load(|| Record::Missing, &mut |_: &str| true, || 0).state(), Some(State::NotOwned));
        let mut s = Shop::load(|| Record::Unreadable, &mut |_: &str| panic!("no write"), || 0);
        assert_eq!(s.state(), None);
        assert!(!s.apply(Event::Buy { price: 1, cash: 9 }, &mut |_: &str| panic!("no write")), "no buying");
        for bad in ["", "garbage", "2 owned", "1 ordered", "1 ordered x", "1 ordered -5", "1 paying 5", "1 owned extra", "1 sold"] {
            let s = Shop::load(|| Record::Text(String::from(bad)), &mut |_: &str| true, || 0);
            assert_eq!(s.state(), Some(State::Owned), "{bad:?}");
        }
    }

    #[test]
    fn encode_parse_round_trip() {
        for s in ALL.into_iter().chain([ordered(0), ordered(DELIVERY_MIN), State::Paying { price: 0, cash_before: u32::MAX }]) {
            assert_eq!(parse(&encode(s)), Some(s), "{s:?}");
        }
        assert_eq!(parse("  1   ordered   7  \r\n"), Some(ordered(7)));
        for bad in ["", "\n", "1", "owned", "0 owned", "1 Owned", "1 ordered 7 8", "1 paying 1 2 3", "1 ordered 99999999999"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn countdown_by_the_clock() {
        assert_eq!(elapsed(600, 601), Some(1), "a normal one-minute step");
        assert_eq!(elapsed(600, 600), Some(0));
        assert_eq!(elapsed(23 * 60 + 59, 0), Some(1), "midnight");
        assert_eq!(elapsed(23 * 60 + 58, 2), Some(4), "across midnight");
        assert_eq!(elapsed(600, 600 + MAX_STEP_MIN), Some(MAX_STEP_MIN));
        assert_eq!(elapsed(600, 600 + MAX_STEP_MIN + 1), None);
        assert_eq!(elapsed(600, 590), None, "backward clock");
        assert_eq!(elapsed(600, 600 + 720), None, "a 12-hour jump");
        assert_eq!(elapsed(1300, 1300 + 720 - DAY_MIN), None, "12 hours across midnight");
        // Run G2: the clock at load, then the save's time 276 minutes later.
        assert_eq!(elapsed(12 * 60 + 19, 16 * 60 + 55), None, "the load jump");

        let mut writes = Vec::new();
        let mut s = shop_in(ordered(30), 23 * 60 + 55);
        let mut w = |t: &str| { writes.push(String::from(t)); true };
        // Several small steps, across midnight: in memory until WRITE_EVERY_MIN has passed since the last write.
        for (clock, step, left) in [(23 * 60 + 56, 1, 29), (23 * 60 + 58, 2, 27), (23 * 60 + 59, 1, 26), (0, 1, 25), (2, 2, 23), (2, 0, 23), (5, 3, 20)] {
            assert_eq!(s.tick(|| clock, |_| true, &mut w), Some(step), "{clock}");
            assert_eq!(s.state(), Some(ordered(left)), "{clock}");
        }
        assert_eq!(s.tick(|| 4, |_| true, &mut w), None, "backward: nothing");
        assert_eq!(s.tick(|| 4 + 720, |_| true, &mut w), None, "a 12-hour jump: nothing");
        assert_eq!(s.tick(|| 4 + 720 + 6, |_| true, &mut w), None, "a step just over the cap: nothing");
        assert_eq!(s.state(), Some(ordered(20)));
        for m in 1..=20 {
            s.tick(|| 4 + 726 + m, |_| true, &mut w);
        }
        assert_eq!(s.state(), Some(State::Delivered));
        drop(w);
        assert_eq!(writes, ["1 ordered 20\n", "1 ordered 10\n", "1 delivered\n"]);
    }

    #[test]
    fn the_load_jump_does_not_deliver() {
        // Runs G2, H1: record "ordered 2", the shop loaded on the default clock, the save's time 276 minutes later, then
        // the clock runs during the load-in camera while the gate is still closed (new ped, not yet 15 s steady).
        let (a, b) = (Some(zrox::ScriptHandle([1, 2])), Some(zrox::ScriptHandle([1, 3])));
        let mut s = shop_in(ordered(2), 12 * 60 + 18);
        let mut g = Steady::default();
        let mut tick = |s: &mut Shop, clock: u32, ped, now: u64| s.tick(|| clock, |step| g.step(step, ped, now), &mut |_: &str| true);
        assert_eq!(tick(&mut s, 16 * 60 + 54, a, 1000), None, "the load jump");
        assert_eq!(tick(&mut s, 16 * 60 + 55, a, 3000), Some(1));
        assert_eq!(tick(&mut s, 16 * 60 + 56, b, 10_000), Some(1), "the ped replaced at the end of the load");
        assert_eq!(s.state(), Some(ordered(2)), "minutes while the gate is closed are not counted");
        assert_eq!(tick(&mut s, 16 * 60 + 57, b, 17_000), Some(1));
        assert_eq!(tick(&mut s, 16 * 60 + 58, b, 24_000), Some(1));
        assert_eq!(s.state(), Some(ordered(2)), "the gate opens only at 10 s + STEADY_MS");
        assert_eq!(tick(&mut s, 16 * 60 + 58, b, 25_000), Some(0), "the gate opens");
        assert_eq!(s.state(), Some(ordered(2)));
        tick(&mut s, 16 * 60 + 59, b, 31_000);
        assert_eq!(s.state(), Some(ordered(1)));
        tick(&mut s, 17 * 60, b, 38_000);
        assert_eq!(s.state(), Some(State::Delivered));
    }

    #[test]
    fn the_spot_switch() {
        assert_eq!(parse_spot("player"), Some(None));
        assert_eq!(parse_spot("-2325.5/-5550.13/1.93"), Some(Some([-2325.5, -5550.13, 1.93])));
        assert_eq!(parse_spot(" 1 / 2 / 3 "), Some(Some([1.0, 2.0, 3.0])));
        for bad in ["", "1/2", "1/2/3/4", "a/b/c", "1/2/inf", "mailbox"] {
            assert_eq!(parse_spot(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_reload_pauses_and_a_large_wait_is_cut() {
        // The clock at load is the starting point: a different time after the reload counts nothing.
        let mut s = Shop::load(|| Record::Text(String::from("1 ordered 4000000000\n")), &mut |_: &str| true, || 900);
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN)));
        s.tick(|| 900, |_| true, &mut |_: &str| true);
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN)));
        for m in 1..=10 {
            s.tick(|| 900 + m, |_| true, &mut |_: &str| true);
        }
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN - 10)));
        // A failed countdown write keeps the old remaining value (the minutes before it moved in memory only).
        for m in 11..=20 {
            s.tick(|| 900 + m, |_| true, &mut |_: &str| false);
        }
        assert_eq!(s.state(), Some(ordered(DELIVERY_MIN - 19)));
    }

    #[test]
    fn the_placement_gate_waits_for_a_steady_world() {
        let (a, b) = (Some(zrox::ScriptHandle([1, 2])), Some(zrox::ScriptHandle([1, 3])));
        let mut g = Steady::default();
        // Run G2: the load jump, then the clock runs a minute every 7.2 s with the same ped.
        assert!(!g.step(None, a, 1000));
        assert!(!g.step(Some(1), a, 8000));
        assert!(!g.step(Some(0), a, 1000 + STEADY_MS), "one minute only");
        assert!(g.step(Some(1), a, 16_500));
        assert!(g.step(Some(0), a, 20_000), "stays open");
        // A new player ped (the boot ped replaced), no player, or a jump closes it and starts the stretch again.
        assert!(!g.step(Some(1), b, 21_000));
        assert!(!g.step(Some(2), b, 21_000 + STEADY_MS - 1), "two minutes, but too soon");
        assert!(g.step(Some(0), b, 21_000 + STEADY_MS));
        assert!(!g.step(Some(1), None, 40_000));
        assert!(!g.step(Some(1), b, 40_100));
        assert!(!g.step(None, b, 40_200), "a jump");
        assert!(!g.step(Some(0), b, 40_200 + STEADY_MS), "a paused clock never opens it");
        assert!(!g.step(Some(1), b, 56_000), "running again: one minute");
        assert!(g.step(Some(1), b, 57_000));
    }

    #[test]
    fn the_gate() {
        for s in ALL {
            assert_eq!(refusal(false, Some(s)), None, "shop off: {s:?}");
            assert_eq!(refusal(true, Some(s)).is_none(), s == State::Owned, "shop on: {s:?}");
        }
        assert_eq!(refusal(false, None), None);
        assert_eq!(refusal(true, None), None, "record unreadable: flying allowed");
        // The store's tile off for the session: never locked away; not decided yet (None) or on: as refusal says.
        for s in ALL {
            assert_eq!(free_pass(true, Some(s), Some(false)), s != State::Owned, "tile off: {s:?}");
            assert!(!free_pass(true, Some(s), None), "tile not decided yet: {s:?}");
            assert!(!free_pass(true, Some(s), Some(true)), "tile on: {s:?}");
            assert!(!free_pass(false, Some(s), Some(false)), "shop off: refusal already allows: {s:?}");
        }
    }

    #[test]
    fn buy_preconditions() {
        let n = Some(State::NotOwned);
        assert_eq!(may_buy(n, Some(true), Some(PRICE)), Ok(PRICE));
        assert_eq!(may_buy(n, Some(true), Some(9000)), Ok(9000));
        assert_eq!(may_buy(n, Some(true), Some(PRICE - 1)), Err("Not enough cash."));
        assert_eq!(may_buy(n, Some(true), Some(0)), Err("Not enough cash."));
        assert_eq!(may_buy(n, Some(true), None), Err("Your cash cannot be read."));
        assert_eq!(may_buy(n, Some(false), Some(9000)), Err("No bank account yet."));
        assert_eq!(may_buy(n, None, Some(9000)), Err("Your bank account cannot be checked."));
        for s in ALL.into_iter().filter(|s| *s != State::NotOwned).map(Some).chain([None]) {
            assert!(may_buy(s, Some(true), Some(9000)).is_err(), "{s:?}");
        }
        // What may_buy lets through, the transition takes: Buy and NotOwned agree.
        assert_eq!(next(State::NotOwned, Event::Buy { price: PRICE, cash: PRICE }), State::Paying { price: PRICE, cash_before: PRICE });
    }

    #[test]
    fn payment_resolution() {
        let p = |cash: Option<u32>, same: bool, ms: u64| payment(2000, PRICE, cash, same, ms);
        assert_eq!(p(Some(1500), true, 0), Some(Payment::Exact), "exact drop, even at once");
        assert_eq!(p(Some(1500), true, 60_000), Some(Payment::Exact));
        assert_eq!(p(Some(1500), false, 0), Some(Payment::PedChanged), "ped change wins");
        // Within the wait: anything but the exact drop waits.
        for c in [Some(2000), Some(1999), Some(5000), None] {
            assert_eq!(p(c, true, PAY_WAIT_MS - 1), None, "{c:?}");
        }
        assert_eq!(p(Some(2000), true, PAY_WAIT_MS), Some(Payment::Timeout));
        assert_eq!(p(Some(1000), true, PAY_WAIT_MS), Some(Payment::Delta(-1000)));
        assert_eq!(p(Some(2100), true, PAY_WAIT_MS), Some(Payment::Delta(100)));
        assert_eq!(p(None, true, PAY_WAIT_MS), Some(Payment::Unreadable));
        // Less cash than the price before (cannot happen after may_buy): never Exact.
        assert_eq!(payment(100, PRICE, Some(0), true, PAY_WAIT_MS), Some(Payment::Delta(-100)));
        // Every resolution ends Ordered.
        let paying = State::Paying { price: PRICE, cash_before: 2000 };
        for c in [Some(1500), Some(2000), Some(7), None] {
            for (same, ms) in [(true, 0), (true, PAY_WAIT_MS), (false, 0)] {
                if let Some(r) = p(c, same, ms) {
                    assert_eq!(next(paying, Event::Paid(r)), ordered(DELIVERY_MIN), "{c:?} {same} {ms}");
                }
            }
        }
    }

    #[test]
    fn store_rows_per_state() {
        let rows = |s: State, acc, cash, mb| store_rows(s, acc, cash, mb).into_iter().map(|(r, a)| (r.label, r.detail, r.description, a)).collect::<Vec<_>>();
        let drone = |d: &str, a| (String::from("FPV drone"), String::from("$500"), String::from(d), a);
        let n = State::NotOwned;
        assert_eq!(rows(n, Some(true), Some(800), false), [drone("Select to order. You have $800 in cash.", StoreAction::Order)]);
        assert_eq!(rows(n, Some(true), Some(PRICE), false)[0].3, StoreAction::Order, "exactly the price");
        assert_eq!(rows(n, Some(true), Some(499), false), [drone("Not enough cash. You have $499 in cash.", StoreAction::Nothing)]);
        assert_eq!(rows(n, Some(false), Some(800), false), [drone("No bank account yet. You have $800 in cash.", StoreAction::Nothing)]);
        assert_eq!(rows(n, None, None, false), [drone("Your bank account cannot be checked.", StoreAction::Nothing)]);
        assert_eq!(rows(n, Some(true), None, false), [drone("Your cash cannot be read.", StoreAction::Nothing)]);
        assert_eq!(rows(State::Paying { price: 1, cash_before: 2 }, None, None, false), [drone("Your payment is going through.", StoreAction::Nothing)]);
        assert_eq!(rows(ordered(5), Some(true), Some(9000), false), [drone("Your order is on its way.", StoreAction::Nothing)]);
        let bring = (String::from("Bring the parcel to me"), String::new(), String::from("The courier brings the parcel to where you stand."), StoreAction::BringParcel);
        assert_eq!(rows(State::Delivered, None, None, true), [drone("Your parcel is waiting at Jason's mailbox.", StoreAction::Nothing), bring.clone()]);
        assert_eq!(rows(State::Delivered, None, None, false), [drone("Your parcel is waiting where you were when it came (see the map).", StoreAction::Nothing), bring]);
        assert_eq!(rows(State::Owned, Some(true), Some(9000), true), [drone("You own it.", StoreAction::Nothing)]);
        // Order only where Buy can go through; the parcel row only while the parcel waits.
        for s in ALL {
            for (acc, cash) in [(Some(true), Some(9000)), (Some(true), Some(1)), (Some(false), Some(9000)), (None, None)] {
                let r = store_rows(s, acc, cash, false);
                assert_eq!(r.iter().any(|(_, a)| *a == StoreAction::Order), may_buy(Some(s), acc, cash).is_ok(), "{s:?} {acc:?} {cash:?}");
                assert_eq!(r.iter().any(|(_, a)| *a == StoreAction::BringParcel), s == State::Delivered, "{s:?}");
                assert_eq!(r.len(), ITEMS.len() + usize::from(s == State::Delivered));
            }
        }
    }

    #[test]
    fn pickup_distance_and_parcel_spot() {
        use zrox::Vec3;
        let parcel = Vec3::new(10.0, 20.0, 5.0);
        assert!(in_reach(Vec3::new(11.2, 20.0, 6.0), parcel), "beside it, hip height");
        assert!(in_reach(Vec3::new(10.0, 22.0, 5.0), parcel), "exactly 2 m");
        assert!(!in_reach(Vec3::new(10.0, 22.01, 5.0), parcel));
        assert!(!in_reach(Vec3::new(10.0, 20.0, 7.5), parcel), "on a roof above it");
        let m = Some([1.0, 2.0, 3.0]);
        assert_eq!(parcel_spot(m, 0), Spot::Mailbox([1.0, 2.0, 3.0]));
        assert_eq!(parcel_spot(m, PLACE_TRIES - 1), Spot::Mailbox([1.0, 2.0, 3.0]));
        assert_eq!(parcel_spot(m, PLACE_TRIES), Spot::BesidePlayer);
        assert_eq!(parcel_spot(m, 2 * PLACE_TRIES), Spot::GiveUp);
        assert_eq!(parcel_spot(None, 0), Spot::BesidePlayer);
        assert_eq!(parcel_spot(None, PLACE_TRIES), Spot::GiveUp);
        assert_eq!(next(State::Delivered, Event::PickedUp), State::Owned, "GiveUp hands the drone over");
    }

    #[test]
    fn folder_absent_is_a_first_use() {
        let names = |n: &[&str]| Some(n.iter().map(|s| String::from(*s)).collect::<Vec<_>>());
        let read = |levels: Vec<(Option<Vec<String>>, &'static str)>| missing_or_unreadable(levels.into_iter());
        // The folder lists: the file decides.
        assert!(matches!(read(vec![(names(&["store.txt"]), RECORD)]), Record::Missing));
        assert!(matches!(read(vec![(names(&["SHOP.TXT"]), RECORD), (names(&[]), "LarpFPV")]), Record::Unreadable), "listed but unreadable");
        // The folder does not list: `mods` decides.
        assert!(matches!(read(vec![(None, RECORD), (names(&["Other"]), "LarpFPV")]), Record::Missing), "folder absent");
        assert!(matches!(read(vec![(None, RECORD), (names(&["larpfpv"]), "LarpFPV")]), Record::Unreadable), "folder there, not listable");
        // `mods` absent too: the folder above decides.
        assert!(matches!(read(vec![(None, RECORD), (None, "LarpFPV"), (names(&["bin"]), "mods")]), Record::Missing));
        assert!(matches!(read(vec![(None, RECORD), (None, "LarpFPV"), (None, "mods")]), Record::Unreadable), "nothing lists");
    }

    #[test]
    fn phone_watch_follows_the_logged_runs() {
        let run = |seq: &[(i32, bool)]| {
                let mut w = PhoneWatch::default();
            seq.iter().map(|&(s, a)| w.step(s, a)).collect::<Vec<_>>()
        };
        // phoneB: open, closed with 5; open again, closed with -1 and the active flash (E1, B1 alike).
        assert_eq!(run(&[(-1, false), (9, true), (9, false), (5, true), (-1, false)]), [false, true, true, false, false]);
        assert_eq!(run(&[(9, true), (9, false), (-1, true), (-1, false)]), [true, true, false, false]);
        // controls1: a close with no active flash seen.
        assert_eq!(run(&[(9, true), (9, false), (-1, false)]), [true, true, false]);
        // F1, first selection: our exit message closes the phone.
        assert_eq!(run(&[(9, true), (9, false), (-1, true), (-1, false)]), [true, true, false, false]);
        // F1, second opening: the state falls 90 ms in, the phone stays on screen; the next close flashes active.
        assert_eq!(
            run(&[(-1, false), (9, true), (-1, true), (-1, true), (-1, false), (-1, false), (-1, true), (-1, false)]),
            [false, true, true, true, true, true, false, false]
        );
        // Held out, then closed through the put-away state.
        assert_eq!(run(&[(9, true), (-1, true), (-1, false), (5, false), (-1, false)]), [true, true, true, false, false]);
        // Put away during the opening animation through state 5: away at once.
        assert_eq!(run(&[(9, true), (5, true), (-1, false)]), [true, false, false]);
        // A later opening after a held one starts over.
        assert_eq!(run(&[(9, true), (-1, true), (-1, false), (-1, true), (-1, false), (9, true), (9, false), (-1, true)]), [true, true, true, false, false, true, true, false]);
    }
}
