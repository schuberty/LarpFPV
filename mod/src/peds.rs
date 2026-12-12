//! Pedestrians notice the drone. While a drone flies (not parked, not paused), the people around
//! it turn to look at it when they can see it, step away when it buzzes past them, and take damage
//! when it hits them: a whoop does next to nothing, a 5" at speed hurts, and only a big drone
//! knocks people over.
//!
//! The people come from the game's own ped list (the ones within reach of the drone). A hit is the
//! drone's path since the last tick (a line from where it was to where it is, so a fast drone can't
//! skip through someone between two ticks) passing within the drone's size of the person's body (an
//! upright capsule). The drone itself bounces off people already: the world probes in world.rs see
//! them, and libfpv collides with what they find.
//!
//! The damage follows the impact energy, `0.5 * mass * speed^2` with the speed of the drone
//! relative to the person: a share of the person's health of `scale * energy^exponent` percent,
//! capped. Every number is a `[mod]` setting in larp_fpv.toml (see `Tuning`).

use alloc::vec::Vec;
use core::cell::UnsafeCell;

use zrox::commands::Args;
use zrox::query::{Force, Hits};
use zrox::{heading_of, DeathState, EntityKind, Game, Gait, Mod, ScriptHandle, Task, Vec3};

use crate::preset::{self, Quad};

/// What the drone does to people; `[mod]` settings `peds_*` in larp_fpv.toml.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// `peds`: the whole feature on or off.
    pub enabled: bool,
    /// `peds_look_range` (m): people this close who can see the drone turn to look at it.
    pub look_range: f32,
    /// `peds_look_cooldown_ms`: how long one person waits before turning to look again.
    pub look_cooldown_ms: u64,
    /// `peds_close_pass` (m): a drone passing this close makes people step away...
    pub close_pass: f32,
    /// `peds_close_pass_speed` (m/s): ...when it passes at least this fast (or hovers at half the
    /// distance).
    pub close_pass_speed: f32,
    /// `peds_walk_away` (m): how far they go.
    pub walk_away: f32,
    /// `peds_walk_away_ms`: how long they keep at it before going back to what they did.
    pub walk_away_ms: u64,
    /// `peds_walk_cooldown_ms`: how long before the same person steps away again.
    pub walk_cooldown_ms: u64,
    /// `peds_escape_speed` (m/s): a pass this fast within `close_pass` makes people get out of the
    /// area altogether instead of stepping away.
    pub escape_speed: f32,
    /// `peds_escape_buzzes`: so does the drone's this-many-th close pass by the same person within
    /// `peds_escape_buzz_window_ms` (0: never).
    pub escape_buzzes: u32,
    pub escape_buzz_window_ms: u64,
    /// `peds_escape_witness` (m): people this close to someone the drone hurts get out too (0: never).
    pub escape_witness: f32,
    /// `peds_escape_distance` (m): how far from the drone they get before they calm down...
    pub escape_distance: f32,
    /// `peds_escape_ms`: ...or how long they keep running at most.
    pub escape_ms: u64,
    /// `peds_damage_scale`: percent of a person's health per joule^exponent.
    pub damage_scale: f32,
    /// `peds_damage_exponent`: how much faster than the energy the damage grows.
    pub damage_exponent: f32,
    /// `peds_min_energy` (J): softer touches do no damage.
    pub min_energy: f32,
    /// `peds_max_damage_pct`: the most one hit takes, in percent of the person's health.
    pub max_damage_pct: f32,
    /// `peds_ragdoll_min_mass_g` (g): lighter drones never knock anyone over.
    pub ragdoll_min_mass_g: f32,
    /// `peds_ragdoll_min_energy` (J): and heavier ones only from this much energy.
    pub ragdoll_min_energy: f32,
    /// `peds_ragdoll_push`: the shove given with a knock-over hit (the game's impulse units).
    pub ragdoll_push: f32,
    /// `peds_hit_cooldown_ms`: one person takes at most one hit in this time.
    pub hit_cooldown_ms: u64,
}

impl Tuning {
    pub const DEFAULT: Tuning = Tuning {
        enabled: true,
        look_range: 12.0,
        look_cooldown_ms: 8000,
        close_pass: 2.5,
        close_pass_speed: 3.0,
        walk_away: 7.0,
        walk_away_ms: 6000,
        walk_cooldown_ms: 10_000,
        escape_speed: 12.0,
        escape_buzzes: 3,
        escape_buzz_window_ms: 60_000,
        escape_witness: 15.0,
        escape_distance: 50.0,
        escape_ms: 25_000,
        damage_scale: 0.06,
        damage_exponent: 1.3,
        min_energy: 0.5,
        max_damage_pct: 100.0,
        ragdoll_min_mass_g: 250.0,
        ragdoll_min_energy: 40.0,
        ragdoll_push: 40.0,
        hit_cooldown_ms: 300,
    };

