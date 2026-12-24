//! # Z-ROX: mods for GTA VI, in Rust
//!
//! A mod registers **actions**: named closures bound to hotkeys. When the player presses an
//! action's hotkey, Z-ROX runs it and hands it a [`Game`], through which it reaches typed,
//! checked handles ([`Player`], [`Ped`], [`Vehicle`]). Z-ROX hooks the game's cheat-input handler
//! to run trainer actions, so actions run inside the game's own input handling.
//!
//! ```ignore
//! #![no_std]
//! use zrox::{Error, Key};
//!
//! zrox::register!(|m: &mut zrox::Mod| {
//!     // Vehicles and weapons by the names the game shows.
//!     m.action("spawn_banshee", Key::F5, |g| {
//!         let banshee = g.find_vehicle_models("Banshee").into_iter().next().ok_or(Error::NotFound)?;
//!         let me = g.player()?;
//!         let car = g.spawn_vehicle(banshee.model, me.ahead(5.0)?, me.heading()?)?;
//!         me.enter(&car)
//!     });
//!     m.action("give_rifle", Key::F6, |g| {
//!         let rifle = g.weapons().into_iter().find(|w| w.name == "Assault Rifle").ok_or(Error::NotFound)?;
//!         g.player()?.give_weapon(rifle.weapon, 250)
//!     });
//!     m.action("clear_wanted", Key::F7, |g| g.player()?.clear_wanted_level());
//! });
//! ```
//!
//! Hotkeys can be rebound by the player in `zrox.toml` (`[keys] spawn_vehicle = "Ctrl+F5"`), and
//! the mod can read its own settings from the `[mod]` section ([`Mod::setting`]).
//!
//! A mod crate is a `cdylib` built for `x86_64-pc-windows-msvc` with `panic = "abort"`;
//! `zrox-patch` links the DLL into the user's own game executable. See `docs/writing-a-mod.md`.
//!
//! Actions must not panic: a panic is logged and ends the game process.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod appearance;
pub mod audio;
pub mod camera;
pub mod catalog;
pub mod commands;
pub mod console;
pub mod controls;
mod cutscene;
mod entity;
mod error;
pub mod events;
pub mod files;
pub mod fire;
pub mod gearsok;
mod game;
mod groups;
pub mod hot;
mod hud;
mod ids;
pub mod interior;
pub mod items;
pub mod menu;
pub mod ped_state;
mod player_ped;
pub mod query;
pub mod profile;
mod particles;
mod prompt;
mod registry;
mod runtime;
pub mod guide;
pub mod route;
pub mod scaleform;
pub mod schedule;
pub mod scripts;
pub mod stats;
pub mod storage;
pub mod story;
mod tasks;
pub mod textures;
mod spawn;
mod streaming;
mod vehicle_style;
mod vehicles;
pub mod weapons;
pub mod world;

/// Evail (2026-12-14): what the host draws beside the menu.
pub mod speedo {
    /// The speedometer: `Some(m/s)` shows it, `None` hides it.
    pub fn speed(speed: Option<f32>) {
        crate::runtime::publish_speed(speed);
    }

    /// What kind of gauge the host draws.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u32)]
    pub enum Kind {
        Car = 1,
        SuperCar = 2,
        RaceCar = 3,
        MuscleCar = 4,
        Suv = 5,
        OffRoad = 6,
        CityCar = 7,
        Truck = 8,
        Emergency = 9,
        Military = 10,
        Motorcycle = 11,
        Bicycle = 12,
        Boat = 13,
        JetSki = 14,
        Helicopter = 15,
        Plane = 16,
    }

    /// Flag bits of [`Reading::flags`].
    pub const ENGINE_ON: u32 = 1;
    pub const IN_AIR: u32 = 2;
    pub const IN_WATER: u32 = 4;
    /// Moving backwards.
    pub const REVERSING: u32 = 8;
    /// The host is to show the vehicle's keys by the gauge.
    pub const KEY_HINTS: u32 = 16;
    /// The host shows the speed in mph (Evail Speedometer's Units row), not km/h.
    pub const MPH: u32 = 32;

    /// How the host draws this mod's menu: 0 the Evail menu at the left (the default), 1 the
    /// speedometer's small menu, dark glass above the gauge (Evail Speedometer).
    pub fn menu_look(look: u32) {
        crate::runtime::MENU_LOOK.store(look, core::sync::atomic::Ordering::Relaxed);
    }

