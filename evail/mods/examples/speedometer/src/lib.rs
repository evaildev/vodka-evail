//! Evail Speedometer: a gauge for each kind of vehicle (by default in the lower right corner), a key panel
//! above it for the vehicle's functions (high beams, hazard lights, windows, trunk, hood, lock,
//! engine), and a small menu for both. A Z-ROX mod: it reads the vehicle and switches its
//! functions in the game; the host (vodka with the Evail patch) draws the gauge, the panel and the
//! menu, in the gauge's look (`zrox::speedo::menu_look`).
//!
//! **F3** (on a pad: the right stick held in, then d-pad down) opens the menu: the speedometer and
//! the key panel on or off, km/h or mph, where it sits and how big it is, the menu's own key, and a
//! row for each vehicle function. Tab on a function's row gives it a key (the host keeps the keys in
//! `evail-keys.ini`); on the first start the functions get 1 to 7 where the game leaves them free.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod corner;
mod functions;
mod gauge;
mod natives;
mod route;
mod vehicle_kinds;

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use zrox::menu::{Event, Menu, MenuHandler, Page, Row};
use zrox::{Error, Flow, Game, Key, Mod, Result};

/// The speedometer shows in a vehicle.
static SPEEDO_ON: AtomicBool = AtomicBool::new(true);
/// The key panel shows above it.
static KEYS_ON: AtomicBool = AtomicBool::new(true);
/// The speed in mph (else km/h).
static MPH: AtomicBool = AtomicBool::new(false);
/// Where the gauge and the menu sit, and how big they are: indexes into [`PLACES`] and [`SIZES`].
static PLACE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(1);
/// How the gauge looks (2026-12-18): an index into [`STYLES`].
static STYLE: AtomicUsize = AtomicUsize::new(0);
/// The gauge is hidden in first person, where the vehicle's own dashboard shows (2026-12-18).
static HIDE_FIRST_PERSON: AtomicBool = AtomicBool::new(true);
/// The GPS route: directions above the gauge, and big arrows at the turns with a pin at the goal.
static ROUTE_HUD: AtomicBool = AtomicBool::new(true);
static ROUTE_ROAD: AtomicBool = AtomicBool::new(false);
/// Everything this mod draws is hidden (the Clean screen row, for pictures and videos). Not kept
/// across starts, so nobody wonders where the gauge went.
static CLEAN: AtomicBool = AtomicBool::new(false);

/// The Position row's places, as the host knows them, and their names.
const PLACES: [(u32, &str); 5] = [
    (zrox::speedo::LOWER_RIGHT, "Lower right"),
    (zrox::speedo::LOWER_MIDDLE, "Lower middle"),
    (zrox::speedo::BESIDE_MAP, "Beside map"),
    (zrox::speedo::LOWER_LEFT, "Lower left"),
    (zrox::speedo::RIGHT_MIDDLE, "Right middle"),
];
/// What the menu says of a place: two short lines, or the end is cut off.
const fn place_told(id: u32) -> &'static str {
    match id {
        zrox::speedo::LOWER_MIDDLE => "In the middle of the bottom edge.",
        zrox::speedo::BESIDE_MAP => "Down on the left, right next to the minimap.",
        zrox::speedo::LOWER_LEFT => "The minimap's own corner. Only for playing with the minimap off.",
        zrox::speedo::RIGHT_MIDDLE => "In the middle of the right edge.",
        _ => "In the lower right corner. It makes way for what the game shows there.",
    }
}

/// The Size row's sizes in percent, and their names.
const SIZES: [(u32, &str); 4] = [(80, "Small"), (100, "Normal"), (125, "Large"), (150, "Extra large")];

/// The Style row's styles, as the host knows them, and their names.
const STYLES: [(u32, &str); 4] = [
    (zrox::speedo::STANDARD, "Standard"),
    (zrox::speedo::MINIMAL, "Minimal"),
    (zrox::speedo::DASHBOARD, "Dashboard"),
    (zrox::speedo::WINDSHIELD, "Windshield"),
];