    /// Percent of a person's health one hit of `energy` joules takes (0 below `min_energy`).
    pub fn damage_pct(&self, energy: f32) -> f32 {
        if !(energy >= self.min_energy) {
            return 0.0;
        }
        (self.damage_scale * libm::powf(energy, self.damage_exponent)).clamp(0.0, self.max_damage_pct)
    }

    /// Whether a hit by a drone of `mass` kg with `energy` joules knocks the person over.
    pub fn knocks_over(&self, mass: f32, energy: f32) -> bool {
        mass * 1000.0 >= self.ragdoll_min_mass_g && energy >= self.ragdoll_min_energy
    }
}

/// A person's body for the hit test: from the entity position (about the hips, a metre above the
/// feet) down to the feet and up to the head.
const BODY_DOWN: f32 = 1.0;
const BODY_UP: f32 = 0.75;
const BODY_RADIUS: f32 = 0.3;
/// The longest a whoop's hit keeps a person from falling limp.
const NO_RAGDOLL_MS: u64 = 1500;
/// A knock-over asks the game to make the person fall limp for this long (min, max ms), and gives
/// the shove once they are: a shove on someone still standing rarely makes them fall.
const KNOCK_MS: (u32, u32) = (2500, 3500);
/// How long to wait for the fall before the shove is dropped.
const KNOCK_WAIT_MS: u64 = 2000;
/// _REQUEST_RAGDOLL_FOR_PED (ped, params) -> bool and IS_PED_RAGDOLL (ped) -> bool: the command's
/// hash and where its handler sits in the game. Called only if the game's handler is that one.
const REQUEST_RAGDOLL: (u64, usize) = (0x54b6_2956_7f80_cd9a, 0x04bd_49e0);
const IS_RAGDOLL: (u64, usize) = (0xa7e3_a4aa_b81b_1688, 0x04bd_1410);
/// The fall type "relax" (joaat of the name). The type "script" says yes but nobody falls.
const RAGDOLL_RELAX: u32 = 0x4349_e22b;
/// Line-of-sight probes per tick, for the look.
const LOOKS_PER_TICK: u32 = 4;
/// How often libfpv's settings file is checked for another quad.
const QUAD_CHECK_MS: u64 = 2000;

/// One person the drone has met.
struct Person {
    address: usize,
    slot: u32,
    seen: u64,
    next_look: u64,
    next_walk: u64,
    next_hit: u64,
    /// The step-away task and when it is called off.
    walking: Option<(Task, u64)>,
    /// Where the person gets away from (the drone when it started), for the distance that ends it.
    flee_from: Vec3,
    /// Where they are headed (a point on the walkable ground), and when and where they set off.
    target: Vec3,
    started: (u64, Vec3),
    leg_started: u64,
    /// When the person was last seen to make headway, and where: someone stuck against something
    /// is let go instead of being kept at it.
    headway: (u64, Vec3),
    /// Getting out of the area (not just stepping away), and how often the flee was given again
    /// after they got stuck.
    escaping: bool,
    restarts: u8,
    /// When the person may be sent running out of the area again.
    next_escape: u64,
    /// Close passes counted since `buzz_since`; whether the drone is passing close right now (one
    /// pass lasts several ticks and counts once).
    buzzes: u32,
    buzz_since: u64,
    in_pass: bool,
    /// When the person may fall limp again after a whoop's hit (it was allowed before).
    restore_ragdoll: Option<u64>,
    /// The shove that waits for the person to fall, and when the fall was asked for.
    knock: Option<(Vec3, u64)>,
}

struct State {
    tuning: Tuning,
    people: Vec<Person>,
    /// The drone at the last active tick: position, velocity.
    last: Option<(Vec3, Vec3)>,
    quad: Option<Quad>,
    quad_stamp: Option<(u64, u64)>,
    next_quad_check: u64,
    looks: u32,
    next_summary: u64,
    /// Where the drone last hurt someone, and until when people around there run off.
    alarm: Option<(Vec3, u64)>,
    /// Line-of-sight probes left this tick for picking where people go.
    route_probes: u32,
}

struct Slot(UnsafeCell<Option<State>>);
unsafe impl Sync for Slot {}
static STATE: Slot = Slot(UnsafeCell::new(None));

fn state() -> &'static mut State {
    // SAFETY: Z-ROX's home thread only (registration and the mod's timer both run there).
    let s = unsafe { &mut *STATE.0.get() };
    s.get_or_insert_with(|| State {
        tuning: Tuning::DEFAULT,
        people: Vec::new(),
        last: None,
        quad: None,
        quad_stamp: None,
        next_quad_check: 0,
        looks: 0,
        next_summary: 0,
        alarm: None,
        route_probes: 0,
    })
}