    /// Places for [`layout`]: the lower right corner (the default), the middle of the bottom
    /// edge, the middle of the right edge, and (2026-12-24) the lower left corner
    /// itself, for those who play without the minimap, and beside the minimap.
    pub const LOWER_RIGHT: u32 = 0;
    pub const LOWER_MIDDLE: u32 = 1;
    pub const RIGHT_MIDDLE: u32 = 2;
    pub const LOWER_LEFT: u32 = 3;
    pub const BESIDE_MAP: u32 = 4;

    /// Where and how big the host draws the gauge and the speedometer's menu: `place` one of the
    /// places above, `percent` the size (100 the normal one; the host takes 50 to 200).
    pub fn layout(place: u32, percent: u32) {
        let word = (place & 0xFF) | (percent.min(0xFF) << 8);
        crate::runtime::LAYOUT.update(core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed, |w| (w & !0xFFFF) | word);
    }

    /// Styles for [`style`] (2026-12-18): the gauge as it was (the default), a small plate with
    /// the numbers and lamps only, a car's dashboard (two dials; an aircraft's instrument panel),
    /// and numbers on the windshield, without a plate.
    pub const STANDARD: u32 = 0;
    pub const MINIMAL: u32 = 1;
    pub const DASHBOARD: u32 = 2;
    pub const WINDSHIELD: u32 = 3;

    /// How the host draws the gauge: one of the styles above (a host without styles draws the
    /// standard one).
    pub fn style(style: u32) {
        crate::runtime::LAYOUT.update(core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed, |w| {
            (w & !0xFF_0000) | ((style & 0xFF) << 16)
        });
    }

    /// The vehicle's pitch (nose up positive) and roll (right side down positive) in degrees, for
    /// the dashboard's and the windshield's horizon; NaN when unknown. Before [`show`].
    pub fn attitude(pitch: f32, roll: f32) {
        crate::runtime::publish_attitude(pitch, roll);
    }

    /// The dashboard's small meters (2026-12-22), each 0 to 1 and `None` where the vehicle has none:
    /// the petrol left, how whole the engine is, the nitrous left, and whether that is on. Before
    /// [`show`].
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Meters {
        pub fuel: Option<f32>,
        pub engine: Option<f32>,
        pub nitrous: Option<f32>,
        pub boosting: bool,
    }

    /// Shows them (in the Dashboard style).
    pub fn meters(m: Meters) {
        crate::runtime::publish_meters(m);
    }

    /// Whether another mod lays arrows on the road along the route to the player's own mark now
    /// (x3GPS with its arrows on): the host tells.
    pub fn arrows_elsewhere() -> bool {
        crate::runtime::arrows_elsewhere()
    }

    /// Where the host cannot see what the game shows in the gauge's corner (a 4K picture), it asks the
    /// mod: the corner's left edge, in parts of the output's width.
    pub fn corner_asked() -> Option<f32> {
        crate::runtime::corner_asked()
    }

    /// The upper edge of what the game shows there, in parts of the output's height.
    pub fn corner(top: Option<f32>) {
        crate::runtime::publish_corner(top);
    }

    /// What the strip above the gauge says of the GPS route (2026-12-18).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Directions {
        /// The route's colour, 0xRRGGBB.
        pub color: u32,
        /// Metres left to the goal.
        pub left: f32,
        /// The next turn: degrees (left positive, 45, 90, 135 or 180 either way) and the metres to
        /// it.
        pub turn: Option<(i32, f32)>,
    }

    /// Shows the route above the gauge, or takes it away with `None`. Before [`show`].
    pub fn directions(d: Option<Directions>) {
        crate::runtime::publish_directions(d);
    }

    /// Whether the host keeps room for the route's strip between the gauge and the menu.
    pub fn route_strip(on: bool) {
        crate::runtime::LAYOUT.update(core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed, |w| {
            (w & !(1 << 24)) | (u32::from(on) << 24)
        });
    }

    /// One reading of the vehicle the player is in.
    pub struct Reading<'a> {
        /// m/s.
        pub speed: f32,
        pub kind: Kind,
        /// The vehicle's top speed, m/s (0 if unknown).
        pub top: f32,
        /// Metres above the ground (NaN if unknown).
        pub height: f32,
        /// Metres above the sea.
        pub altitude: f32,
        /// Vertical speed, m/s (up is positive).
        pub climb: f32,
        /// Compass bearing in degrees (0 north, 90 east).
        pub heading: f32,
        /// -1 reverse, 0 neutral, 1.. forward gears; `i32::MIN` if unknown.
        pub gear: i32,
        /// Engine speed in rpm (negative if unknown).
        pub rpm: f32,
        /// The engine's redline in rpm (0 if unknown).
        pub redline: f32,
        pub flags: u32,
        /// The vehicle functions on (the trainer's own bits, for the host's key panel).
        pub functions: u32,
        pub name: &'a str,
    }

    /// Shows the gauge for `r`, or hides it with `None`.
    pub fn show(r: Option<&Reading<'_>>) {
        crate::runtime::publish_reading(r);
    }
}

