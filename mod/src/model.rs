//! The game's own drone prop where the FPV drone flies (larpfpv.ini drone_model, on by default), so
//! the world has a drone in it. Created with a direct OBJECT_CREATE_AT although the model never
//! reports loaded (its drawable arrives about a second later), turned each tick
//! by writing the matrix rows and moved with the position setter. Hidden (alpha 0) while the FPV
//! camera shows: that camera sits inside it.

use zrox::{Game, ScriptHandle, Vec3};
use zrox_rt::engine::{self, rd, wr, Pool};
use zrox_rt::layout::game as g;
use zrox_rt::link::game_addr;

/// prop_am_ld_bj_drone_dzy_01a: about 29 x 20 x 6 cm, its origin at the bottom of the body.
pub const HASH: u64 = 0x755e_adb3_8914_2843;
/// Lowers the prop from the drone's position to its bottom: a resting drone's position is 8.8 cm
/// above the ground (fpvhost keeps it SURFACE_MARGIN off surfaces), so the prop then sits on it.
pub const DROP: f32 = 0.085;

pub struct Model {
    obj: usize,
    slot: u32,
    /// The alpha state last set (None: set it at the next place).
    hidden: Option<bool>,
    drawn: bool,
}

/// Right, forward and up (the entity matrix rows) of the rotation quaternion (x, y, z, w). The
/// 2/|q|^2 form gives a true rotation for any non-zero length, so a torn read needs no square root.
pub fn rows(q: [f32; 4]) -> [Vec3; 3] {
    let [x, y, z, w] = q;
    let n = x * x + y * y + z * z + w * w;
    let s = if n > 1e-12 { 2.0 / n } else { 0.0 };
    [
        Vec3::new(1.0 - s * (y * y + z * z), s * (x * y + w * z), s * (x * z - w * y)),
        Vec3::new(s * (x * y - w * z), 1.0 - s * (x * x + z * z), s * (y * z + w * x)),
        Vec3::new(s * (x * z + w * y), s * (y * z - w * x), 1.0 - s * (x * x + y * y)),
    ]
}

impl Model {
    /// Creates the prop at the pose; None (logged) if the game has no such model or refuses.
    pub fn spawn(at: Vec3, rows: [Vec3; 3]) -> Option<Model> {
        if engine::lookup_model(HASH).is_none() {
            zrox::log!("larp-fpv: drone model: the game has no prop_am_ld_bj_drone_dzy_01a; flying without it");
            return None;
        }
        Self::create(HASH, at, rows)
    }

    /// Creates a prop of model `hash` (the game knows it) at the pose; None (logged) if the game refuses.
    pub fn create(hash: u64, at: Vec3, rows: [Vec3; 3]) -> Option<Model> {
        let [r, f, u] = rows;
        let o = at - u * DROP;
        #[repr(C, align(32))]
        struct Mtx([[f32; 4]; 4]);
        let m = Mtx([[r.x, r.y, r.z, 0.0], [f.x, f.y, f.z, 0.0], [u.x, u.y, u.z, 0.0], [o.x, o.y, o.z, 0.0]]);
        // SAFETY: the game global and function engine::create_object uses, with a full matrix.
        let obj = unsafe {
            let owner = rd::<u32>(game_addr(g::SCRIPT_OWNER_DEFAULT));
            let create: extern "C" fn(u64, *const Mtx, u32, u32) -> usize = core::mem::transmute(game_addr(g::OBJECT_CREATE_AT.rva));
            create(hash, &m, 1, owner)
        };
        let Some(slot) = Pool::Objects.slot_of(obj).filter(|_| obj != 0) else {
            zrox::log!("larp-fpv: drone model: the game refused to create it ({obj:#x}); flying without it");
            return None;
        };
        Some(Model { obj, slot, hidden: None, drawn: false })
    }

    pub fn alive(&self) -> bool {
        Pool::Objects.slot_of(self.obj) == Some(self.slot)
    }

    /// The prop's address, to tell it apart in line probe hits.
    pub fn address(&self) -> usize {
        self.obj
    }

    /// Moves and turns it to the pose, `hide` while the FPV camera shows. False once the game
    /// removed it.
    pub fn place(&mut self, game: &Game<'_>, at: Vec3, rows: [Vec3; 3], hide: bool) -> bool {
        if !self.alive() {
            return false;
        }
        // SAFETY: our live object (slot checked above).
        unsafe {
            for (off, r) in [g::entity::RIGHT, g::entity::FORWARD, g::entity::UP].into_iter().zip(rows) {
                wr::<f32>(self.obj + off, r.x);
                wr::<f32>(self.obj + off + 4, r.y);
                wr::<f32>(self.obj + off + 8, r.z);
            }
            set_position(self.obj, at - rows[2] * DROP);
            // The alpha set before the drawable arrives may not reach it: set it again then.
            if !self.drawn && rd::<usize>(self.obj + g::ENTITY_DRAWABLE) != 0 {
                self.drawn = true;
                self.hidden = None;
            }
        }
        self.set_hidden(game, hide);
        true
    }

    /// Hides it (alpha 0) or shows it again; no-op once the game removed it.
    pub fn set_hidden(&mut self, game: &Game<'_>, hide: bool) {
        if self.hidden == Some(hide) || !self.alive() {
            return;
        }
        // SAFETY: our live object (slot checked above).
        let h = ScriptHandle(unsafe { engine::script_handle(self.obj) });
        if let Ok(e) = game.entity_from_handle(h) {
            if (if hide { e.set_alpha(0) } else { e.reset_alpha() }).is_ok() {
                self.hidden = Some(hide);
            }
        }
    }

    pub fn remove(self) {
        if self.alive() {
            // SAFETY: still our live object.
            unsafe { engine::delete_object(self.obj) };
        }
    }
}

/// The entity's own SetPosition virtual (vtable +0x178); Z-ROX's wrapper only calls slots it knows,
/// so a CObject override is called directly (same virtual, same signature).
unsafe fn set_position(obj: usize, at: Vec3) {
    if !engine::set_entity_position(obj, at, false) {
        #[repr(C, align(16))]
        struct F4([f32; 4]);
        let f: extern "C" fn(usize, *const F4, u8, u8, u8) = core::mem::transmute(rd::<usize>(rd::<usize>(obj) + g::VT_SET_POSITION as usize));
        f(obj, &F4([at.x, at.y, at.z, 0.0]), 1, 1, 0);
    }
}