/// Reads the `peds_*` settings.
pub fn configure(module: &mut Mod) {
    let mut t = Tuning::DEFAULT;
    let f = |m: &Mod, key: &str, v: &mut f32| {
        if let Some(s) = m.setting(key) {
            match s.trim().trim_matches('"').parse::<f32>() {
                Ok(x) if x.is_finite() && x >= 0.0 => *v = x,
                _ => zrox::log!("larp-fpv: [mod] {key} = {s} is not a number; using {v}"),
            }
        }
    };
    let ms = |m: &Mod, key: &str, v: &mut u64| {
        if let Some(s) = m.setting(key) {
            match s.trim().trim_matches('"').parse::<u64>() {
                Ok(x) => *v = x,
                _ => zrox::log!("larp-fpv: [mod] {key} = {s} is not a whole number; using {v}"),
            }
        }
    };
    if let Some(on) = module.setting_bool("peds") {
        t.enabled = on;
    }
    f(module, "peds_look_range", &mut t.look_range);
    ms(module, "peds_look_cooldown_ms", &mut t.look_cooldown_ms);
    f(module, "peds_close_pass", &mut t.close_pass);
    f(module, "peds_close_pass_speed", &mut t.close_pass_speed);
    f(module, "peds_walk_away", &mut t.walk_away);
    ms(module, "peds_walk_away_ms", &mut t.walk_away_ms);
    ms(module, "peds_walk_cooldown_ms", &mut t.walk_cooldown_ms);
    f(module, "peds_escape_speed", &mut t.escape_speed);
    let mut buzzes = t.escape_buzzes as u64;
    ms(module, "peds_escape_buzzes", &mut buzzes);
    t.escape_buzzes = buzzes.min(1000) as u32;
    ms(module, "peds_escape_buzz_window_ms", &mut t.escape_buzz_window_ms);
    f(module, "peds_escape_witness", &mut t.escape_witness);
    f(module, "peds_escape_distance", &mut t.escape_distance);
    ms(module, "peds_escape_ms", &mut t.escape_ms);
    f(module, "peds_damage_scale", &mut t.damage_scale);
    f(module, "peds_damage_exponent", &mut t.damage_exponent);
    f(module, "peds_min_energy", &mut t.min_energy);
    f(module, "peds_max_damage_pct", &mut t.max_damage_pct);
    f(module, "peds_ragdoll_min_mass_g", &mut t.ragdoll_min_mass_g);
    f(module, "peds_ragdoll_min_energy", &mut t.ragdoll_min_energy);
    f(module, "peds_ragdoll_push", &mut t.ragdoll_push);
    ms(module, "peds_hit_cooldown_ms", &mut t.hit_cooldown_ms);
    t.max_damage_pct = t.max_damage_pct.min(100.0);
    zrox::log!(
        "larp-fpv: pedestrians escape: from {:.1} m/s passes, the {}th pass in {} ms, {:.0} m around someone hurt; run {:.0} m or {} ms",
        t.escape_speed, t.escape_buzzes, t.escape_buzz_window_ms, t.escape_witness, t.escape_distance, t.escape_ms
    );
    zrox::log!(
        "larp-fpv: pedestrians {}: look {:.0} m, step away under {:.1} m, damage {}% x E^{} (from {} J, at most {}%), knock-over from {} g and {} J (push {}), hit cooldown {} ms",
        if t.enabled { "react" } else { "off" },
        t.look_range, t.close_pass, t.damage_scale, t.damage_exponent, t.min_energy, t.max_damage_pct,
        t.ragdoll_min_mass_g, t.ragdoll_min_energy, t.ragdoll_push, t.hit_cooldown_ms
    );
    state().tuning = t;
}

