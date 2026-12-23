//! Game script commands the speedometer calls by hash, in the way of CptnTrainer
//! (https://github.com/CptnMathh/CptnTrainer, GPL-3.0-or-later). Hashes and argument layouts are
//! checked against the GTA VI NativeDB of ScriptHook VI
//! (https://github.com/modpapi/scripthook-vi, CC BY 4.0) for build 1.0.2.1, and present in
//! game_scarlett_master.exe 1.0.2.1 (native-skanner). An entity takes two argument slots, a
//! vector two (x|y, z), a float or bool one.

use zrox::commands::Args;
use zrox::{Error, Game, Result, ScriptHandle, Vec3};

/// Calls `hash`; [`Error::NotFound`] when this build has no such command.
fn call(g: &Game<'_>, hash: u64, a: &Args) -> Result<()> {
    // SAFETY: every caller below builds exactly the arguments the NativeDB lists for `hash`.
    unsafe { g.call_by_hash(hash, a, 1) }.map(drop).ok_or(Error::NotFound)
}

/// `(entity, bool)`.
fn entity_bool(g: &Game<'_>, hash: u64, e: ScriptHandle, v: bool) -> Result<()> {
    let mut a = Args::new();
    a.handle(e).bool(v);
    call(g, hash, &a)
}

/// `(entity, slots...) -> float`, `None` when this build has no such command or the answer isn't a
/// number.
fn entity_to_f32(g: &Game<'_>, hash: u64, e: ScriptHandle, extra_bool: Option<bool>) -> Option<f32> {
    let mut a = Args::new();
    a.handle(e);
    if let Some(b) = extra_bool {
        a.bool(b);
    }
    // SAFETY: both callers pass the arguments the NativeDB lists for `hash`.
    let v = unsafe { g.call_by_hash(hash, &a, 1) }?.f32();
    v.is_finite().then_some(v)
}

/// The speedometer (2026-12-14): a vehicle's top speed in m/s, as the game estimates it.
pub fn vehicle_top_speed(g: &Game<'_>, veh: ScriptHandle) -> Option<f32> {
    entity_to_f32(g, 0x6EAD_60F4_01AD_0CBB, veh, None).filter(|v| *v > 1.0 && *v < 400.0) // GET_VEHICLE_ESTIMATED_MAX_SPEED
}

/// The vehicle's class in the game's own list (GET_VEHICLE_CLASS).
pub fn vehicle_class(g: &Game<'_>, veh: ScriptHandle) -> Option<i32> {
    let mut a = Args::new();
    a.handle(veh);
    // SAFETY: a vehicle, as the command takes it.
    Some(unsafe { g.call_by_hash(0xB9A1_D69F_41F0_839E, &a, 1) }?.i32())
}

/// Whether the screen is black (2026-12-22): between two places, or before the game shows.
pub fn faded_out(g: &Game<'_>) -> bool {
    // SAFETY: IS_SCREEN_FADED_OUT takes nothing and answers a bool.
    unsafe { g.call_by_hash(0x20D0_07B8_0AB8_D37F, &Args::new(), 1) }.is_some_and(|r| r.u64() & 0xFF != 0)
}

/// The speedometer (2026-12-14): metres from the entity down to the ground below it.
pub fn height_above_ground(g: &Game<'_>, e: ScriptHandle) -> Option<f32> {
    entity_to_f32(g, 0x5F70_9C16_F2C4_A451, e, Some(true)) // GET_ENTITY_HEIGHT_ABOVE_GROUND
}

// The key panel's vehicle functions (2026-12-14). Hashes and arguments from the same NativeDB;
// the names marked "guessed" are its guesses (62 % right in its own tests), so each was tried in
// the game before it got a key.

/// High beams on or off (guessed: SET_VEHICLE_FULLBEAM).
pub fn set_full_beam(g: &Game<'_>, veh: ScriptHandle, on: bool) -> Result<()> {
    entity_bool(g, 0x9408_EC23_8C9C_66B2, veh, on)
}

/// One indicator (`left`, else right) on or off (guessed: SET_VEHICLE_INDICATOR_LIGHTS, where
/// GTA V's 1 is the left).
pub fn set_indicator(g: &Game<'_>, veh: ScriptHandle, left: bool, on: bool) -> Result<()> {
    let mut a = Args::new();
    a.handle(veh).bool(left).bool(on);
    call(g, 0x1561_A233_A564_614A, &a)
}

/// The hazard lights on or off (2026-12-15: unnamed in the NativeDB, `_0x88638E3B8C6873BA`). Why
/// this one: only the right indicator lit from two `set_indicator` calls (the game keeps
/// one side at a time), and this handler, the first after SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS in the
/// name-sorted table (where a SET_VEHICLE_HAZARD_LIGHTS would sort), sets a bool on the same lights
/// component as the indicators, and the property it sets is the one stored right next to theirs.
pub fn set_hazard_lights(g: &Game<'_>, veh: ScriptHandle, on: bool) -> Result<()> {
    entity_bool(g, 0x8863_8E3B_8C68_73BA, veh, on)
}