pub use camera::{Camera, CameraView, Ease};
pub use catalog::{VehicleModel, WeaponModel};
pub use cutscene::Cutscene;
pub use entity::{Entity, EntityKind, Object, PoolStats, ScriptHandle};
pub use vehicle_style::{VehicleCustomItem, VehiclePart, Wheel};
pub use error::{Error, Result};
pub use particles::{EffectOptions, LoopedEffect, ParticleEffect};
pub use events::{Args, GameEvent, ModEvent, RemovedEntity, Value, Zone};
pub use files::{DataFile, DataFileKind};
pub use fire::Fire;
pub use game::{Game, Ped, Player, Vehicle};
pub use hud::{Blip, BlipInfo, BlipType, Subtitle};
pub use ids::{vehicle, Model, Weapon};
pub use interior::Interior;
pub use items::{Item, ItemInfo};
pub use menu::{Menu, MenuHandler, Page, Row};
pub use ped_state::{DamageType, DeathState};
pub use registry::{Mod, ModInfo};
pub use scaleform::{GameMovie, Movie, MovieArg, MovieValue};
pub use schedule::{Flow, Sequence, TaskId};
pub use scripts::Script;
pub use groups::{Formation, Relationship, RelationshipGroup, Squad};
pub use tasks::{DrivingStyle, Gait, Task, TaskKind, TaskSequence, TaskStatus};
pub use streaming::{Asset, AssetKind};
pub use storage::{Settings, Store};
pub use story::{CriminalStatus, RelationshipLevel};
pub use vehicles::{Door, Seat};
pub use zrox_rt::hash;
pub use zrox_rt::hooks;
pub use zrox_rt::keys::{Chord, Key};
pub use zrox_rt::math::{heading_of, look_direction, wrap_angle, Rotation, Vec3};
pub use world::{weather, Date, WeatherState};

/// Host Windows process primitives (PEB-resolved Win32 APIs and runtime mutex) for low-level mods.
pub mod host {
    pub use zrox_rt::sys::Mutex;
    pub use zrox_rt::win32::*;
}

/// Writes a line to `zrox.log` (`format!` syntax).
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::__private::rt::log::write_fmt(::core::format_args!($($t)*)) };
}

/// Not public API: what `register!` expands to needs these.
#[doc(hidden)]
pub mod __private {
    pub use crate::runtime::{dispatch, queue_action, unload};
    pub use zrox_rt as rt;

    pub fn on_panic(info: &core::panic::PanicInfo) -> ! {
        rt::log::fatal(info);
        rt::sys::abort()
    }
}