/// Each tick. `drone`: its position and velocity while it flies (None while there is no flight,
/// it is parked, the game is paused or the drone waits for the world to load): then nobody
/// reacts, and what people were told to do is called off in time as usual.
pub fn update(game: &Game<'_>, drone: Option<(Vec3, Vec3)>) {
    let s = state();
    let now = game.now_ms();
    s.route_probes = ROUTE_PROBES_PER_TICK;
    housekeeping(game, s, now);
    let Some((at, velocity)) = drone.filter(|(p, v)| p.is_finite() && v.is_finite()) else {
        s.last = None;
        return;
    };
    if !s.tuning.enabled {
        return;
    }
    if now >= s.next_quad_check {
        s.next_quad_check = now + QUAD_CHECK_MS;
        let stamp = preset::stamp();
        if s.quad.is_none() || stamp != s.quad_stamp {
            s.quad_stamp = stamp;
            let quad = preset::current();
            match &quad {
                Some(q) => zrox::log!("larp-fpv: pedestrians: the drone is \"{}\", {:.0} g", q.name, q.mass * 1000.0),
                None => zrox::log!("larp-fpv: pedestrians: could not read libfpv's preset; taking the drone as 500 g"),
            }
            s.quad = quad;
        }
    }
    let quad = s.quad.clone().unwrap_or(Quad { name: "unknown".into(), mass: 0.5 });
    let (from, last_velocity) = s.last.unwrap_or((at, velocity));
    s.last = Some((at, velocity));
    // The tick after a hit may already see the drone bounced off: the faster of the two is the
    // speed it came in with.
    let impact_velocity = if last_velocity.length() > velocity.length() { last_velocity } else { velocity };
    // About the size of the quad: 6 cm for a whoop, 15 cm for a 5", up to 20 cm.
    let drone_radius = (0.05 + 0.18 * quad.mass).min(0.2);

    let reach = s.tuning.look_range.max(s.tuning.close_pass) + from.distance(at);
    let Ok(near) = game.entities_near(EntityKind::Ped, at, reach) else { return };
    let player = game.player().ok().map(|p| p.entity().address());
    let mut probes = 0u32;
    for e in near {
        if Some(e.address()) == player {
            continue;
        }
        let Some(p) = e.as_ped() else { continue };
        if p.vehicle().ok().flatten().is_some() {
            continue;
        }
        if p.death_state().map_or(true, |d| d != DeathState::Alive) {
            continue;
        }
        let Ok(pos) = p.position() else { continue };
        // Story and mission characters are left alone: a hit must not hurt them or break a mission.
        if !p.is_ambient().unwrap_or(false) {
            continue;
        }
        let i = match s.people.iter().position(|q| q.address == e.address() && q.slot == e.slot()) {
            Some(i) => i,
            None => {
                s.people.push(Person {
                    address: e.address(),
                    slot: e.slot(),
                    seen: now,
                    next_look: 0,
                    next_walk: 0,
                    next_hit: 0,
                    walking: None,
                    flee_from: Vec3::ZERO,
                    target: Vec3::ZERO,
                    started: (0, Vec3::ZERO),
                    leg_started: 0,
                    headway: (0, Vec3::ZERO),
                    escaping: false,
                    restarts: 0,
                    next_escape: 0,
                    buzzes: 0,
                    buzz_since: 0,
                    in_pass: false,
                    restore_ragdoll: None,
                    knock: None,
                });
                s.people.len() - 1
            }
        };
        s.people[i].seen = now;
        let t = s.tuning;
        let feet = pos - Vec3::UP * BODY_DOWN;
        let head = pos + Vec3::UP * BODY_UP;
        let gap = segment_distance(from, at, feet, head) - BODY_RADIUS;

        if gap <= drone_radius + 0.05 {
            if now >= s.people[i].next_hit {
                s.people[i].next_hit = now + t.hit_cooldown_ms;
                let ped_velocity = p.velocity().unwrap_or(Vec3::ZERO);
                let relative = impact_velocity - ped_velocity;
                let speed = relative.length();
                let energy = 0.5 * quad.mass * speed * speed;
                let pct = t.damage_pct(energy);
                let knock = t.knocks_over(quad.mass, energy);
                let max = p.max_health().unwrap_or(100).max(1);
                let before = p.health().unwrap_or(0);
                let hp = if pct > 0.0 { libm::ceilf(pct / 100.0 * max as f32).max(1.0) as i32 } else { 0 };
                // A light drone never knocks anyone over: the game's own hit reaction to the
                // damage must not either. A light touch on someone already falling changes nothing.
                if !knock && s.people[i].knock.is_none() && s.people[i].restore_ragdoll.is_none() && p.can_ragdoll().unwrap_or(false) && p.set_can_ragdoll(false).is_ok() {
                    s.people[i].restore_ragdoll = Some(now + NO_RAGDOLL_MS);
                }
                if hp > 0 {
                    let _ = p.damage(hp);
                }
                if knock {
                    let mut dir = relative * (1.0 / speed.max(0.01));
                    dir = Vec3::new(dir.x, dir.y, dir.z.max(0.0) + 0.25);
                    let strength = t.ragdoll_push * libm::sqrtf((energy / t.ragdoll_min_energy.max(0.01)).min(4.0));
                    // Someone the game kept from falling may fall now.
                    if p.can_ragdoll() == Ok(false) {
                        let _ = p.set_can_ragdoll(true);
                    }
                    if p.handle().ok().and_then(|h| request_ragdoll(game, h)) == Some(true) {
                        s.people[i].knock = Some((dir * strength, now));
                    } else {
                        // The game said no, or has no such command: the shove alone.
                        let _ = p.activate_physics();
                        let _ = p.apply_force(Force::Impulse, dir * strength, Vec3::ZERO, false);
                    }
                }
                let after = p.health().unwrap_or(before);
                let dstate = p.death_state().unwrap_or(DeathState::Alive);
                zrox::log!(
                    "larp-fpv: ped hit: ped {:#x}/{}, drone \"{}\" {:.0} g, impact {:.1} m/s ({:.0} km/h), energy {:.1} J, damage {} HP ({:.2}% of {}), health {} -> {}, knocked over {}, now {:?}",
                    e.address(), e.slot(), quad.name, quad.mass * 1000.0,
                    speed, speed * 3.6, energy, hp, pct, max, before, after, if knock { "yes" } else { "no" }, dstate
                );
                // Someone hurt raises the alarm: people around get out of the area.
                if hp > 0 && t.escape_witness > 0.0 {
                    s.alarm = Some((pos, now + ALARM_MS));
                }
                // Someone left standing gets away: out of the area when hurt.
                if !knock && s.people[i].knock.is_none() && dstate == DeathState::Alive {
                    if hp > 0 {
                        escape(game, s, i, &p, pos, at, now, "was hurt");
                    } else {
                        walk_away(game, s, i, &p, pos, at, impact_velocity, speed, now);
                    }
                }
            }
            continue;
        }

        let dist = (gap + BODY_RADIUS).max(0.0);
        let passing = (velocity - p.velocity().unwrap_or(Vec3::ZERO)).length();
        let close = dist < t.close_pass && (passing >= t.close_pass_speed || dist < t.close_pass * 0.5);
        let person = &mut s.people[i];
        if close && !person.in_pass {
            if now.saturating_sub(person.buzz_since) > t.escape_buzz_window_ms {
                person.buzzes = 0;
                person.buzz_since = now;
            }
            person.buzzes += 1;
        }
        person.in_pass = close;
        let why = if dist < t.close_pass && passing >= t.escape_speed {
            Some("a fast pass")
        } else if close && t.escape_buzzes > 0 && person.buzzes >= t.escape_buzzes {
            Some("buzzed again and again")
        } else if s.alarm.is_some_and(|(where_, until)| now < until && pos.distance(where_) <= t.escape_witness) {
            Some("saw someone hurt")
        } else {
            None
        };
        let person = &s.people[i];
        if let Some(why) = why.filter(|_| !person.escaping && now >= person.next_escape) {
            escape(game, s, i, &p, pos, at, now, why);
            continue;
        }
        if s.people[i].walking.is_some() {
            continue;
        }
        if close && now >= s.people[i].next_walk {
            zrox::log!("larp-fpv: ped {:#x}/{} steps away from the drone ({:.1} m, {:.1} m/s)", e.address(), e.slot(), dist, passing);
            walk_away(game, s, i, &p, pos, at, velocity, passing, now);
            continue;
        }
        let to_drone = at - head;
        if to_drone.length() <= t.look_range && now >= s.people[i].next_look && probes < LOOKS_PER_TICK {
            probes += 1;
            let blocked = game
                .raycast(head, at, Hits::MAP | Hits::VEHICLES | Hits::OBJECTS, Some(&*p))
                .ok()
                .flatten()
                .is_some_and(|hit| hit.position.distance(head) < to_drone.length() - 0.3);
            // Unseen: try again in a moment.
            s.people[i].next_look = now + if blocked { 1000 } else { t.look_cooldown_ms };
            if !blocked && p.turn_to(heading_of(to_drone), Some(2500)).is_ok() {
                s.looks += 1;
            }
        }
    }
    if s.looks > 0 && now >= s.next_summary {
        s.next_summary = now + 10_000;
        zrox::log!("larp-fpv: {} people turned to look at the drone", s.looks);
        s.looks = 0;
    }
}

