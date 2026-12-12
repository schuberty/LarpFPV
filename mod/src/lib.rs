//! LarpFPV in-game mod. F2 puts an FPV drone on the ground in front of the player and shows its
//! camera; F2 again parks the drone (it disarms and comes to rest) and brings the normal camera
//! back, and F2 once more flies on from there. Holding F2 puts a fresh drone in front of the player.
//! F1 during a flight shows the game's own camera, to watch the drone (the game's drone prop flies
//! where it is) from outside. The flying itself happens in fpvhost.dll
//! (libfpv, the radio, Betaflight), which writes the drone camera into the script camera made
//! here about 500 times a second. This mod runs on the game's thread a few dozen times a second:
//! it creates and keeps the camera, and asks fpvhost to spawn and remove the drone.
#![no_std]

extern crate alloc;

mod bridge;
mod camera_guard;
mod gear;
mod game_hud;
mod listener;
mod menu;
mod model;
mod overlay;
mod pad_block;
mod phoneapp;
mod peds;
mod preset;
mod shop;
mod spots;
mod war;
mod world;

use core::cell::UnsafeCell;

use zrox::controls::{self, Control};
use zrox::query::Hits;
use zrox::{look_direction, Camera, Error, Flow, Game, Mod, Result, Rotation, Vec3};

/// `camBaseCamera* GetCameraFromHandle(i32)`: what the SET_CAM_* commands resolve a handle with
/// (game build 1.0.2.1).
const CAM_FROM_HANDLE_RVA: u32 = 0x0585_5030;
/// How long the stop guard holds without a renewal (the mod renews it every call).
const HOLD_MS: u64 = 1500;
/// VK_F2: start and stop a flight. Larp has F5-F10 (F5 on-foot keys, F6 the mouse, F7 first
/// person, F8 vehicle camera auto-center, F9 its panel, F10 its menu); F4 is the settings window.
const FLY_KEY: i32 = 0x71;
/// Holding F2 this long gives a fresh drone in front of the player; a shorter press parks the
/// drone or flies on.
const FRESH_HOLD_MS: u64 = 600;
/// After a take-off or flying on from a parked spot, the drone waits this long at most for the
/// world there to stream in (it would fall through ground the game has not loaded yet).
const SETTLE_MS: u64 = 3000;
/// VK_F3: flip the drone upright.
const FLIP_KEY: i32 = 0x72;
/// Holding F3 this long while no drone flies saves a map spot (or removes the one nearby).
const SPOT_HOLD_MS: u64 = 600;
/// VK_F1: during a flight, the game's own camera (to see the drone from outside) or the FPV view.
const VIEW_KEY: i32 = 0x70;
/// The game counts as paused once its timer has stood still this long.
const PAUSE_AFTER_MS: u64 = 150;

/// Kept from the game during a flight (with every action on the same inputs), so the controller,
/// keyboard and mouse don't move, turn or act with the character while the drone flies. Pause
/// (Start / Esc) stays with the game.
const FLY_BLOCKED: [Control; 51] = [
    controls::MOVE_LR,
    controls::MOVE_UD,
    controls::LOOK_LR,
    controls::LOOK_UD,
    Control::named("INPUT_MOVE_UP_ONLY"),
    Control::named("INPUT_MOVE_DOWN_ONLY"),
    Control::named("INPUT_MOVE_LEFT_ONLY"),
    Control::named("INPUT_MOVE_RIGHT_ONLY"),
    controls::SPRINT,
    controls::JUMP,
    controls::DUCK,
    controls::COVER,
    controls::ENTER,
    controls::CONTEXT,
    Control::named("INPUT_CONTEXT_SECONDARY"),
    controls::PHONE,
    controls::ATTACK,
    Control::named("INPUT_ATTACK2"),
    controls::AIM,
    controls::RELOAD,
    Control::named("INPUT_MELEE_ATTACK_LIGHT"),
    Control::named("INPUT_MELEE_ATTACK_HEAVY"),
    Control::named("INPUT_MELEE_BLOCK"),
    Control::named("INPUT_CLIMB"),
    Control::named("INPUT_DIVE"),
    Control::named("INPUT_PICKUP"),
    Control::named("INPUT_TALK"),
    Control::named("INPUT_NEXT_CAMERA"),
    Control::named("INPUT_LOOK_BEHIND"),
    Control::named("INPUT_SELECT_WEAPON"),
    Control::named("INPUT_OPEN_WHEEL_MENU"),
    Control::named("INPUT_CHARACTER_WHEEL"),
    controls::VEH_ACCELERATE,
    Control::named("INPUT_VEH_BRAKE"),
    Control::named("INPUT_VEH_HANDBRAKE"),
    Control::named("INPUT_VEH_EXIT"),
    Control::named("INPUT_VEH_HORN"),
    Control::named("INPUT_SCRIPT_RDOWN"),
    Control::named("INPUT_SCRIPT_RRIGHT"),
    Control::named("INPUT_SCRIPT_RLEFT"),
    Control::named("INPUT_SCRIPT_RUP"),
    Control::named("INPUT_SCRIPT_LB"),
    Control::named("INPUT_SCRIPT_RB"),
    Control::named("INPUT_SCRIPT_LT"),
    Control::named("INPUT_SCRIPT_RT"),
    Control::named("INPUT_SCRIPT_LS"),
    Control::named("INPUT_SCRIPT_RS"),
    Control::named("INPUT_SCRIPT_PAD_UP"),
    Control::named("INPUT_SCRIPT_PAD_DOWN"),
    Control::named("INPUT_SCRIPT_PAD_LEFT"),
    Control::named("INPUT_SCRIPT_PAD_RIGHT"),
];