const MAIN: u32 = 0;
const ROW_SPEEDO: usize = 0;
const ROW_KEYS: usize = 1;
const ROW_STYLE: usize = 2;
const ROW_UNITS: usize = 3;
const ROW_PLACE: usize = 4;
const ROW_SIZE: usize = 5;
const ROW_FIRST_PERSON: usize = 6;
const ROW_ROUTE_HUD: usize = 7;
const ROW_ROUTE_ROAD: usize = 8;
const ROW_CLEAN: usize = 9;
const FIRST_FUNCTION: usize = 11;

/// The vehicle functions, in row order: the row's label (the host's key panel finds a function's
/// key by it), what it does, and its bit in `functions.rs`.
const FUNCTIONS: [(&str, &str, u32); 7] = [
    ("High beams", "Full beam on or off.", functions::HIGH_BEAM),
    ("Hazard lights", "Both indicators blinking, or off.", functions::HAZARD),
    ("Windows", "All windows down, or up again.", functions::WINDOWS),
    ("Trunk", "Opens or shuts the trunk.", functions::TRUNK),
    ("Hood", "Opens or shuts the hood.", functions::HOOD),
    ("Lock doors", "Locks or unlocks the doors.", functions::LOCKED),
    ("Engine", "Starts or stops the engine. A stopped engine stays off.", functions::ENGINE),
];

#[cfg(not(test))]
zrox::register!(register);