/// GET_SAFE_COORD_FOR_PED (pos, on ground, out pos*, flags) -> bool: the nearest point of the
/// walkable ground (the navmesh, within 25 m) to a point. Called only if the game's handler is it.
const SAFE_COORD: (u64, usize) = (0x75be_6635_49e3_7178, 0x04bc_e580);

/// The walkable point nearest to `near`, if the game finds one.
fn safe_point(game: &Game<'_>, near: Vec3) -> Option<Vec3> {
    if !checked(game, SAFE_COORD) {
        return None;
    }
    #[repr(C, align(16))]
    struct Out([f32; 4]);
    let mut out = Out([0.0; 4]);
    let mut a = Args::new();
    a.vec3(near).bool(true).ptr(&mut out as *mut Out).i32(0);
    // SAFETY: (Vector3 pos, bool, Vector3* out, i32) -> bool, as the handler reads it.
    let found = unsafe { game.call_by_hash(SAFE_COORD.0, &a, 1) }.map(|r| r.bool()) == Some(true);
    let v = Vec3::new(out.0[0], out.0[1], out.0[2]);
    (found && v.is_finite() && v.length() > 1.0).then_some(v)
}

/// Line-of-sight probes per tick for picking where people go (the drone's own collision probes
/// share the game's budget).
const ROUTE_PROBES_PER_TICK: u32 = 12;
/// One leg of running out of the area (m): short legs, each to a spot in plain sight, keep people
/// on ways they can take; the next leg starts where one ends.
const ESCAPE_LEG_M: f32 = 15.0;