/// Declares the mod. Use it once, at the crate root, with a function or non-capturing closure that
/// registers the mod's actions:
///
/// ```ignore
/// zrox::register!(|m: &mut zrox::Mod| {
///     m.action("hello", zrox::Key::F8, |g| { zrox::log!("{:?}", g.player()?.position()?); Ok(()) });
/// });
/// ```
///
/// Besides the registration, this emits what makes the crate a Z-ROX image: the link block the
/// patcher fills, the hook entry, the allocator, the panic handler and the few C symbols a
/// freestanding Windows image must define. Registration runs once, on the first hook call.
#[macro_export]
macro_rules! register {
    ($register:expr $(,)?) => {
        #[unsafe(no_mangle)]
        #[used]
        pub static mut ZROX_LINK: $crate::__private::rt::layout::Link = $crate::__private::rt::layout::Link::unlinked();

        extern "C" fn __zrox_dispatch() {
            let register: fn(&mut $crate::Mod) = $register;
            // SAFETY: called only from the hook entry below, with our own link block.
            unsafe { $crate::__private::dispatch(::core::ptr::addr_of!(ZROX_LINK), register, env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")) }
        }

        // The hook entry the patcher points the game at. It saves the argument registers, runs the
        // dispatcher, restores them and continues at the original target, so the game code it sits
        // in front of sees exactly what it would have.
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        ::core::arch::global_asm!(
            ".globl zrox_input_hook",
            ".p2align 4",
            "zrox_input_hook:",
            ".seh_proc zrox_input_hook",
            "push rcx",
            ".seh_pushreg rcx",
            "push rdx",
            ".seh_pushreg rdx",
            "push r8",
            ".seh_pushreg r8",
            "push r9",
            ".seh_pushreg r9",
            "sub rsp, 0x68",
            ".seh_stackalloc 0x68",
            ".seh_endprologue",
            "movdqu [rsp + 0x20], xmm0",
            "movdqu [rsp + 0x30], xmm1",
            "movdqu [rsp + 0x40], xmm2",
            "movdqu [rsp + 0x50], xmm3",
            "call {dispatch}",
            "movdqu xmm0, [rsp + 0x20]",
            "movdqu xmm1, [rsp + 0x30]",
            "movdqu xmm2, [rsp + 0x40]",
            "movdqu xmm3, [rsp + 0x50]",
            "add rsp, 0x68",
            "pop r9",
            "pop r8",
            "pop rdx",
            "pop rcx",
            "jmp qword ptr [rip + {link} + {resume}]",
            ".seh_endproc",
            // Export it, so the patcher can find it.
            ".pushsection .drectve,\"yni\"",
            ".ascii \" /EXPORT:zrox_input_hook\"",
            ".popsection",
            dispatch = sym __zrox_dispatch,
            link = sym ZROX_LINK,
            resume = const $crate::__private::rt::layout::link_offsets::HOOK_RESUME,
        );

        /// Runs one of this mod's actions by name, as if its hotkey had been pressed: tools that
        /// drive a mod (a console, a test harness, a host that loads mods while the game runs)
        /// call it. See `zrox::__private::queue_action` for the result.
        ///
        /// # Safety
        /// `name` must point at `len` readable bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn zrox_queue_action(name: *const u8, len: usize) -> i32 {
            // SAFETY: the caller's promise.
            $crate::__private::queue_action(unsafe { ::core::slice::from_raw_parts(name, len) })
        }

        /// The host keeps a copy of the mod's store (`zrox::storage::host_store`), called before the
        /// mod's first hook call.
        #[unsafe(no_mangle)]
        pub extern "C" fn zrox_host_store(read: $crate::storage::HostRead, write: $crate::storage::HostWrite, chose: $crate::storage::HostChose) {
            $crate::storage::host_store(read, write, chose);
        }

        /// Stops this copy of the mod for good, before a hot-reload host replaces it with a rebuilt
        /// one: runs its `on_unload` hooks and closes its menu. See `zrox::__private::unload` for
        /// the result.
        #[unsafe(no_mangle)]
        pub extern "C" fn zrox_unload() -> i32 {
            $crate::__private::unload()
        }

        // Stack probe for frames over a page (the MSVC `__chkstk` contract: probe `rax` bytes below
        // the caller's stack pointer, preserve every register).
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        ::core::arch::global_asm!(
            ".globl __chkstk",
            "__chkstk:",
            "push rcx",
            "push rax",
            "cmp rax, 0x1000",
            "lea rcx, [rsp + 24]",
            "jb 2f",
            "1:",
            "sub rcx, 0x1000",
            "test [rcx], rcx",
            "sub rax, 0x1000",
            "cmp rax, 0x1000",
            "ja 1b",
            "2:",
            "sub rcx, rax",
            "test [rcx], rcx",
            "pop rax",
            "pop rcx",
            "ret",
        );

        #[cfg(target_os = "windows")]
        #[global_allocator]
        static __ZROX_HEAP: $crate::__private::rt::sys::GameHeap = $crate::__private::rt::sys::GameHeap;

        #[cfg(target_os = "windows")]
        #[panic_handler]
        fn __zrox_panic(info: &::core::panic::PanicInfo) -> ! {
            $crate::__private::on_panic(info)
        }

        /// MSVC's marker that floating point is used.
        #[cfg(target_os = "windows")]
        #[unsafe(no_mangle)]
        #[used]
        pub static _fltused: i32 = 0;

        #[cfg(target_os = "windows")]
        const _: () = {
            use ::core::ffi::c_void;
            use $crate::__private::rt::sys;
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn memcpy(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
                sys::memcpy(d, s, n)
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn memmove(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
                sys::memmove(d, s, n)
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn memset(d: *mut c_void, c: i32, n: usize) -> *mut c_void {
                sys::memset(d, c, n)
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
                sys::memcmp(a, b, n)
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
                sys::memcmp(a, b, n)
            }
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn __CxxFrameHandler3(r: *mut c_void, f: *mut c_void, c: *mut c_void, d: *mut c_void) -> i32 {
                sys::cxx_frame_handler3(r, f, c, d)
            }
        };
    };
}