struct Flight {
    camera: Camera,
    started: u64,
    next_report: u64,
    recoveries: u32,
    /// World probe rounds since the last report.
    probes: u32,
    next_focus: u64,
    /// Where the drone is until fpvhost has handled the take-off (or flying on).
    start: Vec3,
    /// The take-off point of this drone: the OSD altitude is the height above it.
    home: Vec3,
    /// Until then the drone stays paused while no surface has been found around it.
    settle_until: u64,
    /// pilot_gear was On at take-off or flying on: the character wears the gear while flying.
    gear: bool,
    /// The game's drone prop where the drone is (larpfpv.ini drone_model).
    model: Option<model::Model>,
    /// F1: the game's own camera shows instead of the drone's; the drone flies on.
    outside: bool,
}

/// The take-off point of the parked drone, kept for when it flies on.
struct HomeSlot(UnsafeCell<Option<Vec3>>);
unsafe impl Sync for HomeSlot {}
static HOME: HomeSlot = HomeSlot(UnsafeCell::new(None));

fn home() -> &'static mut Option<Vec3> {
    // SAFETY: home thread only, like FLIGHT.
    unsafe { &mut *HOME.0.get() }
}

/// The game's drone prop of the parked drone, left where the drone rests.
struct ModelSlot(UnsafeCell<Option<model::Model>>);
unsafe impl Sync for ModelSlot {}
static PARKED_MODEL: ModelSlot = ModelSlot(UnsafeCell::new(None));

fn parked_model() -> &'static mut Option<model::Model> {
    // SAFETY: home thread only, like FLIGHT.
    unsafe { &mut *PARKED_MODEL.0.get() }
}

/// Only touched on Z-ROX's home thread (actions and timers both run there).
struct Slot(UnsafeCell<Option<Flight>>);
unsafe impl Sync for Slot {}
static FLIGHT: Slot = Slot(UnsafeCell::new(None));

struct MenuSlot(UnsafeCell<menu::Menu>);
unsafe impl Sync for MenuSlot {}
static MENU: MenuSlot = MenuSlot(UnsafeCell::new(menu::Menu::new()));

fn flight() -> &'static mut Option<Flight> {
    // SAFETY: single-threaded use, see `Slot`.
    unsafe { &mut *FLIGHT.0.get() }
}

/// Option row `i` as fpvhost last published it (bridge::OPT_*); 0 (off) before the first publish.
fn option(i: usize) -> i32 {
    // SAFETY: home thread only, see `MenuSlot`; no `&mut` to MENU is live across this call.
    unsafe { &*MENU.0.get() }.values().get(i).copied().unwrap_or(0)
}

zrox::register!(register);