/// All windows down (guessed: ROLL_DOWN_WINDOWS).
pub fn roll_down_windows(g: &Game<'_>, veh: ScriptHandle) -> Result<()> {
    let mut a = Args::new();
    a.handle(veh);
    call(g, 0x96BA_A334_B9DD_FC73, &a)
}

/// Window `i` up (guessed: ROLL_UP_WINDOW).
pub fn roll_up_window(g: &Game<'_>, veh: ScriptHandle, i: i32) -> Result<()> {
    let mut a = Args::new();
    a.handle(veh).i32(i);
    call(g, 0xDA11_EA31_D6B9_4BA3, &a)
}

/// Door `door` (0..3 the doors, 4 the hood, 5 the trunk) opened or shut, not at once
/// (SET_VEHICLE_DOOR_OPEN / SET_VEHICLE_DOOR_SHUT).
pub fn set_door(g: &Game<'_>, veh: ScriptHandle, door: i32, open: bool) -> Result<()> {
    let mut a = Args::new();
    if open {
        a.handle(veh).i32(door).bool(false).bool(false);
        call(g, 0x5B98_DBED_AAF3_1C6D, &a)
    } else {
        a.handle(veh).i32(door).bool(false);
        call(g, 0xE02F_15F6_95C3_DB46, &a)
    }
}

/// The doors locked (2) or unlocked (1) (SET_VEHICLE_DOORS_LOCKED).
pub fn set_doors_locked(g: &Game<'_>, veh: ScriptHandle, locked: bool) -> Result<()> {
    let mut a = Args::new();
    a.handle(veh).i32(if locked { 2 } else { 1 });
    call(g, 0xF8A2_AA26_6908_7595, &a)
}

/// How whole the engine is, 0 to 1 (GET_VEHICLE_ENGINE_HEALTH: 1 less the damage of the engine's parts).
pub fn engine_health(g: &Game<'_>, veh: ScriptHandle) -> Option<f32> {
    entity_to_f32(g, 0xBC4D_DF7E_6F24_0053, veh, None).filter(|v| (-10.0..=1.01).contains(v)).map(|v| v.clamp(0.0, 1.0))
}

/// The doors' lock status, 2 and up locked (GET_VEHICLE_DOOR_LOCK_STATUS).
pub fn door_lock_status(g: &Game<'_>, veh: ScriptHandle) -> Option<i32> {
    let mut a = Args::new();
    a.handle(veh);
    // SAFETY: the arguments the NativeDB lists.
    Some(unsafe { g.call_by_hash(0xB0DB_962C_3798_02EB, &a, 1) }?.i32())
}

// 2026-12-18: first person, the GPS route's colour and the arrows on the road.

/// Whether the game is in first person (IS_FIRST_PERSON_CAMERA_ACTIVE; its three switches are what
/// MKTrainerVI passes, https://github.com/mikakod/MKTrainerVI, GPL-3.0, and what the handler's code
/// reads: the plain test of the view).
pub fn first_person(g: &Game<'_>) -> bool {
    let mut a = Args::new();
    a.bool(true).bool(false).bool(false);
    // SAFETY: the three bools the handler reads.
    unsafe { g.call_by_hash(0xE391_F2AC_5DB3_E2CB, &a, 1) }.is_some_and(|r| r.u64() & 0xFF != 0)
}

/// The colour with this name's hash, 0xRRGGBB (_GET_COLOR_FROM_NAME: red, green, blue and alpha as
/// whole numbers to 255).
pub fn color_from_name(g: &Game<'_>, name: u32) -> Option<u32> {
    let mut c = [0u32; 4];
    let p = c.as_mut_ptr();
    let mut a = Args::new();
    a.u32(name);
    for i in 0..4 {
        a.ptr(p.wrapping_add(i).cast_const());
    }
    // SAFETY: the hash and four pointers to whole numbers that live through the call.
    unsafe { g.call_by_hash(0x0506_4E36_467E_22D2, &a, 1) }?;
    // SAFETY: just written by the command, or still 0.
    let c = unsafe { core::ptr::read_volatile(&c) };
    Some((c[0].min(255) << 16) | (c[1].min(255) << 8) | c[2].min(255))
}

/// The kind of marker that draws a model ([`MarkerType::id`]).
const MODEL_MARKER: u64 = 0x5BEA_AD65_474B_79D6;
/// The race chevron among the game's model markers. That the chevrons are markers, and this name,
/// are from GPS Heads-Up Display by garuspl (https://github.com/garuspl/gta6-gps-hud); the layout
/// below is what the command's own code reads in build 1.0.2.1.
const CHEVRON: u32 = 0x0C5B_4035;

#[repr(C, align(16))]
struct MarkerType {
    unused: [u64; 2],
    id: u64,
    unused_too: u64,
}
static MODEL_MARKER_TYPE: MarkerType = MarkerType { unused: [0; 2], id: MODEL_MARKER, unused_too: 0 };