/// A point about `dist` metres from `pos`, away from `from`, on the walkable ground. A few
/// directions around "straight away" are tried; a spot in plain sight from the person (nothing
/// between at chest height) beats one behind a wall, then the one farthest from `from` wins.
/// `avoid`: a spot that just failed. The bool says whether walkable ground was found.
#[allow(clippy::too_many_arguments)]
fn pick_target(game: &Game<'_>, s: &mut State, p: &zrox::Ped<'_>, pos: Vec3, from: Vec3, side: Vec3, dist: f32, avoid: Option<Vec3>) -> (Vec3, bool) {
    let mut away = Vec3::new(pos.x - from.x, pos.y - from.y, 0.0);
    if away.length() < 0.2 {
        // Right under it: off to the side of where it flies.
        away = Vec3::new(-side.y, side.x, 0.0);
    }
    if away.length() < 0.01 {
        away = Vec3::new(1.0, 0.0, 0.0);
    }
    let away = away * (1.0 / away.length());
    let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0);
    let mut best: Option<(f32, Vec3)> = None;
    for deg in [0.0f32, 35.0, -35.0, 70.0, -70.0, 110.0, -110.0] {
        let (sn, cs) = (libm::sinf(deg.to_radians()), libm::cosf(deg.to_radians()));
        let dir = Vec3::new(away.x * cs - away.y * sn, away.x * sn + away.y * cs, 0.0);
        let Some(spot) = safe_point(game, pos + dir * dist) else { continue };
        // Somewhere worth going: a fair way off, and not the spot that just failed.
        if flat(spot - pos).length() < (dist * 0.4).min(4.0) || avoid.is_some_and(|a| flat(spot - a).length() < 3.0) {
            continue;
        }
        let mut score = flat(spot - from).length();
        if s.route_probes > 0 {
            s.route_probes -= 1;
            let eye = pos + Vec3::UP * 0.4;
            let to = spot + Vec3::UP * 1.0;
            let clear = game
                .raycast(eye, to, Hits::MAP | Hits::OBJECTS, Some(&**p))
                .ok()
                .map(|hit| hit.is_none_or(|h| h.position.distance(eye) > eye.distance(to) - 0.5));
            if clear == Some(true) {
                score += 1000.0;
            }
        }
        if best.is_none_or(|(b, _)| score > b) {
            best = Some((score, spot));
        }
    }
    match best {
        Some((_, spot)) => (spot, true),
        None => (pos + away * dist, false),
    }
}

/// Sends the person to a walkable point `dist` metres away from `from`.
#[allow(clippy::too_many_arguments)]
fn set_off(game: &Game<'_>, s: &mut State, i: usize, p: &zrox::Ped<'_>, pos: Vec3, from: Vec3, side: Vec3, dist: f32, gait: Gait, until: u64, now: u64, avoid: Option<Vec3>) -> bool {
    let (target, walkable) = pick_target(game, s, p, pos, from, side, dist, avoid);
    let person = &mut s.people[i];
    if let Some((task, _)) = person.walking.take() {
        task.cancel(game);
    }
    person.target = target;
    person.headway = (now + START_GRACE_MS, pos);
    person.leg_started = now;
    match p.go_to(target, gait) {
        Ok(task) => {
            person.walking = Some((task, until));
            zrox::log!(
                "larp-fpv: ped {:#x}/{} heads {:.0} m off{}",
                person.address, person.slot, Vec3::new(target.x - pos.x, target.y - pos.y, 0.0).length(),
                if walkable { "" } else { " (no walkable ground found: straight away)" }
            );
            true
        }
        Err(e) => {
            zrox::log!("larp-fpv: ped {:#x}/{}: no go-to task ({e:?})", person.address, person.slot);
            false
        }
    }
}

/// Makes the person step away from the drone, to a walkable point `peds_walk_away` metres off.
#[allow(clippy::too_many_arguments)]
fn walk_away(game: &Game<'_>, s: &mut State, i: usize, p: &zrox::Ped<'_>, pos: Vec3, drone: Vec3, velocity: Vec3, speed: f32, now: u64) {
    let t = s.tuning;
    let person = &mut s.people[i];
    person.next_walk = now + t.walk_cooldown_ms;
    person.next_look = now + t.walk_away_ms + 2000;
    person.escaping = false;
    person.restarts = 0;
    person.flee_from = drone;
    person.started = (now, pos);
    let gait = if speed > 6.0 { Gait::Run } else { Gait::Walk };
    set_off(game, s, i, p, pos, drone, velocity, t.walk_away, gait, now + t.walk_away_ms, now, None);
}