fn register(module: &mut Mod) {
    module.description("LarpFPV: fly an FPV drone with your radio (F2 flies or parks, hold F2 for a fresh drone, F3 flips it upright (hold F3 on foot to save a map spot), F1 outside view, F4 settings)");
    match module.setting_u64("bridge") {
        Some(at) => bridge::set(at),
        None => zrox::log!("larp-fpv: no bridge in the config; is fpvhost.dll next to LarpFPV.dll's folder?"),
    }
    peds::configure(module);
    spots::configure(module);
    war::configure(module);
    shop::configure(module);
    phoneapp::configure();
    module.on_unload(|game| {
        war::unload(game);
        gear::unload();
        shop::unload(game);
        spots::unload(game);
        // Nothing of ours outlives the mod: the game's sound back to the camera, the drone props gone.
        listener::set_player(None);
        if let Some(m) = flight().as_mut().and_then(|f| f.model.take()) {
            m.remove();
        }
        if let Some(m) = parked_model().take() {
            m.remove();
        }
        Ok(())
    });
    module.on_start(|game| {
        camera_guard::install();
        listener::install();
        overlay::load(game);
        match bridge::get() {
            Ok(b) => zrox::log!("larp-fpv: started; fpvhost says \"{}\" (state {})", b.message(), b.state()),
            Err(e) => zrox::log!("larp-fpv: started without fpvhost: {e}"),
        }
        // Larp does not pass every key into the game's own keyboard table (F9 never arrived
        // there), so read the key from Windows, only while the game window has the focus.
        let (mut was_down, mut pressed_at, mut held) = (false, 0u64, false);
        let mut flip_was_down = false;
        // F3 held while no drone flies: save or remove a map spot (spots.rs).
        let (mut spot_pressed_at, mut spot_done) = (0u64, false);
        let mut view_was_down = false;
        let (mut last_timer, mut timer_moved, mut was_paused) = (0u32, 0u64, false);
        game.every(1, move |game| {
            // libfpv's settings window (fpvhost) is a window of this process too: while it is
            // open the keys are its, not the game's or ours.
            let settings_open = bridge::get().map(|b| b.overlay_open()).unwrap_or(false);
            let f1_settings = bridge::get().map(|b| b.f1_is_settings_key()).unwrap_or(false);
            let focused = zrox_rt::win32::focused_window().is_some() && !settings_open;
            let flip_down = focused && zrox_rt::win32::async_key_down(FLIP_KEY);
            if flip_down && !flip_was_down && flight().is_some() {
                if let Ok(b) = bridge::get() {
                    if b.idle() {
                        b.flip();
                        zrox::log!("larp-fpv: F3: flip upright");
                    }
                }
            }
            if flip_down && !flip_was_down {
                spot_pressed_at = game.now_ms();
                spot_done = false;
            }
            if flip_down && !spot_done && flight().is_none() && game.now_ms().saturating_sub(spot_pressed_at) >= SPOT_HOLD_MS {
                spot_done = true;
                spots::toggle(game, was_paused);
            }
            flip_was_down = flip_down;
            let view_down = focused && !f1_settings && zrox_rt::win32::async_key_down(VIEW_KEY);
            if view_down && !view_was_down {
                if let Some(f) = flight().as_mut() {
                    toggle_view(game, f);
                }
            }
            view_was_down = view_down;
            // A tap parks the drone or flies on (on release); a hold gives a fresh drone.
            let down = focused && zrox_rt::win32::async_key_down(FLY_KEY);
            let now = game.now_ms();
            if down && !was_down {
                pressed_at = now;
                held = false;
            }
            let result = if down && !held && now.saturating_sub(pressed_at) >= FRESH_HOLD_MS {
                held = true;
                zrox::log!("larp-fpv: F2 held: a fresh drone");
                // Before end_flight: a refused fresh drone must not end the flight.
                shop::gate(game).and_then(|()| {
                    let ended = end_flight(game, "F2 held");
                    let result = take_off(game);
                    // No fresh drone after all: the one that flew would fly on with no camera (and its
                    // sound) until the next F2, so park it where it is.
                    if result.is_err() && ended {
                        if let Ok(b) = bridge::get() {
                            b.park();
                        }
                    }
                    result
                })
            } else if !down && was_down && !held && focused {
                if flight().is_some() {
                    park(game, "F2");
                    Ok(())
                } else if bridge::get().is_ok_and(|b| b.state() == bridge::STATE_PARKED) {
                    fly_on(game)
                } else {
                    take_off(game)
                }
            } else {
                Ok(())
            };
            if let Err(e) = result {
                zrox::log!("larp-fpv: F2: {e}");
            }
            was_down = down;
            pad_block::update(flight().is_some() || war::cinematic(), settings_open, game.menu_open());
            // The game's pause menu (and loading screens) stop the game timer: then the drone
            // pauses and the controller goes back to the game, until the timer runs again.
            let timer = zrox::commands::game_timer(game);
            let now = game.now_ms();
            if timer != last_timer {
                last_timer = timer;
                timer_moved = now;
            }
            let paused = now.saturating_sub(timer_moved) >= PAUSE_AFTER_MS;
            if paused != was_paused && flight().is_some() {
                zrox::log!("larp-fpv: game {}", if paused { "paused: drone paused, controller back to the game" } else { "resumed: drone flying again" });
            }
            was_paused = paused;
            // A flight still waiting for the world around it stays held: keep_flying lets it go
            // once surfaces show up. Saying "running" here first would let the drone fly (and
            // fall) for the few ms the probes take, every tick.
            let settling = flight().as_ref().is_some_and(|f| f.settle_until != 0);
            if let Ok(b) = bridge::get() {
                b.set_game_running(!paused && !settling);
            }
            let altitude = if flight().is_some() {
                keep_flying(game, paused)
            } else {
                keep_parked(game);
                None
            };
            phoneapp::tick(game);
            shop::tick(game);
            // War mode: the drone explodes on a vehicle or a person.
            let war_on = option(bridge::OPT_WAR_MODE) == 1;
            match reacting_drone().filter(|_| war_on && !paused) {
                Some((at, velocity)) => {
                    let (armed, rotation) = bridge::get().map_or((false, [f32::NAN; 4]), |b| (b.armed(), b.rotation()));
                    let own = flight().as_ref().and_then(|f| f.model.as_ref()).map_or(0, |m| m.address());
                    let player = game.player().ok();
                    let ignore = player.as_ref().map(|p| p.entity());
                    if let Some((blast, incoming)) = war::hit(game, at, velocity, rotation, armed, ignore.as_ref(), own) {
                        detonate(game, blast, incoming);
                    }
                }
                None => war::reset(),
            }
            war::tick(game);
            let cinematic = war::cinematic();
            if cinematic && !paused {
                for c in FLY_BLOCKED {
                    controls::disable_with_related(game, c);
                }
            }
            // People react only to a drone in the air: not parked, not paused, not waiting for
            // the world to load around it.
            peds::update(game, if paused { None } else { reacting_drone() });
            // Goggles on while a flight is on (take_off/fly_on), off once end_flight (or park) ends it.
            gear::tick(game, flight().as_ref().is_some_and(|f| f.gear));
            // None of the game's own UI over the FPV view; all of it back for its pause menu.
            game_hud::update(game, (flight().is_some() || cinematic) && !paused);
            pad_block::set((flight().is_some() || cinematic) && !paused, settings_open);
            if settings_open {
                for c in FLY_BLOCKED.into_iter().chain(menu::BLOCKED) {
                    controls::disable_with_related(game, c);
                }
            }
            show_overlay(game, focused, altitude);
            spots::tick(game);
            Ok(Flow::Continue)
        });
        Ok(())
    });
}