/// What _CREATE_MARKER is given, from its second word on: it starts 8 bytes into a 16-byte aligned
/// block, which puts the vectors where the code's aligned reads need them.
#[repr(C, align(16))]
struct Marker {
    before: u64,
    kind: *const MarkerType,
    marker: u32,
    unused: [u32; 3],
    at: [f32; 4],
    color: u32,
    unused_2: [u32; 3],
    turned: [f32; 4],
    scale: [f32; 4],
    opacity: f32,
    unused_3: [u32; 3],
}
const _: () = {
    assert!(core::mem::offset_of!(Marker, marker) == 8 + 0x08);
    assert!(core::mem::offset_of!(Marker, at) == 8 + 0x18);
    assert!(core::mem::offset_of!(Marker, color) == 8 + 0x28);
    assert!(core::mem::offset_of!(Marker, turned) == 8 + 0x38);
    assert!(core::mem::offset_of!(Marker, scale) == 8 + 0x48);
    assert!(core::mem::offset_of!(Marker, opacity) == 8 + 0x58);
};

/// Puts up a race chevron at `at`: the model is 1 m wide (x), 0.66 m tall with its tip up (z) and
/// 0.16 m thick (y). `turned` in radians about x, y and z (the heading), y first; `scale` along the
/// model's own axes; the colour by its name's hash. Its number, or `None` when the game has no room
/// for it. Only inside `Script::run_as` of a script that can own it: it crashes the game otherwise.
pub fn create_chevron(g: &Game<'_>, at: Vec3, turned: [f32; 3], scale: [f32; 3], color: u32) -> Option<i32> {
    let m = Marker {
        before: 0,
        kind: &MODEL_MARKER_TYPE,
        marker: CHEVRON,
        unused: [0; 3],
        at: [at.x, at.y, at.z, 0.0],
        color,
        unused_2: [0; 3],
        turned: [turned[0], turned[1], turned[2], 0.0],
        scale: [scale[0], scale[1], scale[2], 1.0],
        opacity: 1.0,
        unused_3: [0; 3],
    };
    let mut a = Args::new();
    a.ptr(&m.kind);
    // SAFETY: a pointer to the description the command copies out of during the call.
    let made = unsafe { g.call_by_hash(0x3EE3_A8ED_B00C_611A, &a, 1) }?.i32(); // _CREATE_MARKER
    (made != 0).then_some(made)
}

/// Takes a marker away again.
pub fn remove_marker(g: &Game<'_>, marker: i32) {
    let mut a = Args::new();
    a.i32(marker);
    let _ = call(g, 0xAD5D_E3C4_D6CD_6A2C, &a); // _REMOVE_MARKER
}

/// Whether the place is on a road, as the game's traffic knows them (IS_POINT_ON_ROAD, with no
/// vehicle, as the game's own scripts pass it). `None` when this build has no such command.
pub fn point_on_road(g: &Game<'_>, at: Vec3) -> Option<bool> {
    let mut a = Args::new();
    a.vec3(at).handle(ScriptHandle::NONE);
    // SAFETY: the arguments the NativeDB lists for it.
    Some(unsafe { g.call_by_hash(0x03AC_94F6_EDA4_0B54, &a, 1) }?.bool())
}

/// Which way the traffic goes on the road nearest to `at`: the place on it the game knows, and the
/// heading there, radians (GET_CLOSEST_VEHICLE_NODE_WITH_HEADING: coords, out position, out heading,
/// kind of road, 3.0, false). `None` when there is none near, or the build has no such command.
pub fn road_way(g: &Game<'_>, at: Vec3) -> Option<(Vec3, f32)> {
    // Any road, and where the game knows none of that kind the main roads only.
    [1, 0].into_iter().find_map(|kind| {
        let (mut pos, mut heading) = ([0f32; 8], [f32::NAN; 4]);
        let mut a = Args::new();
        a.vec3(at).ptr(pos.as_mut_ptr().cast_const()).ptr(heading.as_mut_ptr().cast_const()).i32(kind).f32(3.0).bool(false);
        // SAFETY: the arguments the NativeDB lists; both places written to live through the call and
        // are larger than what is written.
        let found = unsafe { g.call_by_hash(0x34DB_CCAB_DC30_02B3, &a, 1) }?.bool();
        // SAFETY: just written by the command, or as they were.
        let (pos, heading) = unsafe { (core::ptr::read_volatile(&pos), core::ptr::read_volatile(&heading)[0]) };
        let near = |p: &Vec3| (p.x - at.x).abs() < 100.0 && (p.y - at.y).abs() < 100.0 && (p.z - at.z).abs() < 40.0;
        // A vector is packed as arguments are, or in three cells of eight bytes.
        let node = [Vec3::new(pos[0], pos[1], pos[2]), Vec3::new(pos[0], pos[2], pos[4])].into_iter().find(near)?;
        let heading = if heading.abs() > 6.5 { heading.to_radians() } else { heading };
        (found && heading.is_finite()).then_some((node, heading))
    })
}