/// How far a person must get in `HEADWAY_MS` to count as getting somewhere (m).
const HEADWAY_M: f32 = 0.5;
const HEADWAY_MS: u64 = 2000;
/// People take a moment to react (startle, turn) before they move: no headway is asked for then.
const START_GRACE_MS: u64 = 2500;
/// How often someone running out of the area is sent another way after getting stuck or a leg
/// the game could not take.
const ESCAPE_RESTARTS: u8 = 4;
/// How long people around someone the drone hurt run off when they get near there.
const ALARM_MS: u64 = 3000;
/// Close enough to the point they headed for (m).
const ARRIVED_M: f32 = 2.0;

/// Sends the person out of the area at a sprint, in legs of `ESCAPE_LEG_M` to spots in plain
/// sight, until they are `peds_escape_distance` metres from where the drone was or
/// `peds_escape_ms` is up.
#[allow(clippy::too_many_arguments)]
fn escape(game: &Game<'_>, s: &mut State, i: usize, p: &zrox::Ped<'_>, pos: Vec3, drone: Vec3, now: u64, why: &str) {
    let t = s.tuning;
    let person = &mut s.people[i];
    person.escaping = true;
    person.restarts = 0;
    person.buzzes = 0;
    person.flee_from = drone;
    person.started = (now, pos);
    person.next_walk = now + t.escape_ms + t.walk_cooldown_ms;
    person.next_look = now + t.escape_ms + 2000;
    person.next_escape = now + t.escape_ms + t.walk_cooldown_ms;
    zrox::log!("larp-fpv: ped {:#x}/{} runs out of the area ({why})", person.address, person.slot);
    let leg = ESCAPE_LEG_M.min(t.escape_distance);
    if !set_off(game, s, i, p, pos, drone, Vec3::new(1.0, 0.0, 0.0), leg, Gait::Sprint, now + t.escape_ms, now, None) {
        s.people[i].escaping = false;
    }
}

/// Someone getting away, each tick wherever they are: ends it once they are far enough from where
/// the drone was, the time is up, or they stop making headway. Someone running out of the area
/// goes on with another leg when they reach a spot, and is sent another way (a few times) when
/// they get stuck or the game gives up on the leg.
fn tend(game: &Game<'_>, s: &mut State, i: usize, p: &zrox::Ped<'_>, now: u64) {
    let t = s.tuning;
    let person = &s.people[i];
    let Some((task, until)) = person.walking else { return };
    let Ok(pos) = p.position() else { return };
    let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0);
    let escaping = person.escaping;
    let goal = if escaping { t.escape_distance } else { t.walk_away };
    let arrived = flat(pos - person.target).length() < ARRIVED_M;
    let far = flat(pos - person.flee_from).length() >= goal;
    let ended = task.status(game).is_done();
    let person = &mut s.people[i];
    if now >= person.headway.0 && flat(pos - person.headway.1).length() >= HEADWAY_M {
        person.headway = (now, pos);
    }
    let stuck = now.saturating_sub(person.headway.0) >= HEADWAY_MS;
    let time_up = now >= until;
    if escaping && !far && !time_up {
        let leg = ESCAPE_LEG_M.min(t.escape_distance);
        let from = person.flee_from;
        if arrived {
            set_off(game, s, i, p, pos, from, Vec3::new(1.0, 0.0, 0.0), leg, Gait::Sprint, until, now, None);
            return;
        }
        if (stuck || ended) && person.restarts < ESCAPE_RESTARTS {
            person.restarts += 1;
            let failed = person.target;
            zrox::log!(
                "larp-fpv: ped {:#x}/{} {} running off; another way ({})",
                person.address, person.slot, if stuck { "got stuck" } else { "could not go that way" }, person.restarts
            );
            set_off(game, s, i, p, pos, from, Vec3::new(1.0, 0.0, 0.0), leg, Gait::Sprint, until, now, Some(failed));
            return;
        }
    }
    if arrived || far || stuck || ended || time_up {
        task.cancel(game);
        person.walking = None;
        person.escaping = false;
        zrox::log!(
            "larp-fpv: ped {:#x}/{} done getting away ({}): {:.1} m from the start in {} ms",
            person.address, person.slot,
            if far { "far enough" } else if time_up { "time up" } else if arrived { "reached the spot" } else if stuck { "no headway" } else { "the game ended it" },
            flat(pos - person.started.1).length(), now.saturating_sub(person.started.0)
        );
    }
}