/// Whether fpvhost can take a new drone or a parked one now.
fn ready(game: &Game<'_>) -> Result<&'static bridge::Bridge> {
    shop::gate(game)?;
    let b = bridge::get()?;
    match b.state() {
        // A drone still flying here has no camera any more (F2 held): the fresh one replaces it.
        bridge::STATE_READY | bridge::STATE_PARKED | bridge::STATE_FLYING => {}
        bridge::STATE_STARTING => return Err(Error::Refused("libfpv is still starting; try again in a moment")),
        _ => {
            zrox::log!("larp-fpv: fpvhost failed: {}", b.message());
            return Err(Error::Refused("libfpv failed to start (see fpvhost.log)"));
        }
    }
    if flight().is_some() {
        return Err(Error::Refused("a drone is already flying"));
    }
    if !b.idle() {
        return Err(Error::Refused("fpvhost is still busy with the last request"));
    }
    if game.cameras_rendering() {
        return Err(Error::Refused("another scripted camera is showing"));
    }
    Ok(b)
}

/// The script camera fpvhost draws the drone's view into, showing from now on, and its object.
fn start_camera(game: &Game<'_>, at: Vec3, yaw: f32) -> Result<(Camera, usize)> {
    let camera = game.create_camera(at, Rotation { yaw, ..Rotation::default() }, 90.0)?;
    if let Err(e) = game.render_cameras(&camera, 0) {
        camera.destroy();
        return Err(e);
    }
    // The game's near clip (about 0.15 m) lets a camera pressed against a wall or roof see
    // through it; a real FPV camera sits a few centimetres behind its lens.
    let (near, far) = game.rendered_clip();
    if let Err(e) = camera.set_clip(0.02, far.max(500.0)) {
        zrox::log!("larp-fpv: could not set the near clip: {e}");
    }
    zrox::log!("larp-fpv: game clip was {near:.3} .. {far:.0}; now 0.02");
    let object = camera_object(camera);
    if object == 0 {
        let _ = game.stop_rendering_cameras(0);
        camera.destroy();
        return Err(Error::Refused("could not find the script camera's object"));
    }
    camera_guard::begin(game.now_ms() + HOLD_MS);
    Ok((camera, object))
}

fn new_flight(game: &Game<'_>, camera: Camera, start: Vec3, home: Vec3, settle: bool, model: Option<model::Model>) -> Flight {
    let now = game.now_ms();
    Flight {
        camera,
        started: now,
        next_report: now + 3000,
        recoveries: 0,
        probes: 0,
        next_focus: now,
        start,
        home,
        settle_until: if settle { now + SETTLE_MS } else { 0 },
        gear: option(bridge::OPT_PILOT_GEAR) == 1,
        model,
        outside: false,
    }
}

/// Flies the parked drone on from where it waits.
fn fly_on(game: &Game<'_>) -> Result<()> {
    let b = ready(game)?;
    let drone = b.position();
    if !drone.is_finite() {
        return Err(Error::Refused("the parked drone has no position"));
    }
    let player = game.player().ok();
    let feet = player.as_ref().and_then(|p| p.position().ok());
    // A drone parked far away: let the world there stream in first.
    if feet.is_some_and(|p| p.distance(drone) > 60.0) {
        let _ = game.set_streaming_focus(Some(drone), 2500);
    }
    let yaw = game.gameplay_camera().rotation.yaw;
    let (camera, object) = start_camera(game, drone, yaw)?;
    // The prop left where the drone was parked, or a new one there.
    let model = parked_model().take().or_else(|| {
        let r = b.rotation();
        let rows = if r.iter().all(|v| v.is_finite()) { model::rows(r) } else { zrox_rt::math::basis(yaw) };
        (b.drone_model() != 0).then(|| model::Model::spawn(drone, rows)).flatten()
    });
    let own = model.as_ref().map_or(0, |m| m.address());
    let ignore = player.as_ref().map(|p| p.entity());
    let (planes, water) = world::surroundings(game, drone, Vec3::ZERO, ignore.as_ref(), own);
    b.publish_world(&planes, water);
    if planes.is_empty() {
        // Held until surfaces show up around it (see keep_flying).
        b.set_game_running(false);
    }
    b.resume();
    b.attach_camera(object);
    zrox::log!(
        "larp-fpv: flying on from ({:.2}, {:.2}, {:.2}), {} surfaces there, camera {} object {object:#x}",
        drone.x, drone.y, drone.z, planes.len(), camera.id()
    );
    let start_home = home().unwrap_or(drone);
    *flight() = Some(new_flight(game, camera, drone, start_home, true, model));
    Ok(())
}

/// A fresh drone on the ground in front of the player.
fn take_off(game: &Game<'_>) -> Result<()> {
    let b = ready(game)?;
    let player = game.player()?;
    // The world may still be streaming around the last drone, far away: bring it back here.
    let _ = game.set_streaming_focus(None, 0);
    let at = player.position()?;
    let view = game.gameplay_camera();
    let yaw = view.rotation.yaw;
    let forward = look_direction(Rotation { yaw, ..Rotation::default() });
    let target = at + forward * 2.0;
    let ground = match game.raycast(target + Vec3::UP * 2.0, target - Vec3::UP * 10.0, Hits::MAP, Some(&player.entity()))? {
        Some(hit) => hit.position.z,
        None => {
            zrox::log!("larp-fpv: no ground found ahead; using the player's feet");
            at.z - 1.0
        }
    };
    let spawn = Vec3::new(target.x, target.y, ground + 0.02);

    let (camera, object) = start_camera(game, spawn + Vec3::UP * 0.05, yaw)?;
    let centre = spawn + Vec3::UP * 0.1;
    let (planes, water) = world::surroundings(game, centre, Vec3::ZERO, Some(&player.entity()), 0);
    b.publish_world(&planes, water);
    zrox::log!("larp-fpv: {} surfaces around the take-off point, water {:?}", planes.len(), water);
    if planes.is_empty() {
        // Held until surfaces show up around it (see keep_flying), as when flying on.
        b.set_game_running(false);
    }
    b.spawn(spawn, yaw, ground);
    b.attach_camera(object);
    // A fresh drone: the last one's prop goes.
    if let Some(m) = parked_model().take() {
        m.remove();
    }
    let model = if b.drone_model() != 0 { model::Model::spawn(centre, zrox_rt::math::basis(yaw)) } else { None };
    zrox::log!(
        "larp-fpv: take-off at ({:.2}, {:.2}, {:.2}) heading {:.3}, camera {} object {object:#x}",
        spawn.x, spawn.y, spawn.z, yaw, camera.id()
    );
    *home() = Some(spawn);
    *flight() = Some(new_flight(game, camera, spawn + Vec3::UP * 0.1, spawn, true, model));
    Ok(())
}

/// The game's object behind a script camera handle, which fpvhost writes the view into.
fn camera_object(camera: Camera) -> usize {
    let lookup: extern "C" fn(i32) -> usize =
        // SAFETY: the loader only links this mod into game build 1.0.2.1, where this is the
        // handle lookup the SET_CAM_* commands use; called under the script lock as they do.
        unsafe { core::mem::transmute(zrox::hooks::game_base() + CAM_FROM_HANDLE_RVA as usize) };
    zrox_rt::engine::script_locked(|| lookup(camera.id()))
}

/// The world streams around the drone, not the character, once the drone is this far from him
/// sideways (checked every FOCUS_EVERY_MS). The game keeps vehicles solid only within about 30 m of
/// its focus: with the handover at 60 m, the drone flew through cars and buses between about 30
/// and 68 m from the character and landed on them closer in or farther out.
const FOCUS_FROM_M: f32 = 15.0;
/// Often enough that a fast drone (36 m/s at 130 km/h) does not outrun its own solid zone.
const FOCUS_EVERY_MS: u64 = 300;

/// Keeps the flight going; returns the drone's height above the take-off point.
fn keep_flying(game: &Game<'_>, paused: bool) -> Option<f32> {
    let now = game.now_ms();
    let f = flight().as_mut()?;
    if !f.camera.exists() {
        park(game, "the game removed the camera");
        return None;
    }
    // The game clears a disable at its next input update, so this is renewed every call.
    if !paused {
        for c in FLY_BLOCKED {
            controls::disable_with_related(game, c);
        }
    }
    if !f.outside {
        camera_guard::renew(now + HOLD_MS);
        if !game.cameras_rendering() || !f.camera.is_rendering() {
            if game.render_cameras(&f.camera, 0).is_ok() {
                f.recoveries += 1;
                if f.recoveries <= 5 {
                    zrox::log!("larp-fpv: took the screen back ({})", f.recoveries);
                }
            }
        }
    }
    let b = bridge::get().ok()?;
    // fpvhost handled the take-off but has no drone (it could not create one): give the player
    // the character back, with fpvhost's reason, rather than a camera nothing moves.
    if b.idle() && b.state() == bridge::STATE_READY {
        let why = b.message();
        end_flight(game, "fpvhost has no drone");
        zrox::log!("larp-fpv: no drone: {why}");
        let _ = game.notify(&alloc::format!("LarpFPV: {why} (see fpvhost.log)"));
        return None;
    }
    // Until fpvhost has handled the spawn, its position is still the last flight's (or zero).
    let drone = if b.idle() { b.position() } else { f.start };
    if !drone.is_finite() {
        return None;
    }
    // Hidden while the FPV camera shows: that camera sits inside it.
    let hide = !f.outside && game.cameras_rendering() && f.camera.is_rendering();
    let rotation = b.rotation();
    if let Some(m) = f.model.as_mut() {
        // Until fpvhost has handled the spawn the prop stays where it was created; a non-finite
        // rotation would write NaN rows into the live prop: skip this tick.
        if b.idle() && rotation.iter().all(|v| v.is_finite()) && !m.place(game, drone, model::rows(rotation), hide) {
            f.model = None;
            zrox::log!("larp-fpv: drone model: the game removed it; flying on without it");
        }
    }
    let own = f.model.as_ref().map_or(0, |m| m.address());
    let player = game.player().ok();
    let ignore = player.as_ref().map(|p| p.entity());
    let (planes, water) = world::surroundings(game, drone, b.velocity(), ignore.as_ref(), own);
    b.publish_world(&planes, water);
    f.probes += 1;
    // A take-off spot the game may not have loaded yet: the drone stays paused
    // until surfaces show up around it, or SETTLE_MS have passed.
    if f.settle_until != 0 {
        if planes.is_empty() && now < f.settle_until {
            b.set_game_running(false);
        } else {
            zrox::log!("larp-fpv: {} surfaces around the drone; flying", planes.len());
            f.settle_until = 0;
            b.set_game_running(!paused);
        }
    }
    // The drone is heard from the character's feet when the player chose so.
    b.set_pilot(player.as_ref().and_then(|p| p.position().ok()));
    // When libfpv hears the drone from the pilot ("Hear the drone from": the pilot, nowhere, or
    // Auto on the outside view), the game's own sound is heard from the character's head too,
    // facing the character's way. A failed read keeps the last head for this tick.
    if b.flags() & bridge::FLAG_HEARD_FROM_PILOT == 0 {
        listener::set_player(None);
    } else if let Some(head) = player.as_ref().and_then(|p| {
        let facing = look_direction(Rotation { yaw: p.heading().ok()?, ..Rotation::default() });
        Some((p.position().ok()? + Vec3::UP * 0.7, facing))
    }) {
        listener::set_player(Some(head));
    }
    // Let the world (and its collision) stream around the drone once it is away from the player.
    if now >= f.next_focus {
        f.next_focus = now + FOCUS_EVERY_MS;
        // Sideways only: a drone that dived far below the map must not pull the world away
        // from the player.
        let far = player.as_ref().and_then(|p| p.position().ok()).is_some_and(|p| {
            let (dx, dy) = (p.x - drone.x, p.y - drone.y);
            dx * dx + dy * dy > FOCUS_FROM_M * FOCUS_FROM_M && drone.z > p.z - 30.0
        });
        if far {
            let _ = game.set_streaming_focus(Some(drone), 2500);
        }
    }
    if now >= f.next_report {
        let secs = (now + 5000 - f.next_report) as f32 / 1000.0;
        f.next_report = now + 5000;
        zrox::log!("larp-fpv: drone flags {:#x}", b.flags());
        zrox::log!(
            "larp-fpv: {}s: drone at ({:.1}, {:.1}, {:.1}) {:.0} km/h armed {} camera writes {}; {} surfaces, water {:?}, {:.0} probe rounds/s; character {:.0} m away",
            (now - f.started) / 1000, drone.x, drone.y, drone.z, b.speed_kmh(), b.armed(), b.writes(),
            planes.len(), water, f.probes as f32 / secs.max(1.0),
            player.as_ref().and_then(|p| p.position().ok()).map_or(-1.0, |p| p.distance(drone))
        );
        f.probes = 0;
    }
    if f.outside {
        return None; // no OSD over the game's own view
    }
    // Betaflight's altitude is the height above where it armed: here, above the take-off point.
    Some(drone.z - f.home.z)
}

/// A parked drone falls and comes to rest: the surfaces around it stay current while it moves.
fn keep_parked(game: &Game<'_>) {
    let Ok(b) = bridge::get() else { return };
    let (drone, velocity) = (b.position(), b.velocity());
    if b.state() != bridge::STATE_PARKED || !b.idle() || !drone.is_finite() {
        return;
    }
    // The prop left at the parked drone follows it while it falls and comes to rest.
    let rotation = b.rotation();
    let gone = parked_model()
        .as_mut()
        .is_some_and(|m| rotation.iter().all(|v| v.is_finite()) && !m.place(game, drone, model::rows(rotation), false));
    if gone {
        *parked_model() = None;
        zrox::log!("larp-fpv: drone model: the game removed the parked drone's prop");
    }
    if velocity.length() < 0.1 {
        return;
    }
    let own = parked_model().as_ref().map_or(0, |m| m.address());
    let player = game.player().ok();
    let ignore = player.as_ref().map(|p| p.entity());
    let (planes, water) = world::surroundings(game, drone, velocity, ignore.as_ref(), own);
    // None found: the world there may not be loaded (parked far away); keep the last set.
    if !planes.is_empty() {
        b.publish_world(&planes, water);
    }
}

/// F1: hands the screen to the game's own camera, or takes it back for the FPV camera. Only the
/// view changes: the drone flies on and the controls stay kept from the character.
fn toggle_view(game: &Game<'_>, f: &mut Flight) {
    f.outside = !f.outside;
    if let Ok(b) = bridge::get() {
        b.set_view(f.outside);
    }
    if f.outside {
        camera_guard::release();
        let _ = game.stop_rendering_cameras(0);
    } else {
        camera_guard::renew(game.now_ms() + HOLD_MS);
        // A failure here is retried by keep_flying's take-back.
        let _ = game.render_cameras(&f.camera, 0);
    }
    zrox::log!("larp-fpv: view: {}", if f.outside { "outside (the game's camera)" } else { "FPV" });
}

/// The flying drone's position and velocity, while people should react to it.
fn reacting_drone() -> Option<(Vec3, Vec3)> {
    let f = flight().as_ref()?;
    let b = bridge::get().ok()?;
    (f.settle_until == 0 && b.idle() && b.state() == bridge::STATE_FLYING).then(|| (b.position(), b.velocity()))
}

/// Puts the menu, the OSD and the props on screen as the options and the flight want them.
fn show_overlay(game: &Game<'_>, focused: bool, altitude: Option<f32>) {
    // SAFETY: home thread only, like FLIGHT.
    let menu = unsafe { &mut *MENU.0.get() };
    let b = bridge::get().ok();
    let view = menu.tick(game, b, focused);
    let values = menu.values();
    let value = |i: usize| values.get(i).copied().unwrap_or(0);
    let mut cells = [0u8; bridge::OSD_CELLS];
    let mut frame = overlay::Frame { simple: None, grid: None, digital: value(bridge::OPT_VIDEO) == 1, wide: value(bridge::OPT_ASPECT) == 1, props: None, video: None, signal: None, menu: view };
    let mut signal = alloc::vec::Vec::new();
    if let (Some(b), Some(alt)) = (b, altitude) {
        let osd_off = b.flags() & bridge::FLAG_OSD_DISABLED != 0;
        match value(bridge::OPT_OSD) {
            0 if !osd_off => {
                if let Some((seq, rows)) = b.osd(&mut cells) {
                    frame.grid = Some((seq, &cells[..], rows));
                }
            }
            1 if !osd_off => frame.simple = Some(overlay::simple_text(b.cell_voltage(), b.speed_kmh(), alt)),
            _ => {}
        }
        frame.video = Some(b.video_noise());
        if let Some((seq, n, pic, roll)) = b.signal(&mut signal) {
            frame.signal = Some(overlay::Signal { seq, lines: &signal[..], count: n, picture: pic, roll });
        }
        if value(bridge::OPT_PROPS) == 0 {
            frame.props = b.props();
        }
    }
    overlay::update(game, frame);
}

/// War mode: the drone hit a vehicle or a person. The explosion goes off, the cinematic camera
/// takes the screen from the FPV camera, and the drone is gone (F2 takes off a new one).
fn detonate(game: &Game<'_>, blast: Vec3, incoming: Vec3) {
    let Some(f) = flight().take() else { return };
    war::detonate(game, blast, incoming);
    if let Some(m) = f.model {
        m.remove();
    }
    if let Some(m) = parked_model().take() {
        m.remove();
    }
    *home() = None;
    let mut released = true;
    if let Ok(b) = bridge::get() {
        released = b.detach_camera();
        b.set_pilot(None);
        b.set_view(false);
        b.despawn();
    }
    listener::set_player(None);
    if !war::cinematic() {
        camera_guard::release();
        let _ = game.stop_rendering_cameras(0);
    }
    if !released {
        zrox::log!("larp-fpv: fpvhost was still writing the camera; leaving it alive rather than destroying it under a write");
    } else if f.camera.exists() {
        f.camera.destroy();
    }
    zrox::log!("larp-fpv: war mode: the drone exploded after {}s of flight", (game.now_ms() - f.started) / 1000);
}

/// Parks the drone (fpvhost disarms it, and it comes to rest) and gives the normal camera back.
fn park(game: &Game<'_>, reason: &str) {
    if end_flight(game, reason) {
        if let Ok(b) = bridge::get() {
            b.park();
        }
    }
}

/// Gives the normal camera back; the drone itself stays with fpvhost. Whether a flight ended.
fn end_flight(game: &Game<'_>, reason: &str) -> bool {
    let Some(f) = flight().take() else { return false };
    // The prop stays where the drone rests, shown now that the FPV camera is gone.
    if let Some(mut m) = f.model {
        m.set_hidden(game, false);
        *parked_model() = Some(m);
    }
    let mut released = true;
    if let Ok(b) = bridge::get() {
        released = b.detach_camera();
        b.set_pilot(None);
        b.set_view(false);
    }
    listener::set_player(None);
    let blocked = camera_guard::release();
    let _ = game.stop_rendering_cameras(0);
    if !released {
        zrox::log!("larp-fpv: fpvhost was still writing the camera; leaving it alive rather than destroying it under a write");
    } else if f.camera.exists() {
        f.camera.destroy();
    }
    zrox::log!(
        "larp-fpv: camera back to the player ({reason}) after {}s; game stop calls held back {blocked}, screen re-taken {}",
        (game.now_ms() - f.started) / 1000,
        f.recoveries
    );
    true
}