fn register(m: &mut Mod) {
    zrox::speedo::menu_look(1);
    // The host sends this key for whichever one the player has picked.
    m.menu(Key::F4, SpeedoMenu);
    m.on_unload(|_| {
        zrox::speedo::show(None);
        Ok(())
    });
    m.on_start(|g| {
        let store = g.store();
        SPEEDO_ON.store(store.get_bool("speedometer").unwrap_or(true), Relaxed);
        KEYS_ON.store(store.get_bool("key_panel").unwrap_or(true), Relaxed);
        MPH.store(store.get_bool("mph").unwrap_or(false), Relaxed);
        let place = store.get_i64("position").and_then(|p| PLACES.iter().position(|&(id, _)| i64::from(id) == p)).unwrap_or(0);
        let size = store.get_i64("size").and_then(|s| SIZES.iter().position(|&(pct, _)| i64::from(pct) == s)).unwrap_or(1);
        PLACE.store(place, Relaxed);
        SIZE.store(size, Relaxed);
        let style = store.get_i64("style").and_then(|s| STYLES.iter().position(|&(id, _)| i64::from(id) == s)).unwrap_or(0);
        STYLE.store(style, Relaxed);
        HIDE_FIRST_PERSON.store(store.get_bool("hide_in_first_person").unwrap_or(true), Relaxed);
        ROUTE_HUD.store(store.get_bool("route_in_hud").unwrap_or(true), Relaxed);
        ROUTE_ROAD.store(store.get_bool("route_on_road").unwrap_or(false), Relaxed);
        send_layout();
        zrox::log!(
            "hide in first person: {}, route in HUD: {}, route in world: {}",
            on_off(HIDE_FIRST_PERSON.load(Relaxed)),
            on_off(ROUTE_HUD.load(Relaxed)),
            on_off(ROUTE_ROAD.load(Relaxed))
        );
        zrox::log!(
            "speedometer: {}, key panel: {}, {}, {}, {}, {}",
            on_off(SPEEDO_ON.load(Relaxed)),
            on_off(KEYS_ON.load(Relaxed)),
            STYLES[style].1,
            if MPH.load(Relaxed) { "mph" } else { "km/h" },
            PLACES[place].1,
            SIZES[size].1
        );
        // As often as the game lets it: the gear and the revs change fast.
        let mut gauge = gauge::State::default();
        let mut route = route::State::default();
        let mut corner = corner::State::default();
        g.every(1, move |g| {
            let clean = CLEAN.load(Relaxed);
            let show = gauge::Show {
                on: SPEEDO_ON.load(Relaxed) && !clean,
                keys: KEYS_ON.load(Relaxed),
                mph: MPH.load(Relaxed),
                lamps: STYLE.load(Relaxed) != 0,
                meters: STYLES[STYLE.load(Relaxed) % STYLES.len()].0 == zrox::speedo::DASHBOARD,
                hide_in_first_person: HIDE_FIRST_PERSON.load(Relaxed),
            };
            route::step(g, &mut route, &mut gauge, show.on && ROUTE_HUD.load(Relaxed), ROUTE_ROAD.load(Relaxed) && !clean);
            if gauge::step(g, &mut gauge, &show).is_err() {
                zrox::speedo::show(None);
            }
            corner::step(g, &mut corner);
            Ok(Flow::Continue)
        });
        Ok(())
    });
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// Tells the host where to draw the gauge and the menu, and how big.
fn send_layout() {
    let (place, _) = PLACES[PLACE.load(Relaxed) % PLACES.len()];
    let (percent, _) = SIZES[SIZE.load(Relaxed) % SIZES.len()];
    zrox::speedo::layout(place, percent);
    zrox::speedo::style(STYLES[STYLE.load(Relaxed) % STYLES.len()].0);
    zrox::speedo::route_strip(ROUTE_HUD.load(Relaxed));
}

/// The menu's one page.
fn rows() -> Vec<Row> {
    let mut rows = alloc::vec![
        Row::toggle("Speedometer", SPEEDO_ON.load(Relaxed))
            .description("A gauge made for what you drive: cars by class, motorcycles, bicycles, boats, jet skis, helicopters and planes. Hidden on foot and in cutscenes."),
        Row::toggle("Key panel", KEYS_ON.load(Relaxed))
            .description("Your keys for the vehicle's functions above the speedometer, each lit while it is on."),
        Row::action("Style")
            .detail(STYLES[STYLE.load(Relaxed) % STYLES.len()].1)
            .description("Standard: a dial for what you drive. Minimal: the numbers and the lamps that are on. Dashboard: speed and revs side by side like a real car, with fuel, engine and nitrous, and an instrument panel in aircraft. Windshield: numbers on the screen without a box."),
        Row::action("Units")
            .detail(if MPH.load(Relaxed) { "mph" } else { "km/h" })
            .description("The speed in km/h or mph. Boats and aircraft show knots too."),
        Row::action("Position")
            .detail(PLACES[PLACE.load(Relaxed) % PLACES.len()].1)
            .description(place_told(PLACES[PLACE.load(Relaxed) % PLACES.len()].0)),
        Row::action("Size")
            .detail(SIZES[SIZE.load(Relaxed) % SIZES.len()].1)
            .description("How big the speedometer and this menu are: small, normal, large or extra large."),
        Row::toggle("Hide in first person", HIDE_FIRST_PERSON.load(Relaxed))
            .description("Hides the speedometer in first person, where the vehicle's own dashboard shows."),
        Row::toggle("Route in HUD", ROUTE_HUD.load(Relaxed))
            .description("The next turn and the distance left above the speedometer, in the route's colour on the map."),
        Row::toggle("Route in world", ROUTE_ROAD.load(Relaxed)).description(if zrox::speedo::arrows_elsewhere() {
            "A pin at the goal. x3GPS lays the arrows on the way to your own mark; on every other route DriveHUD puts big arrows at the next turn or exit."
        } else {
            "Big arrows at the next turn or exit and a pin at the goal, in the route's colour on the map. They come up earlier the faster you drive."
        }),
        Row::toggle("Clean screen", CLEAN.load(Relaxed))
            .description("Hides everything this mod shows, for pictures and videos. Press it again to bring it back. Tab: give it a key."),
        // The host asks for the key and keeps it (it knows the row by its label).
        Row::action("Menu key")
            .description("The key that opens this menu. Enter, then the new key."),
    ];
    for (label, what, _) in FUNCTIONS {
        rows.push(Row::action(label).description(alloc::format!("{what} Tab: change its key.")));
    }
    rows
}

struct SpeedoMenu;

impl MenuHandler for SpeedoMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<Page> {
        Ok(Page::new(MAIN, "Evail's DriveHUD", rows()))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Toggled { page: MAIN, row: ROW_SPEEDO, on } => {
                SPEEDO_ON.store(on, Relaxed);
                g.store().set("speedometer", on)?;
                if !on {
                    zrox::speedo::show(None);
                }
                zrox::log!("speedometer: {}", on_off(on));
            }
            Event::Toggled { page: MAIN, row: ROW_KEYS, on } => {
                KEYS_ON.store(on, Relaxed);
                g.store().set("key_panel", on)?;
                zrox::log!("key panel: {}", on_off(on));
            }
            Event::Selected { page: MAIN, row: ROW_UNITS } => {
                let mph = !MPH.load(Relaxed);
                MPH.store(mph, Relaxed);
                g.store().set("mph", mph)?;
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows());
                }
                zrox::log!("units: {}", if mph { "mph" } else { "km/h" });
            }
            Event::Selected { page: MAIN, row: ROW_STYLE } => {
                let style = (STYLE.load(Relaxed) + 1) % STYLES.len();
                STYLE.store(style, Relaxed);
                g.store().set("style", STYLES[style].0)?;
                send_layout();
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows());
                }
                zrox::log!("style: {}", STYLES[style].1);
            }
            Event::Toggled { page: MAIN, row: ROW_FIRST_PERSON, on } => {
                HIDE_FIRST_PERSON.store(on, Relaxed);
                g.store().set("hide_in_first_person", on)?;
                zrox::log!("hide in first person: {}", on_off(on));
            }
            Event::Toggled { page: MAIN, row: ROW_ROUTE_HUD, on } => {
                ROUTE_HUD.store(on, Relaxed);
                g.store().set("route_in_hud", on)?;
                send_layout();
                zrox::log!("route in HUD: {}", on_off(on));
            }
            Event::Toggled { page: MAIN, row: ROW_ROUTE_ROAD, on } => {
                ROUTE_ROAD.store(on, Relaxed);
                g.store().set("route_on_road", on)?;
                zrox::log!("route in world: {}", on_off(on));
            }
            Event::Toggled { page: MAIN, row: ROW_CLEAN, on } => {
                // No notice: it would be on the picture.
                CLEAN.store(on, Relaxed);
                if on {
                    zrox::speedo::show(None);
                }
                zrox::log!("clean screen: {}", on_off(on));
            }
            Event::Selected { page: MAIN, row: ROW_PLACE } => {
                let place = (PLACE.load(Relaxed) + 1) % PLACES.len();
                PLACE.store(place, Relaxed);
                g.store().set("position", PLACES[place].0)?;
                send_layout();
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows());
                }
                zrox::log!("position: {}", PLACES[place].1);
            }
            Event::Selected { page: MAIN, row: ROW_SIZE } => {
                let size = (SIZE.load(Relaxed) + 1) % SIZES.len();
                SIZE.store(size, Relaxed);
                g.store().set("size", SIZES[size].0)?;
                send_layout();
                if let Some(page) = menu.page_mut() {
                    page.set_rows(rows());
                }
                zrox::log!("size: {}", SIZES[size].1);
            }
            Event::Selected { page: MAIN, row } if row >= FIRST_FUNCTION => {
                let Some(&(label, _, bit)) = FUNCTIONS.get(row - FIRST_FUNCTION) else { return Ok(()) };
                // No notice: the key panel's icon shows what it is now.
                let on = if bit == functions::ENGINE {
                    let me = g.player()?;
                    let v = me.vehicle()?.ok_or(Error::Refused("you're not in a vehicle"))?;
                    let on = !v.is_engine_on()?;
                    v.set_engine_on(on, true, !on)?;
                    on
                } else {
                    functions::toggle(g, bit)?
                };
                zrox::log!("vehicle function: {label}: {}", on_off(on));
            }
            _ => {}
        }
        Ok(())
    }
}