/// Calls off step-away tasks that are done, lets people fall limp again, gives the shove to people
/// who fell, forgets people gone.
fn housekeeping(game: &Game<'_>, s: &mut State, now: u64) {
    if s.people.iter().any(|q| q.walking.is_some()) {
        let peds = game.peds();
        for i in 0..s.people.len() {
            let Some((task, _)) = s.people[i].walking else { continue };
            let (address, slot) = (s.people[i].address, s.people[i].slot);
            match peds.iter().find(|p| p.address() == address && p.slot() == slot) {
                Some(p) => tend(game, s, i, p, now),
                None => {
                    // Gone (despawned): nothing to call off but the task.
                    task.cancel(game);
                    s.people[i].walking = None;
                    s.people[i].escaping = false;
                }
            }
        }
    }
    if s.people.iter().any(|q| q.restore_ragdoll.is_some_and(|at| now >= at) || q.knock.is_some()) {
        let peds = game.peds();
        for person in s.people.iter_mut() {
            let ped = peds.iter().find(|p| p.address() == person.address && p.slot() == person.slot);
            if person.restore_ragdoll.is_some_and(|at| now >= at) {
                person.restore_ragdoll = None;
                if let Some(p) = ped {
                    let _ = p.set_can_ragdoll(true);
                }
            }
            if let Some((push, asked)) = person.knock {
                let fell = ped.and_then(|p| p.handle().ok()).and_then(|h| is_ragdoll(game, h)) == Some(true);
                if let (true, Some(p)) = (fell, ped) {
                    let _ = p.apply_force(Force::Impulse, push, Vec3::ZERO, false);
                    zrox::log!("larp-fpv: ped {:#x}/{} fell after {} ms, shove {:.0}", person.address, person.slot, now - asked, push.length());
                    person.knock = None;
                } else if ped.is_none() {
                    zrox::log!("larp-fpv: ped {:#x}/{} gone before the fall, no shove", person.address, person.slot);
                    person.knock = None;
                } else if now.saturating_sub(asked) >= KNOCK_WAIT_MS {
                    zrox::log!("larp-fpv: ped {:#x}/{} did not fall within {} ms, no shove", person.address, person.slot, KNOCK_WAIT_MS);
                    person.knock = None;
                }
            }
        }
    }
    s.people.retain(|q| q.walking.is_some() || q.restore_ragdoll.is_some() || q.knock.is_some() || now.saturating_sub(q.seen) < 60_000);
}

/// Whether the game's handler for a command is the one this mod was written against.
pub(crate) fn checked(game: &Game<'_>, (hash, at): (u64, usize)) -> bool {
    game.command_handler(hash) == Some(zrox::hooks::game_base() + at)
}

/// Asks the game to make the person fall limp ("relax", for KNOCK_MS); None if the command is
/// not the expected one.
fn request_ragdoll(game: &Game<'_>, h: ScriptHandle) -> Option<bool> {
    if !checked(game, REQUEST_RAGDOLL) {
        return None;
    }
    // +0 type, +4 min ms, +8 max ms; other types read up to +0x80.
    #[repr(C, align(16))]
    struct Params([u32; 64]);
    let mut params = Params([0; 64]);
    params.0[..3].copy_from_slice(&[RAGDOLL_RELAX, KNOCK_MS.0, KNOCK_MS.1]);
    let mut a = Args::new();
    a.handle(h).ptr(&params);
    // SAFETY: (Handle ped, params*) -> bool, as the handler reads it.
    unsafe { game.call_by_hash(REQUEST_RAGDOLL.0, &a, 1) }.map(|r| r.bool())
}

/// Whether the person is limp now; None if the command is not the expected one.
fn is_ragdoll(game: &Game<'_>, h: ScriptHandle) -> Option<bool> {
    if !checked(game, IS_RAGDOLL) {
        return None;
    }
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: (Handle ped) -> bool.
    unsafe { game.call_by_hash(IS_RAGDOLL.0, &a, 1) }.map(|r| r.bool())
}

/// The shortest distance between the segments a-b and c-d.
fn segment_distance(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> f32 {
    let (u, v, w) = (b - a, d - c, a - c);
    let (aa, bb, cc, dd, ee) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
    let den = aa * cc - bb * bb;
    let (mut sn, mut sd, mut tn, td) = if den < 1e-7 {
        (0.0f32, 1.0f32, ee, cc)
    } else {
        let (sn, tn) = (bb * ee - cc * dd, aa * ee - bb * dd);
        if sn < 0.0 {
            (0.0, den, ee, cc)
        } else if sn > den {
            (den, den, ee + bb, cc)
        } else {
            (sn, den, tn, den)
        }
    };
    if tn < 0.0 {
        tn = 0.0;
        if -dd < 0.0 {
            sn = 0.0;
        } else if -dd > aa {
            sn = sd;
        } else {
            sn = -dd;
            sd = aa;
        }
    } else if tn > td {
        tn = td;
        if -dd + bb < 0.0 {
            sn = 0.0;
        } else if -dd + bb > aa {
            sn = sd;
        } else {
            sn = -dd + bb;
            sd = aa;
        }
    }
    let sc = if sn.abs() < 1e-7 || sd.abs() < 1e-7 { 0.0 } else { sn / sd };
    let tc = if tn.abs() < 1e-7 || td.abs() < 1e-7 { 0.0 } else { tn / td };
    (w + u * sc - v * tc).length()
}
