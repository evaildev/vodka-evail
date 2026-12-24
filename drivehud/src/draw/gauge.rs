//! Evail's speedometer, second version (2026-12-14; styled like the map, only in vehicles, a
//! different dial for each kind of vehicle, with the gear).
//!
//! A gauge for what the player drives, in the minimap's look: a dark see-through plate with
//! round corners and a thin light frame, blended over the frame by its alpha (`overlay::blend`).
//! Cars get a dial scaled to the car's own top speed and coloured by its class, with the gear
//! (D, R, or the number when the game tells it); motorcycles a speed number and a segment bar;
//! bicycles a small plate; boats and jet skis knots, km/h and a compass tape like the game's own;
//! helicopters and planes knots, height above the ground, climb and the compass.
//! Drawn on the processor at the output's size (1440p is the design size), once per change and only
//! where something changed (`layer.rs`).

use std::f32::consts::PI;

use std::sync::Arc;

use super::canvas::Face;

mod layer;
pub mod route;
mod styles;

use layer::{cover, Layer, Pen, Sheet};

/// What the trainer reported (`larp_hle`'s Evail bridge reads it off the shared page), rounded
/// to what the gauge shows, so equal readings draw nothing new.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gauge {
    /// zrox `speedo::Kind` (0 from a trainer before the kinds: a car).
    pub kind: u32,
    pub kmh: u32,
    /// The vehicle's top speed, km/h (0 if unknown).
    pub top_kmh: u32,
    /// Metres above the ground, if known.
    pub height_m: Option<i32>,
    /// Metres above the sea.
    pub altitude_m: i32,
    /// Vertical speed in tenths of m/s.
    pub climb_dm: i32,
    /// Compass bearing, whole degrees.
    pub heading: u16,
    /// -1 reverse, 0 neutral, 1.. the gear, if the game tells it.
    pub gear: Option<i32>,
    /// The engine's speed in rpm, if the game tells it (cars: the rev strip under the dial).
    pub rpm: Option<u32>,
    /// The engine's redline in rpm (0 if unknown).
    pub redline: u32,
    /// zrox `speedo` flag bits.
    pub flags: u32,
    pub name: String,
    /// The vehicle's functions and the player's keys for them, shown above the gauge (empty: none).
    pub keys: Vec<Hint>,
    /// How it is drawn: [`STANDARD`], [`MINIMAL`], [`DASHBOARD`] or [`WINDSHIELD`] (2026-12-18).
    pub style: u32,
    /// The vehicle's functions that are on (the trainer's bits), for the styles' lamps.
    pub functions: u32,
    /// An aircraft's nose above the horizon and its right side below it, whole degrees.
    pub pitch: Option<i16>,
    pub roll: Option<i16>,
    /// The hazard lights are in the lit half of their blink.
    pub blink: bool,
    /// The dashboard's small meters in percent (2026-12-22): the petrol left, how whole the engine
    /// is, the nitrous left; `None` where the vehicle has none. And whether the nitrous is on.
    pub fuel: Option<u8>,
    pub engine: Option<u8>,
    pub nitrous: Option<u8>,
    pub boosting: bool,
    /// The GPS route, above the gauge (None: no route, or not wanted).
    pub route: Option<route::Directions>,
    /// It stands on the left: the key panel and the route keep to its left edge.
    pub left: bool,
}

/// [`Gauge::style`] (zrox `speedo::style`).
pub const STANDARD: u32 = 0;
pub const MINIMAL: u32 = 1;
pub const DASHBOARD: u32 = 2;
pub const WINDSHIELD: u32 = 3;

/// One function in the key panel: its keys (vodka's key names, as `bindings.ini` writes them),
/// its icon (`icon`'s names: lights, highbeam, hazard, windows, trunk, hood, engine, lock, siren,
/// horn, radio, map, turn, gear...), whether it is on (None: not known) and what it does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hint {
    pub keys: Vec<String>,
    pub icon: String,
    pub on: Option<bool>,
    pub label: String,
}

pub const ENGINE_ON: u32 = 1;
pub const REVERSING: u32 = 8;
/// The trainer asks for the key panel (Evail's Vehicle -> Key hints).
pub const KEY_HINTS: u32 = 16;
/// The speed in mph, not km/h (Evail Speedometer's Units row, 2026-12-15).
pub const MPH: u32 = 32;

/// A gauge drawn: RGBA with straight alpha, rows top to bottom.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
    /// What the picture lies on, a texel for each of `pixels`: the map's glass (how much of it),
    /// how much of that is the map's land and not its roads, its light frame, and how much of the
    /// picture's own colour is ink (light on the map's night colours, dark on its day's). The
    /// glass is made when the picture is drawn over the frame (`super::glass`).
    pub glass: Vec<[u8; 4]>,
}

type Col = [f32; 3];

const fn rgb(r: u8, g: u8, b: u8) -> Col {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

// The minimap's look at night (2026-12-15, darker and more see-through,
// like the map): dark smoked glass, light ink on it; keycaps and badges stay light with dark ink.
const PAPER: Col = rgb(255, 255, 255);
const INK: Col = rgb(240, 243, 248);
const INK_SOFT: Col = rgb(214, 219, 228);
/// Ink on the light things (keycaps, badges, the needle's pin).
const DARK: Col = rgb(26, 30, 40);
const RED: Col = rgb(232, 64, 76);
const AMBER: Col = rgb(255, 186, 84);

fn mix(a: Col, b: Col, t: f32) -> Col {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// The gauge's family and its two accent colours (start and end of its fill).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Car,
    Motorcycle,
    Bicycle,
    Boat,
    Aircraft,
}

fn style(kind: u32) -> (Family, &'static str, Col, Col) {
    match kind {
        2 => (Family::Car, "SUPERCAR", rgb(255, 60, 150), rgb(255, 172, 72)),
        3 => (Family::Car, "SPORTS CAR", rgb(255, 72, 72), rgb(255, 204, 92)),
        4 => (Family::Car, "MUSCLE CAR", rgb(255, 128, 40), rgb(255, 222, 104)),
        5 => (Family::Car, "SUV", rgb(70, 186, 255), rgb(140, 255, 220)),
        6 => (Family::Car, "OFF-ROAD", rgb(128, 214, 70), rgb(236, 236, 112)),
        7 => (Family::Car, "COMPACT", rgb(90, 226, 255), rgb(196, 146, 255)),
        8 => (Family::Car, "COMMERCIAL", rgb(255, 184, 48), rgb(255, 236, 150)),
        9 => (Family::Car, "EMERGENCY", rgb(64, 126, 255), rgb(255, 64, 96)),
        10 => (Family::Car, "MILITARY", rgb(150, 172, 92), rgb(222, 212, 152)),
        11 => (Family::Motorcycle, "MOTORCYCLE", rgb(255, 92, 60), rgb(255, 212, 82)),
        12 => (Family::Bicycle, "BICYCLE", rgb(116, 228, 140), rgb(222, 255, 172)),
        13 => (Family::Boat, "BOAT", rgb(40, 198, 230), rgb(140, 255, 222)),
        14 => (Family::Boat, "JET SKI", rgb(40, 198, 230), rgb(196, 140, 255)),
        15 => (Family::Aircraft, "HELICOPTER", rgb(100, 170, 255), rgb(212, 236, 255)),
        16 => (Family::Aircraft, "PLANE", rgb(100, 170, 255), rgb(255, 214, 140)),
        _ => (Family::Car, "CAR", rgb(84, 140, 255), rgb(112, 228, 255)),
    }
}

/// The gap between the key panel and the gauge under it (at 1440p). On 2026-12-15 in the morning
/// the panel was lifted 510 px, clear of the game's corner card;
/// later the same day that was found far too high, so it sits just above the gauge again. While the game's vehicle card is open
/// (Left held) the whole picture is hidden (gameinput `evail.rs`).
const PANEL_GAP: f32 = 10.0;
/// The widest key panel: the standard gauge's width (at 1440p).
const PANEL_W: f32 = 300.0;

/// Draws the gauge for `g` at an output `out_h` pixels high, with its key panel above it when it
/// has keys (`PANEL_GAP` between them, see-through).
pub fn render(g: &Gauge, out_h: u32) -> Option<Rgba> {
    let picture = Painter::default().draw(g, out_h)?;
    Arc::into_inner(picture)
}

/// A part of the gauge's picture, and where its upper left corner is.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    part: Part,
    at: (i32, i32),
    size: (i32, i32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Gauge,
    Keys,
    Route,
}

/// A picture given away, kept to be drawn on again once nobody looks at it.
struct Given {
    picture: Arc<Rgba>,
    places: Vec<Place>,
    /// When it was brought up to date.
    at: u64,
}

/// How many pictures are kept: the one that shows, one being read, one to draw on.
const GIVEN_MOST: usize = 3;

/// Draws the gauge for one reading after another, each time only what is not as it was
/// ([`layer`]).
#[derive(Default)]
pub struct Painter {
    gauge: Sheet,
    keys: Sheet,
    route: Sheet,
    /// The key panel's keys, width and scale (the gauge changes many times a second, the keys only
    /// with the vehicle).
    panel: Option<(Vec<Hint>, u32, u32)>,
    /// Counts the pictures.
    now: u64,
    given: Vec<Given>,
}

impl Painter {
    /// [`render`], from the last picture on.
    pub fn draw(&mut self, g: &Gauge, out_h: u32) -> Option<Arc<Rgba>> {
        let k = (out_h as f32 / 1440.0).clamp(0.5, 3.0);
        self.now += 1;
        let now = self.now;
        self.gauge.redraw(now, |on| styles::draw(g, k, on).or_else(|| draw_gauge(g, k, on)))?;
        let (gw, gh) = self.gauge.size();
        // As wide as the gauge, though no wider than the standard one.
        let wide = (gw as u32).min((PANEL_W * k).round() as u32);
        // From the gauge up, each above the last with the gap between them; a narrower one goes to
        // the right (to the left from the lower left corner), or with `side` 0.5 in the middle.
        let edge = if g.left { 0.0 } else { 1.0 };
        let gap = (PANEL_GAP * k).round() as i32;
        let mut places = vec![Place { part: Part::Gauge, at: (0, 0), size: (gw, gh) }];
        let mut above = |part: Part, size: (i32, i32), side: f32| {
            let top = places.last().map_or(0, |p| p.at.1);
            places.push(Place { part, at: (((gw - size.0) as f32 * side).round() as i32, top - gap - size.1), size });
        };
        if !g.keys.is_empty() {
            let same = self.panel.as_ref().is_some_and(|(keys, w, at)| *keys == g.keys && *w == wide && *at == k.to_bits());
            if !same {
                self.panel = None;
                self.keys.redraw(now, |on| draw_keys(&g.keys, wide, k, on))?;
                self.panel = Some((g.keys.clone(), wide, k.to_bits()));
            }
            above(Part::Keys, self.keys.size(), edge);
        }
        if let Some(d) = &g.route {
            let windshield = g.style == WINDSHIELD;
            // Without a plate it stands over the speed, in the middle.
            let (w, side) = if windshield { (gw as u32, 0.5) } else { (wide, edge) };
            self.route.redraw(now, |on| route::strip(d, w, k, windshield, on))?;
            above(Part::Route, self.route.size(), side);
        }
        let top = places.last().map_or(0, |p| p.at.1);
        for p in &mut places {
            p.at.1 -= top;
        }
        Some(self.give(places, (gw, gh - top)))
    }

    /// The picture with the parts at `places`: one given before, brought up to date, if nobody
    /// has it any more.
    fn give(&mut self, places: Vec<Place>, (w, h): (i32, i32)) -> Arc<Rgba> {
        let free = self.given.iter_mut().position(|o| Arc::get_mut(&mut o.picture).is_some());
        let mut old = free.map(|i| self.given.swap_remove(i));
        let kept = old.as_mut().filter(|o| o.places == places).and_then(|o| Some((Arc::get_mut(&mut o.picture)?, o.at)));
        let picture = if let Some((picture, at)) = kept {
            self.copy(&places, picture, Some(at));
            old.map(|o| o.picture)
        } else {
            None
        };
        let picture = picture.unwrap_or_else(|| {
            let n = (w * h) as usize;
            let mut fresh = Rgba { width: w as u32, height: h as u32, pixels: vec![[0; 4]; n], glass: vec![[0; 4]; n] };
            self.copy(&places, &mut fresh, None);
            Arc::new(fresh)
        });
        if self.given.len() >= GIVEN_MOST {
            self.given.remove(0);
        }
        self.given.push(Given { picture: picture.clone(), places, at: self.now });
        picture
    }

    fn copy(&self, places: &[Place], to: &mut Rgba, since: Option<u64>) {
        for p in places {
            let sheet = match p.part {
                Part::Gauge => &self.gauge,
                Part::Keys => &self.keys,
                Part::Route => &self.route,
            };
            sheet.copy_to(to, p.at, since);
        }
    }
}

/// A key's name as a keycap shows it.
fn cap_text(key: &str) -> &str {
    match key {
        "Mouse1" => "LMB",
        "Mouse2" => "RMB",
        "Mouse3" => "MMB",
        "Mouse4" => "M4",
        "Mouse5" => "M5",
        "CapsLock" => "Caps",
        "Backspace" => "Bksp",
        "LShift" | "RShift" => "Shift",
        "LCtrl" | "RCtrl" => "Ctrl",
        "LAlt" | "RAlt" => "Alt",
        other => other,
    }
}

/// The panel of keys, `w` wide: for each function its icon in a round badge (lit in its colour
/// while it is on, grey while off) and its keycap(s), in rows from the right like the gauge's
/// corner.
fn draw_keys(keys: &[Hint], w: u32, k: f32, on: &mut Sheet) -> Option<Layer> {
    let wf = w as f32;
    let cap_face = Face::ui(12.5 * k, true);
    let (badge_r, cap_h, cap_min) = (14.0 * k, 22.0 * k, 24.0 * k);
    let (pad_x, pad_y, row_h, gap) = (12.0 * k, 7.0 * k, 36.0 * k, 12.0 * k);
    // Measure: each cell's keycaps, then the rows they fall in.
    let caps: Vec<Vec<f32>> = keys
        .iter()
        .map(|h| {
            h.keys
                .iter()
                .map(|key| match key.as_str() {
                    "Left" | "Right" | "Up" | "Down" => cap_min,
                    other => (Pen.size(cap_text(other), cap_face).0 as f32 + 11.0 * k).max(cap_min),
                })
                .collect()
        })
        .collect();
    let cell_w = |c: &Vec<f32>| badge_r * 2.0 + 5.0 * k + c.iter().sum::<f32>() + 3.0 * k * c.len().saturating_sub(1) as f32;
    let room = wf - pad_x * 2.0;
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0.0;
    for (i, c) in caps.iter().enumerate() {
        let cw = cell_w(c);
        let row = rows.last_mut()?;
        if !row.is_empty() && used + gap + cw > room {
            rows.push(vec![i]);
            used = cw;
        } else {
            used += if row.is_empty() { cw } else { gap + cw };
            row.push(i);
        }
    }
    let h = (pad_y * 2.0 + row_h * rows.len() as f32).round() as u32;
    let (mut l, mut pen) = (on.layer(w, h), Pen);
    let hf = h as f32;
    let plate = (0.0, 0.0, wf, hf);
    l.plate(plate, k, 0.0);
    for (r, row) in rows.iter().enumerate() {
        let mid = pad_y + row_h * r as f32 + row_h / 2.0;
        let total: f32 = row.iter().map(|&i| cell_w(&caps[i])).sum::<f32>() + gap * row.len().saturating_sub(1) as f32;
        let mut x = wf - pad_x - total;
        for &i in row {
            let hint = &keys[i];
            // The badge: lit in the function's colour while on.
            // Off: dim glass with a faint light icon, so the lit ones stand out.
            let off = rgb(60, 66, 80);
            let (fill, alpha, ring, ink) = match hint.on {
                Some(true) => (lit(&hint.icon), 1.0, (DARK, 0.85), DARK),
                Some(false) => (off, 0.7, (INK, 0.3), mix(off, INK, 0.6)),
                None => (PAPER, 0.95, (DARK, 0.85), DARK),
            };
            let bc = (x + badge_r, mid);
            l.circle(bc, badge_r, fill, alpha);
            l.arc(bc, badge_r - 0.8 * k, 1.6 * k, 0.0, 360.0, ring.1, |_| ring.0);
            icon(&mut l, &hint.icon, bc, 17.0 * k, ink);
            x += badge_r * 2.0 + 5.0 * k;
            for (key, cw) in hint.keys.iter().zip(&caps[i]) {
                let rect = (x, mid - cap_h / 2.0, x + cw, mid + cap_h / 2.0);
                l.round_rect((rect.0, rect.1 + 2.0 * k, rect.2, rect.3 + 2.0 * k), 6.0 * k, None, |_| (DARK, 0.5));
                l.round_rect(rect, 6.0 * k, None, |_| (PAPER, 0.92));
                l.round_rect(rect, 6.0 * k, Some(1.5 * k), |_| (DARK, 0.85));
                let kx = x + cw / 2.0;
                let arrow = match key.as_str() {
                    "Left" => Some(180.0f32),
                    "Right" => Some(0.0),
                    "Up" => Some(270.0),
                    "Down" => Some(90.0),
                    _ => None,
                };
                match arrow {
                    Some(deg) => {
                        let (c, s) = (deg.to_radians().cos(), deg.to_radians().sin());
                        let at = |f: f32, side: f32| (kx + c * f * k - s * side * k, mid + s * f * k + c * side * k);
                        l.poly(&[at(5.5, 0.0), at(-4.0, 5.5), at(-4.0, -5.5)], DARK, 1.0);
                    }
                    None => {
                        pen.text(&mut l, cap_text(key), cap_face, kx, mid, 0.5, DARK, 1.0);
                    }
                }
                x += cw + 3.0 * k;
            }
            x += gap - 3.0 * k;
        }
    }
    Some(l)
}

/// A function's colour while it is on.
fn lit(icon: &str) -> Col {
    match icon {
        "highbeam" => rgb(120, 176, 255),
        "hazard" | "siren" => rgb(255, 120, 110),
        "indicator_left" | "indicator_right" => rgb(110, 220, 140),
        "lock" => rgb(255, 196, 90),
        _ => rgb(255, 220, 110),
    }
}

/// The function icons of the key panel, in the minimap's look: ink line drawings `s` across,
/// centred on `(cx, cy)`. Unknown names draw a dot.
fn icon(l: &mut Layer, name: &str, (cx, cy): (f32, f32), s: f32, ink: Col) {
    let r = s / 2.0;
    let p = |x: f32, y: f32| (cx + x * r, cy + y * r);
    let w = (s * 0.095).max(1.2);
    let line = |l: &mut Layer, a: (f32, f32), b: (f32, f32)| l.line(p(a.0, a.1), p(b.0, b.1), w, ink, 1.0);
    match name {
        // A lamp (a D, flat side left) with its beams to the left: tilted down for the lights,
        // straight for the high beams.
        "lights" | "highbeam" => {
            let (lx, ly) = p(0.05, 0.0);
            l.line(p(0.05, -0.6), p(0.05, 0.6), w, ink, 1.0);
            l.arc((lx, ly), 0.6 * r, w, 270.0, 180.0, 1.0, |_| ink);
            let drop = if name == "lights" { 0.28 } else { 0.0 };
            for y in [-0.45, 0.0, 0.45] {
                line(l, (-0.2, y), (-0.85, y + drop));
            }
        }
        // Two triangles, one inside the other.
        "hazard" => {
            let tri = |l: &mut Layer, k: f32| {
                let (a, b, c) = ((0.0, -0.85 * k), (0.92 * k, 0.72 * k), (-0.92 * k, 0.72 * k));
                line(l, a, b);
                line(l, b, c);
                line(l, c, a);
            };
            tri(l, 1.0);
            tri(l, 0.45);
        }
        // An arrow each way.
        "indicator_left" | "indicator_right" => {
            let d = if name == "indicator_left" { -1.0 } else { 1.0 };
            l.poly(&[p(0.85 * d, 0.0), p(0.05 * d, -0.75), p(0.05 * d, 0.75)], ink, 1.0);
            l.poly(&[p(0.1 * d, -0.3), p(-0.8 * d, -0.3), p(-0.8 * d, 0.3), p(0.1 * d, 0.3)], ink, 1.0);
        }
        // A side window with an arrow down in it.
        "windows" => {
            let (a, b, c, d) = ((-0.85, 0.7), (-0.85, -0.1), (-0.1, -0.75), (0.85, -0.75));
            line(l, a, b);
            line(l, b, c);
            line(l, c, d);
            line(l, d, (0.85, 0.7));
            line(l, (0.85, 0.7), a);
            line(l, (0.1, -0.35), (0.1, 0.35));
            l.poly(&[p(-0.2, 0.2), p(0.4, 0.2), p(0.1, 0.55)], ink, 1.0);
        }
        // A car seen from the side, the trunk's lid (or the hood) lifted.
        "trunk" | "hood" => {
            let m = if name == "trunk" { 1.0 } else { -1.0 };
            line(l, (-0.95, 0.35), (0.95, 0.35));
            line(l, (-0.95 * m, 0.35), (-0.95 * m, 0.0));
            line(l, (-0.95 * m, 0.0), (-0.45 * m, 0.0));
            line(l, (-0.45 * m, 0.0), (-0.2 * m, -0.4));
            line(l, (-0.2 * m, -0.4), (0.35 * m, -0.4));
            line(l, (0.35 * m, -0.4), (0.55 * m, 0.0));
            line(l, (0.95 * m, 0.35), (0.95 * m, 0.1));
            line(l, (0.55 * m, 0.0), (0.9 * m, -0.6));
            for x in [-0.55, 0.55] {
                l.circle(p(x, 0.42), 0.2 * r, ink, 1.0);
            }
        }
        // The power sign.
        "engine" => {
            let (ox, oy) = p(0.0, 0.08);
            l.arc((ox, oy), 0.7 * r, w, 300.0, 300.0, 1.0, |_| ink);
            line(l, (0.0, -0.9), (0.0, -0.05));
        }
        // A petrol pump with its hose.
        "fuel" => {
            l.round_rect((cx - 0.8 * r, cy - 0.85 * r, cx + 0.25 * r, cy + 0.85 * r), 0.18 * r, Some(w), |_| (ink, 1.0));
            l.poly(&[p(-0.52, -0.55), p(-0.03, -0.55), p(-0.03, -0.1), p(-0.52, -0.1)], ink, 1.0);
            line(l, (-0.95, 0.85), (0.4, 0.85));
            line(l, (0.25, 0.1), (0.5, 0.1));
            line(l, (0.5, 0.1), (0.5, 0.5));
            line(l, (0.5, 0.5), (0.85, 0.5));
            line(l, (0.85, 0.5), (0.85, -0.3));
            line(l, (0.85, -0.3), (0.5, -0.7));
        }
        // An engine block, as on a car's warning lamp.
        "motor" => {
            line(l, (-0.3, -0.72), (0.35, -0.72));
            line(l, (0.02, -0.72), (0.02, -0.42));
            let block = [(-0.45, -0.42), (0.35, -0.42), (0.58, -0.15), (0.58, 0.0), (0.78, 0.0), (0.78, -0.25), (0.98, -0.25), (0.98, 0.6), (0.78, 0.6), (0.78, 0.35), (0.58, 0.35), (0.58, 0.68), (-0.15, 0.68), (-0.45, 0.38)];
            for i in 0..block.len() {
                line(l, block[i], block[(i + 1) % block.len()]);
            }
            line(l, (-0.45, 0.05), (-0.92, 0.05));
            line(l, (-0.92, -0.32), (-0.92, 0.42));
        }
        // A gas bottle with its valve.
        "nitrous" => {
            line(l, (-0.38, -0.9), (0.38, -0.9));
            line(l, (0.0, -0.9), (0.0, -0.55));
            l.round_rect((cx - 0.5 * r, cy - 0.55 * r, cx + 0.5 * r, cy + 0.95 * r), 0.42 * r, Some(w), |_| (ink, 1.0));
            l.poly(&[p(-0.5, 0.0), p(0.5, 0.0), p(0.5, 0.45), p(-0.5, 0.45)], ink, 1.0);
        }
        // A padlock.
        "lock" => {
            l.round_rect((cx - 0.7 * r, cy - 0.1 * r, cx + 0.7 * r, cy + 0.85 * r), 0.15 * r, None, |_| (ink, 1.0));
            let (ox, oy) = p(0.0, -0.3);
            l.arc((ox, oy), 0.42 * r, w, 180.0, 180.0, 1.0, |_| ink);
            line(l, (-0.42, -0.3), (-0.42, -0.1));
            line(l, (0.42, -0.3), (0.42, -0.1));
        }
        // A beacon on its base, rays round it.
        "siren" => {
            let (ox, oy) = p(0.0, 0.35);
            l.arc((ox, oy), 0.48 * r, w, 180.0, 180.0, 1.0, |_| ink);
            line(l, (-0.75, 0.6), (0.75, 0.6));
            line(l, (-0.48, 0.35), (-0.48, 0.6));
            line(l, (0.48, 0.35), (0.48, 0.6));
            line(l, (0.0, -0.45), (0.0, -0.85));
            line(l, (-0.65, -0.3), (-0.9, -0.55));
            line(l, (0.65, -0.3), (0.9, -0.55));
        }
        // A horn: a mouthpiece and its bell.
        "horn" => {
            l.poly(&[p(-0.85, -0.18), p(-0.2, -0.18), p(-0.2, 0.18), p(-0.85, 0.18)], ink, 1.0);
            l.poly(&[p(-0.25, -0.18), p(0.6, -0.65), p(0.6, 0.65), p(-0.25, 0.18)], ink, 1.0);
            line(l, (0.78, -0.35), (0.92, -0.5));
            line(l, (0.82, 0.0), (0.98, 0.0));
            line(l, (0.78, 0.35), (0.92, 0.5));
        }
        // A note.
        "radio" => {
            l.circle(p(-0.3, 0.5), 0.3 * r, ink, 1.0);
            line(l, (-0.02, 0.5), (-0.02, -0.75));
            l.poly(&[p(-0.02, -0.8), p(0.6, -0.55), p(0.6, -0.25), p(-0.02, -0.5)], ink, 1.0);
        }
        // A map folded in three.
        "map" => {
            let pts = [(-0.9, -0.6), (-0.3, -0.85), (0.3, -0.6), (0.9, -0.85), (0.9, 0.6), (0.3, 0.85), (-0.3, 0.6), (-0.9, 0.85)];
            for i in 0..pts.len() {
                line(l, pts[i], pts[(i + 1) % pts.len()]);
            }
            line(l, (-0.3, -0.85), (-0.3, 0.6));
            line(l, (0.3, -0.6), (0.3, 0.85));
        }
        // Turning (yaw): a curved arrow each way.
        "turn" => {
            let (ox, oy) = p(0.0, 0.35);
            l.arc((ox, oy), 0.75 * r, w, 200.0, 140.0, 1.0, |_| ink);
            l.poly(&[p(-0.98, 0.1), p(-0.45, 0.02), p(-0.82, 0.48)], ink, 1.0);
            l.poly(&[p(0.98, 0.1), p(0.45, 0.02), p(0.82, 0.48)], ink, 1.0);
        }
        // Landing gear: a wheel on its leg.
        "gear" => {
            line(l, (0.0, -0.9), (0.0, 0.1));
            line(l, (-0.4, -0.9), (0.4, -0.9));
            l.arc(p(0.0, 0.42), 0.42 * r, w, 0.0, 360.0, 1.0, |_| ink);
            l.circle(p(0.0, 0.42), 0.13 * r, ink, 1.0);
        }
        _ => l.circle((cx, cy), 0.2 * r, ink, 1.0),
    }
}

/// The gauge alone, `k` times its 1440p size.
fn draw_gauge(g: &Gauge, k: f32, on: &mut Sheet) -> Option<Layer> {
    let (family, tag, a, b) = style(g.kind);
    let (dw, dh) = match family {
        // With the revs (2026-12-14 evening) a strip and its thousands under the dial.
        Family::Car if revs_known(g) => (300.0, 244.0),
        Family::Car => (300.0, 202.0),
        Family::Motorcycle => (290.0, 136.0),
        Family::Bicycle => (214.0, 104.0),
        Family::Boat => (300.0, 172.0),
        Family::Aircraft => (340.0, 176.0),
    };
    let (w, h) = ((dw * k).round() as u32, (dh * k).round() as u32);
    let (mut l, mut pen) = (on.layer(w, h), Pen);
    let (wf, hf) = (w as f32, h as f32);

    // The plate: the minimap's glass and its light frame.
    let plate = (0.0, 0.0, wf, hf);
    l.plate(plate, k, 0.0);

    // The header: the vehicle's name on the left, its kind on the right.
    let tag_face = Face::ui(12.0 * k, true);
    let tag_text = pen.fitted(tag, tag_face, wf * 0.42);
    let tag_w = pen.text(&mut l, &tag_text, tag_face, wf - 15.0 * k, 18.0 * k, 1.0, deep(a), 1.0);
    let name_face = Face::ui(15.0 * k, true);
    let name = pen.fitted(&g.name.to_uppercase(), name_face, (wf - 42.0 * k - tag_w).max(20.0 * k));
    pen.text(&mut l, &name, name_face, 15.0 * k, 18.0 * k, 0.0, INK, 1.0);

    match family {
        Family::Car => car(&mut l, &mut pen, g, k, a, b),
        Family::Motorcycle => motorcycle(&mut l, &mut pen, g, k, a, b),
        Family::Bicycle => bicycle(&mut l, &mut pen, g, k, a, b),
        Family::Boat => boat(&mut l, &mut pen, g, k, a, b),
        Family::Aircraft => aircraft(&mut l, &mut pen, g, k, b),
    }
    Some(l)
}

/// An accent light enough to read on the dark plate.
fn deep(c: Col) -> Col {
    mix(c, INK, 0.3)
}

/// `kmh` in the unit the gauge shows: mph when the trainer asks for it, else km/h.
fn in_unit(g: &Gauge, kmh: u32) -> u32 {
    if g.flags & MPH != 0 { (kmh as f32 / 1.609_344).round() as u32 } else { kmh }
}

/// The name of the unit the gauge shows.
fn unit(g: &Gauge) -> &'static str {
    if g.flags & MPH != 0 { "mph" } else { "km/h" }
}

/// A dial's fallback top or least top speed in km/h, in the unit the gauge shows.
fn unit_f(g: &Gauge, kmh: f32) -> f32 {
    if g.flags & MPH != 0 { kmh / 1.609_344 } else { kmh }
}

/// The dial's top and its step between marked speeds, from the vehicle's top speed.
fn scale_of(top_kmh: u32, fallback: f32, least: f32) -> (f32, f32) {
    let top = if top_kmh > 0 { top_kmh as f32 * 1.12 } else { fallback }.max(least);
    let step = [10.0, 20.0, 25.0, 40.0, 50.0, 60.0, 80.0, 100.0, 200.0]
        .into_iter()
        .find(|s| (top / s).ceil() <= 9.0)
        .unwrap_or(200.0);
    ((top / step).ceil() * step, step)
}

/// The gear shown: OFF with the engine off and standing, R backing up, the game's gear when it
/// gives one, else D.
fn gear_text(g: &Gauge) -> (String, bool) {
    if g.kmh == 0 && g.flags & ENGINE_ON == 0 {
        return ("OFF".into(), false);
    }
    if g.flags & REVERSING != 0 || g.gear == Some(-1) {
        return ("R".into(), true);
    }
    match g.gear {
        Some(0) => ("N".into(), false),
        Some(n) if n > 0 => (n.to_string(), false),
        _ => ("D".into(), false),
    }
}

/// Whether the gauge has the engine's speed and redline to draw the rev strip from.
fn revs_known(g: &Gauge) -> bool {
    g.rpm.is_some() && g.redline >= 1000
}

/// The rev strip under a car's dial (2026-12-14 evening): slanted
/// segments lit to the engine's speed, like the motorcycle's speed bar; the last
/// stretch before the redline amber and from the redline on red (tinted red standing still too),
/// the thousands under it.
fn revs(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, a: Col, b: Col, y0: f32) {
    let Some(rpm) = g.rpm.filter(|_| revs_known(g)) else { return };
    let w = l.w as f32;
    let redline = g.redline as f32;
    let top = (redline * 1.12 / 1000.0).ceil() * 1000.0;
    let (x0, x1, y1) = (18.0 * k, w - 18.0 * k, y0 + 11.0 * k);
    let (n, gap, skew) = (32, 2.5 * k, 4.0 * k);
    let sw = (x1 - x0 - skew - gap * (n - 1) as f32) / n as f32;
    let lit = (rpm as f32 / top).clamp(0.0, 1.0) * n as f32;
    let red_from = redline / top;
    let amber_from = red_from - 0.14;
    for i in 0..n {
        let x = x0 + i as f32 * (sw + gap);
        let pts = [(x + skew, y0), (x + sw + skew, y0), (x + sw, y1), (x, y1)];
        let f = (i as f32 + 0.5) / n as f32;
        let on = (lit - i as f32).clamp(0.0, 1.0);
        if f >= red_from {
            l.poly(&pts, RED, 0.28 * (1.0 - on));
        } else {
            l.poly(&pts, INK, 0.13 * (1.0 - on));
        }
        if on > 0.0 {
            let c = if f >= red_from {
                RED
            } else if f >= amber_from {
                AMBER
            } else {
                mix(a, b, f / amber_from)
            };
            l.poly(&pts, c, on);
        }
    }
    let face = Face::ui(10.5 * k, true);
    for t in 0..=(top / 1000.0) as u32 {
        let v = t as f32 * 1000.0;
        let x = x0 + skew / 2.0 + (x1 - x0 - skew) * v / top;
        let col = if v >= redline { deep(RED) } else { INK_SOFT };
        pen.text(l, &t.to_string(), face, x, y1 + 10.0 * k, 0.5, col, 0.9);
    }
}

/// An icon like the minimap's: a pastel rounded square outlined in ink.
fn badge(l: &mut Layer, (cx, cy): (f32, f32), (bw, bh): (f32, f32), k: f32, fill: Col) {
    let r = (cx - bw / 2.0, cy - bh / 2.0, cx + bw / 2.0, cy + bh / 2.0);
    l.round_rect(r, 8.0 * k, None, |_| (mix(fill, PAPER, 0.35), 0.96));
    l.round_rect(r, 8.0 * k, Some(1.8 * k), |_| (DARK, 0.9));
}

/// The map's corners and the width of its frame at 1440p (measured 2026-12-16).
const MAP_CORNER: f32 = 21.3;
const MAP_FRAME: f32 = 2.0;
fn gear_box(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, at: (f32, f32), size: (f32, f32), b: Col) {
    let (text, reverse) = gear_text(g);
    badge(l, at, size, k, if reverse { RED } else { b });
    let face = Face::ui(if text.len() > 1 { 15.0 } else { 21.0 } * k, true);
    pen.text(l, &text, face, at.0, at.1, 0.5, DARK, if text == "OFF" { 0.6 } else { 1.0 });
}

fn car(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, a: Col, b: Col) {
    let w = l.w as f32;
    let (cx, cy) = (w / 2.0, 118.0 * k);
    let (r, thick) = (78.0 * k, 9.0 * k);
    let (speed, top) = (in_unit(g, g.kmh), in_unit(g, g.top_kmh));
    let (max, step) = scale_of(top, unit_f(g, 240.0), unit_f(g, 60.0));
    let frac = (speed as f32 / max).clamp(0.0, 1.0);
    const FROM: f32 = 135.0;
    const SPAN: f32 = 270.0;
    // The track and the fill along it.
    l.ring((cx, cy), r, thick, FROM, SPAN, 1.0);
    l.arc((cx, cy), r, thick, FROM, SPAN * frac, 1.0, |t| mix(a, b, t * frac));
    // Marks: every step, a short one halfway; passed ones in the fill's colour.
    let marks = (max / step).round() as i32;
    let label_face = Face::ui(11.5 * k, true);
    for i in 0..=marks * 2 {
        let v = i as f32 * step / 2.0;
        let at = (FROM + SPAN * v / max).to_radians();
        let major = i % 2 == 0;
        let (outer, len) = (r - thick / 2.0 - 3.0 * k, if major { 7.0 } else { 4.0 } * k);
        let (c, s) = (at.cos(), at.sin());
        let lit = v <= speed as f32 && speed > 0;
        let col = if lit { deep(mix(a, b, v / max)) } else { INK };
        let alpha = if major { 0.7 } else { 0.38 };
        l.line((cx + c * outer, cy + s * outer), (cx + c * (outer - len), cy + s * (outer - len)), if major { 2.0 } else { 1.3 } * k, col, alpha);
        if major {
            let lr = r - 22.0 * k;
            pen.text(l, &format!("{}", v as u32), label_face, cx + c * lr, cy + s * lr, 0.5, INK_SOFT, 0.9);
        }
    }
    // The tip of the fill: a map pin, white in an ink ring.
    let tip = (FROM + SPAN * frac).to_radians();
    let tp = (cx + tip.cos() * r, cy + tip.sin() * r);
    l.circle(tp, 7.5 * k, DARK, 0.92);
    l.circle(tp, 5.2 * k, PAPER, 1.0);
    // The speed in the middle, the gear in the gap below.
    pen.text(l, &speed.to_string(), Face::ui(44.0 * k, true), cx, 110.0 * k, 0.5, INK, 1.0);
    pen.text(l, unit(g), Face::ui(14.0 * k, true), cx, 140.0 * k, 0.5, INK_SOFT, 1.0);
    gear_box(l, pen, g, k, (cx, 178.0 * k), (36.0 * k, 28.0 * k), b);
    revs(l, pen, g, k, a, b, 206.0 * k);
}

fn motorcycle(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, a: Col, b: Col) {
    let w = l.w as f32;
    let (speed, top) = (in_unit(g, g.kmh), in_unit(g, g.top_kmh));
    let (max, _) = scale_of(top, unit_f(g, 200.0), unit_f(g, 40.0));
    let nw = pen.text(l, &speed.to_string(), Face::ui(54.0 * k, true), 16.0 * k, 66.0 * k, 0.0, INK, 1.0);
    pen.text(l, unit(g), Face::ui(14.0 * k, true), 16.0 * k + nw + 7.0 * k, 80.0 * k, 0.0, INK_SOFT, 1.0);
    gear_box(l, pen, g, k, (w - 16.0 * k - 19.0 * k, 66.0 * k), (38.0 * k, 40.0 * k), b);
    // The segment bar.
    let (x0, x1, y0, y1) = (16.0 * k, w - 16.0 * k, 102.0 * k, 118.0 * k);
    let (n, gap, skew) = (24, 3.0 * k, 5.0 * k);
    let sw = (x1 - x0 - skew - gap * (n - 1) as f32) / n as f32;
    let lit = (speed as f32 / max).clamp(0.0, 1.0) * n as f32;
    for i in 0..n {
        let x = x0 + i as f32 * (sw + gap);
        let pts = [(x + skew, y0), (x + sw + skew, y0), (x + sw, y1), (x, y1)];
        let on = (lit - i as f32).clamp(0.0, 1.0);
        l.poly(&pts, INK, 0.13 * (1.0 - on));
        if on > 0.0 {
            l.poly(&pts, mix(a, b, i as f32 / (n - 1) as f32), on);
        }
    }
}

fn bicycle(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, a: Col, b: Col) {
    let w = l.w as f32;
    let (speed, top) = (in_unit(g, g.kmh), in_unit(g, g.top_kmh));
    let (max, _) = scale_of(top, unit_f(g, 45.0), unit_f(g, 30.0));
    let nw = pen.text(l, &speed.to_string(), Face::ui(44.0 * k, true), 16.0 * k, 58.0 * k, 0.0, INK, 1.0);
    pen.text(l, unit(g), Face::ui(13.0 * k, true), 16.0 * k + nw + 6.0 * k, 70.0 * k, 0.0, INK_SOFT, 1.0);
    bar(l, (16.0 * k, w - 16.0 * k), 84.0 * k, 6.0 * k, speed as f32 / max, a, b);
}

/// A thin rounded bar filled to `frac`.
fn bar(l: &mut Layer, (x0, x1): (f32, f32), y: f32, th: f32, frac: f32, a: Col, b: Col) {
    let frac = frac.clamp(0.0, 1.0);
    l.round_rect((x0, y, x1, y + th), th / 2.0, None, |_| (INK, 0.13));
    if frac > 0.0 {
        let xe = x0 + (x1 - x0) * frac;
        let span = x1 - x0;
        let mark = layer::mark_of(60, &[x0, x1, y, th, xe, a[0], a[1], a[2], b[0], b[1], b[2]]);
        l.each((x0, y, xe.max(x0 + th), y + th), mark, |fx, fy| {
            let (cy, r) = (y + th / 2.0, th / 2.0);
            let qx = if fx < x0 + r { x0 + r - fx } else if fx > xe - r { fx - (xe - r) } else { 0.0 };
            let d = (qx * qx + (fy - cy).powi(2)).sqrt() - r;
            let cv = cover(d);
            (cv > 0.0).then(|| (mix(a, b, (fx - x0) / span), cv))
        });
    }
}

/// The compass tape across `x0..x1` like the game's own at the top of the screen: 120 degrees
/// round the heading, marks every 5, the points' letters, a caret at the heading.
fn compass(l: &mut Layer, pen: &mut Pen, k: f32, (x0, x1): (f32, f32), mid: f32, heading: f32, accent: Col) {
    let cx = (x0 + x1) / 2.0;
    let half = 60.0;
    let per_deg = (x1 - x0) / (2.0 * half);
    let fade = |x: f32| ((x - x0).min(x1 - x) / (26.0 * k)).clamp(0.0, 1.0);
    let base = mid + 8.0 * k;
    let rows = (1.4 * k).round().max(1.0) as i32;
    let line = (x0.floor() as i32, base.floor() as i32, x1.ceil() as i32, base.floor() as i32 + rows);
    l.tiles(line, layer::mark_of(61, &[x0, x1, base, k]), |_, _| Some(0), |l, (x0, y0, x1, y1)| {
        for y in y0..y1 {
            for x in x0..x1 {
                l.put(x, y, INK, 0.45 * fade(x as f32 + 0.5));
            }
        }
    });
    let first = ((heading - half) / 5.0).floor() as i32;
    let last = ((heading + half) / 5.0).ceil() as i32;
    let letters = [(0, "N"), (45, "NE"), (90, "E"), (135, "SE"), (180, "S"), (225, "SW"), (270, "W"), (315, "NW")];
    for i in first..=last {
        let d = i * 5;
        let x = cx + (d as f32 - heading) * per_deg;
        let f = fade(x);
        if f <= 0.0 {
            continue;
        }
        let deg = d.rem_euclid(360);
        let tall = deg % 15 == 0;
        l.line((x, base), (x, base - if tall { 6.0 } else { 3.0 } * k), 1.3 * k, INK, if tall { 0.7 } else { 0.4 } * f);
        if let Some((_, s)) = letters.iter().find(|(at, _)| *at == deg) {
            let cardinal = s.chars().count() == 1;
            let face = Face::ui(if cardinal { 14.0 } else { 11.0 } * k, true);
            pen.text(l, s, face, x, mid - 5.0 * k, 0.5, if cardinal { INK } else { INK_SOFT }, f);
        }
    }
    l.poly(&[(cx - 6.0 * k, base + 9.0 * k), (cx + 6.0 * k, base + 9.0 * k), (cx, base + 2.0 * k)], accent, 1.0);
}

fn divider(l: &mut Layer, x: f32, (y0, y1): (f32, f32), k: f32) {
    l.line((x, y0), (x, y1), 1.3 * k, INK, 0.2);
}

fn boat(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, a: Col, b: Col) {
    let w = l.w as f32;
    compass(l, pen, k, (16.0 * k, w - 16.0 * k), 47.0 * k, g.heading as f32, b);
    let knots = (g.kmh as f32 / 1.852).round() as u32;
    pen.text(l, &knots.to_string(), Face::ui(48.0 * k, true), w * 0.32, 103.0 * k, 0.5, INK, 1.0);
    pen.text(l, "KNOTS", Face::ui(12.0 * k, true), w * 0.32, 134.0 * k, 0.5, INK_SOFT, 1.0);
    divider(l, w * 0.6, (80.0 * k, 140.0 * k), k);
    pen.text(l, &in_unit(g, g.kmh).to_string(), Face::ui(26.0 * k, true), w * 0.8, 101.0 * k, 0.5, INK, 1.0);
    pen.text(l, unit(g), Face::ui(12.0 * k, true), w * 0.8, 125.0 * k, 0.5, INK_SOFT, 1.0);
    let (max, _) = scale_of(g.top_kmh, 100.0, 40.0);
    bar(l, (16.0 * k, w - 16.0 * k), 152.0 * k, 5.0 * k, g.kmh as f32 / max, a, b);
}

fn aircraft(l: &mut Layer, pen: &mut Pen, g: &Gauge, k: f32, b: Col) {
    let w = l.w as f32;
    compass(l, pen, k, (16.0 * k, w - 16.0 * k), 47.0 * k, g.heading as f32, b);
    let (c1, c2, c3) = (w * 0.19, w * 0.52, w * 0.83);
    let big = Face::ui(38.0 * k, true);
    let label = Face::ui(11.0 * k, true);
    let small = Face::ui(12.0 * k, true);
    // Speed.
    let knots = (g.kmh as f32 / 1.852).round() as u32;
    pen.text(l, &knots.to_string(), big, c1, 101.0 * k, 0.5, INK, 1.0);
    pen.text(l, "KNOTS", label, c1, 128.0 * k, 0.5, INK_SOFT, 1.0);
    pen.text(l, &format!("{} {}", in_unit(g, g.kmh), unit(g)), small, c1, 148.0 * k, 0.5, INK_SOFT, 0.85);
    divider(l, w * 0.36, (80.0 * k, 156.0 * k), k);
    // Height above the ground (above the sea when the ground is unknown).
    let height = g.height_m.unwrap_or(g.altitude_m).max(0);
    pen.text(l, &height.to_string(), big, c2, 101.0 * k, 0.5, INK, 1.0);
    pen.text(l, "HEIGHT (M)", label, c2, 128.0 * k, 0.5, INK_SOFT, 1.0);
    pen.text(l, &format!("{} m ASL", g.altitude_m.max(0)), small, c2, 148.0 * k, 0.5, INK_SOFT, 0.85);
    divider(l, w * 0.68, (80.0 * k, 156.0 * k), k);
    // Climb, with an arrow in a badge.
    let climb = g.climb_dm as f32 / 10.0;
    let still = climb.abs() < 0.3;
    let (bx, by) = (c3 - 26.0 * k, 99.0 * k);
    if !still {
        let up = climb > 0.0;
        badge(l, (bx, by), (20.0 * k, 20.0 * k), k, if up { rgb(96, 214, 140) } else { rgb(255, 186, 84) });
        let s = 5.0 * k;
        if up {
            l.poly(&[(bx - s, by + s * 0.55), (bx + s, by + s * 0.55), (bx, by - s * 0.75)], DARK, 1.0);
        } else {
            l.poly(&[(bx - s, by - s * 0.55), (bx, by + s * 0.75), (bx + s, by - s * 0.55)], DARK, 1.0);
        }
    }
    let ct = if still { "0".to_string() } else { format!("{:.1}", climb.abs()) };
    pen.text(l, &ct, Face::ui(26.0 * k, true), if still { c3 } else { c3 + 8.0 * k }, 99.0 * k, 0.5, INK, 1.0);
    pen.text(l, "CLIMB", label, c3, 128.0 * k, 0.5, INK_SOFT, 1.0);
    pen.text(l, "m/s", small, c3, 148.0 * k, 0.5, INK_SOFT, 0.85);
}

// ---- Evail Speedometer's menu ---------------------------------------------------------------

/// The menu's accent: the plain car's blues.
const MENU_A: Col = rgb(110, 190, 255);
const MENU_B: Col = rgb(140, 255, 220);
/// The menu's width at 1440p: the car gauge's, so the menu, the key panel and the gauge stand in
/// one column.
const MENU_W: f32 = 300.0;
const MENU_ROW: f32 = 34.0;

/// Evail Speedometer's small menu (2026-12-15), at an output `out_h` pixels high: the gauge's dark
/// glass and light ink, an icon in a round badge for each vehicle function, switches, the rows'
/// keys as keycaps, what the picked row does, and the menu's own keys as keycaps at the bottom.
pub fn render_menu(m: &super::list::ListMenu, out_h: u32) -> Option<Rgba> {
    use super::list::{ListKind, ROWS};
    let k = (out_h as f32 / 1440.0).clamp(0.5, 3.0);
    let shown = m.rows.len().clamp(1, ROWS) as f32;
    let (head, list_top) = (36.0, 44.0);
    let list_bottom = list_top + shown * MENU_ROW;
    let text_h = 44.0;
    let foot = 34.0;
    let hf = (list_bottom + 8.0 + text_h + foot) * k;
    let (w, h) = ((MENU_W * k).round() as u32, hf.round() as u32);
    let wf = w as f32;
    let (mut l, mut pen) = (Layer::new(w, h), Pen);
    let p = |v: f32| v * k;
    l.plate((0.0, 0.0, wf, h as f32), k, 0.0);

    // The header, as the gauge's: the title on the left, the name on the right in the accent.
    let tag_w = pen.text(&mut l, &m.brand, Face::ui(12.0 * k, true), wf - p(15.0), p(18.0), 1.0, deep(MENU_A), 1.0);
    let title_face = Face::ui(15.0 * k, true);
    let title = pen.fitted(&m.title.to_uppercase(), title_face, (wf - p(42.0) - tag_w).max(p(20.0)));
    pen.text(&mut l, &title, title_face, p(15.0), p(18.0), 0.0, INK, 1.0);
    l.line((p(14.0), p(head)), (wf - p(14.0), p(head)), 1.0 * k, INK, 0.14);

    // The rows.
    let (badge_r, label_x, right) = (p(11.0), p(46.0), wf - p(14.0));
    for (i, row) in m.rows.iter().enumerate().take(ROWS) {
        let top = p(list_top + i as f32 * MENU_ROW);
        let mid = top + p(MENU_ROW / 2.0);
        let picked = m.highlighted == Some(i);
        if picked {
            l.round_rect((p(7.0), top + p(2.0), wf - p(7.0), top + p(MENU_ROW - 2.0)), p(9.0), None, |_| (PAPER, 0.13));
            l.round_rect((p(7.0), top + p(8.0), p(10.0), top + p(MENU_ROW - 8.0)), p(1.5), None, |t| (mix(MENU_A, MENU_B, t), 1.0));
        }
        // The icon: a vehicle function's, the gauge's or the keys' for the first rows.
        let bc = (p(15.0) + badge_r, mid);
        let ink = if picked { INK } else { mix(rgb(60, 66, 80), INK, 0.7) };
        match (row.icon.as_str(), row.label.as_str()) {
            ("", "Speedometer") => {
                l.arc(bc, badge_r * 0.72, 1.6 * k, 135.0, 270.0, 1.0, |_| ink);
                l.line(bc, (bc.0 + badge_r * 0.45, bc.1 - badge_r * 0.35), 1.8 * k, ink, 1.0);
                l.circle(bc, 1.8 * k, ink, 1.0);
            }
            ("", "Key panel") => {
                let r = (bc.0 - badge_r * 0.75, bc.1 - badge_r * 0.6, bc.0 + badge_r * 0.75, bc.1 + badge_r * 0.6);
                l.round_rect(r, 3.0 * k, Some(1.5 * k), |_| (ink, 1.0));
                l.line((bc.0 - badge_r * 0.35, bc.1 + badge_r * 0.15), (bc.0 + badge_r * 0.35, bc.1 + badge_r * 0.15), 1.5 * k, ink, 1.0);
            }
            ("", "Units") => {
                pen.text(&mut l, "123", Face::ui(9.5 * k, true), bc.0, bc.1, 0.5, ink, 1.0);
            }
            ("", _) => {}
            (name, _) => {
                l.circle(bc, badge_r, rgb(60, 66, 80), if picked { 0.9 } else { 0.7 });
                l.arc(bc, badge_r - 0.8 * k, 1.4 * k, 0.0, 360.0, 0.3, |_| INK);
                icon(&mut l, name, bc, 13.5 * k, ink);
            }
        }
        // From the right: the switch, the key's cap or the detail.
        let mut end = right;
        match row.kind {
            ListKind::Toggle(on) => {
                let (x0, x1, t0, t1) = (right - p(34.0), right, mid - p(9.0), mid + p(9.0));
                if on {
                    l.round_rect((x0, t0, x1, t1), p(9.0), None, |t| (mix(MENU_A, MENU_B, t), 1.0));
                    l.circle((x1 - p(9.0), mid), p(6.5), PAPER, 1.0);
                } else {
                    l.round_rect((x0, t0, x1, t1), p(9.0), None, |_| (INK, 0.1));
                    l.round_rect((x0, t0, x1, t1), p(9.0), Some(1.4 * k), |_| (INK, 0.35));
                    l.circle((x0 + p(9.0), mid), p(5.5), INK_SOFT, 1.0);
                }
                end = x0 - p(10.0);
            }
            ListKind::Submenu => {
                let w = pen.text(&mut l, "›", Face::ui(20.0 * k, true), right, mid, 1.0, if picked { INK } else { INK_SOFT }, 1.0);
                end = right - w - p(10.0);
            }
            ListKind::Action => {}
        }
        if !row.key.is_empty() {
            let face = Face::ui(12.5 * k, true);
            let cap = cap_text(&row.key);
            let cw = (pen.size(cap, face).0 as f32 + p(11.0)).max(p(24.0));
            let rect = (end - cw, mid - p(11.0), end, mid + p(11.0));
            l.round_rect((rect.0, rect.1 + p(2.0), rect.2, rect.3 + p(2.0)), p(6.0), None, |_| (DARK, 0.5));
            l.round_rect(rect, p(6.0), None, |_| (PAPER, 0.92));
            l.round_rect(rect, p(6.0), Some(1.5 * k), |_| (DARK, 0.85));
            pen.text(&mut l, cap, face, end - cw / 2.0, mid, 0.5, DARK, 1.0);
            end = rect.0 - p(10.0);
        }
        if !row.detail.is_empty() {
            let face = Face::ui(13.0 * k, true);
            let detail = pen.fitted(&row.detail, face, p(90.0));
            let w = pen.text(&mut l, &detail, face, end, mid, 1.0, deep(MENU_A), 1.0);
            end -= w + p(10.0);
        }
        let face = Face::ui(15.0 * k, picked);
        let label = pen.fitted(&row.label, face, (end - label_x).max(p(20.0)));
        pen.text(&mut l, &label, face, label_x, mid, 0.0, if picked { INK } else { mix(INK_SOFT, INK, 0.45) }, 1.0);
    }
    if m.rows.is_empty() {
        pen.text(&mut l, "Nothing here", Face::ui(15.0 * k, false), label_x, p(list_top + MENU_ROW / 2.0), 0.0, INK_SOFT, 1.0);
    }
    // A thin bar at the right when not every row fits.
    if m.total > ROWS {
        let (t0, tall) = (p(list_top), p(ROWS as f32 * MENU_ROW));
        let part = (tall * ROWS as f32 / m.total as f32).max(p(14.0));
        let at = t0 + (tall - part) * m.first as f32 / (m.total - ROWS) as f32;
        l.round_rect((wf - p(5.0), at, wf - p(3.0), at + part), p(1.0), None, |_| (INK, 0.5));
    }

    // What the picked row does, or a note in amber (asking for a key, a key that is taken).
    let y0 = p(list_bottom + 8.0);
    l.line((p(14.0), y0 - p(4.0)), (wf - p(14.0), y0 - p(4.0)), 1.0 * k, INK, 0.14);
    let room = wf - p(30.0);
    // Both on up to two lines, the second cut short when there is more.
    let (text, face, colour) =
        if m.note.is_empty() { (&m.description, Face::ui(12.5 * k, false), INK_SOFT) } else { (&m.note, Face::ui(13.0 * k, true), AMBER) };
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let tried = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if !line.is_empty() && pen.size(&tried, face).0 as f32 > room {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = tried;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    for (n, text) in lines.iter().take(2).enumerate() {
        let text = if n == 1 && lines.len() > 2 { pen.fitted(&lines[1..].join(" "), face, room) } else { pen.fitted(text, face, room) };
        pen.text(&mut l, &text, face, p(15.0), y0 + p(11.0 + 19.0 * n as f32), 0.0, colour, 1.0);
    }

    // The menu's own keys: a keycap and what it does.
    let mid = h as f32 - p(foot / 2.0) - p(2.0);
    let (cap_face, word_face) = (Face::ui(11.0 * k, true), Face::ui(12.0 * k, true));
    let mut x = p(14.0);
    for (key, what) in &m.keys {
        let cap = cap_text(key);
        let cw = (pen.size(cap, cap_face).0 as f32 + p(10.0)).max(p(22.0));
        let rect = (x, mid - p(10.0), x + cw, mid + p(10.0));
        l.round_rect((rect.0, rect.1 + p(2.0), rect.2, rect.3 + p(2.0)), p(5.0), None, |_| (DARK, 0.5));
        l.round_rect(rect, p(5.0), None, |_| (PAPER, 0.92));
        pen.text(&mut l, cap, cap_face, x + cw / 2.0, mid, 0.5, DARK, 1.0);
        x += cw + p(5.0);
        x += pen.text(&mut l, what, word_face, x, mid, 0.0, INK_SOFT, 1.0) + p(12.0);
    }
    Some(l.picture())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn car() -> Gauge {
        Gauge { kind: 2, kmh: 123, top_kmh: 280, height_m: None, altitude_m: 4, climb_dm: 0, heading: 245, gear: None, rpm: None, redline: 0, flags: 1, name: "Banshee".into(), ..Gauge::default() }
    }

    #[test]
    fn every_kind_draws_at_1440p() {
        for kind in 0..=16 {
            let g = Gauge { kind, ..car() };
            let p = render(&g, 1440).expect("drawn");
            assert_eq!(p.pixels.len(), (p.width * p.height) as usize);
            assert_eq!(p.glass.len(), p.pixels.len());
            let at = |x: u32, y: u32| p.glass[(y * p.width + x) as usize];
            assert_eq!(at(0, 0)[0], 0, "kind {kind}: nothing in its corner");
            assert_eq!((at(p.width / 2, 0)[0], at(p.width / 2, 0)[2]), (255, 255), "kind {kind}: the frame along its edge");
            assert_eq!((at(p.width / 2, 6)[0], at(p.width / 2, 6)[2]), (255, 0), "kind {kind}: glass inside it");
        }
    }

    /// Reading after reading from one painter, each as a whole new drawing gives it, also while the
    /// pictures before are still looked at.
    #[test]
    fn what_is_kept_is_as_drawn_anew() {
        let strip = |m: i32| route::Directions { color: 0x40_E0D0, left: "12.4 km".into(), turn: Some((90, format!("{} m", m * 10))) };
        for height in [1080, 2160] {
            let mut painter = Painter::default();
            let mut held = std::collections::VecDeque::new();
            for n in 0..240i32 {
                // Another vehicle or style every 12 readings; the last ones stand still for two.
                let (round, m) = (n / 12, (n % 12).min(10));
                let g = Gauge {
                    style: round as u32 % 4, kmh: (150 + 3 * m) as u32, rpm: Some((5000 + 330 * m) as u32), heading: (355 + 2 * m) as u16 % 360, height_m: Some(150 + m), climb_dm: 20 - 4 * m,
                    pitch: Some(6 - m as i16), roll: Some(3 * m as i16 - 14), blink: m % 4 < 2, gear: Some(3 + m / 4),
                    keys: if round % 3 == 0 { Vec::new() } else { car_keys() }, route: (round % 2 == 1).then(|| strip(m)),
                    ..driven([2, 11, 16, 5, 13, 12, 15][round as usize % 7])
                };
                let (kept, anew) = (painter.draw(&g, height).expect("drawn"), render(&g, height).expect("drawn"));
                assert_eq!((kept.width, kept.height), (anew.width, anew.height));
                let near = |a: &[[u8; 4]], b: &[[u8; 4]]| a.as_flattened().iter().zip(b.as_flattened()).all(|(a, b)| a.abs_diff(*b) <= 1);
                assert!(near(&kept.pixels, &anew.pixels), "reading {n} at {height}: the picture");
                assert!(near(&kept.glass, &anew.glass), "reading {n} at {height}: its glass");
                held.push_back(kept);
                if held.len() > n as usize % 4 {
                    held.pop_front();
                }
            }
        }
    }

    /// A little faster: most of the picture stays (2026-12-20: a whole one for every reading was too
    /// much at 4K on a busy processor).
    #[test]
    fn a_little_faster_draws_little() {
        for (style, most) in [(STANDARD, 0.2), (DASHBOARD, 0.25), (WINDSHIELD, 0.5)] {
            let mut painter = Painter::default();
            let reading = |m: u32| Gauge { style, kmh: 150 + m, rpm: Some(4000 + 40 * m), keys: car_keys(), ..driven(2) };
            painter.draw(&reading(0), 2160).expect("drawn");
            for m in 1..20 {
                painter.draw(&reading(m), 2160).expect("drawn");
                let part = painter.gauge.drawn_last(painter.now);
                assert!(part > 0.0 && part < most, "style {style}: {part} of it");
                assert_eq!(painter.keys.drawn_last(painter.now), 0.0, "the keys stay");
            }
        }
    }

    /// A reading for each kind of vehicle, with all the styles show.
    fn driven(kind: u32) -> Gauge {
        let revs = !matches!(kind, 12..=16);
        Gauge {
            kind, kmh: 187, top_kmh: 296, gear: revs.then_some(5), rpm: revs.then_some(5400), redline: if revs { 7200 } else { 0 },
            height_m: Some(152), altitude_m: 171, climb_dm: 42, pitch: Some(6), roll: Some(-14), functions: 1 | 2 | 32, blink: true,
            fuel: revs.then_some(62), engine: revs.then_some(88), nitrous: revs.then_some(75), ..car()
        }
    }

    #[test]
    fn every_style_draws_every_kind() {
        for style in [STANDARD, MINIMAL, DASHBOARD, WINDSHIELD, 99] {
            for kind in 0..=16 {
                for height in [720, 1440, 2160] {
                    let p = render(&Gauge { style, ..driven(kind) }, height).expect("drawn");
                    assert_eq!(p.pixels.len(), (p.width * p.height) as usize);
                    assert!(p.pixels.iter().any(|px| px[3] > 200), "style {style} kind {kind}: something on it");
                    let glass = p.glass.iter().any(|g| g[0] > 0);
                    assert_eq!(glass, style != WINDSHIELD, "style {style} kind {kind}: a plate in every style but Windshield");
                }
            }
        }
    }

    #[test]
    fn without_revs_the_dashboard_is_the_standard_gauge() {
        for kind in [1, 11] {
            let bare = Gauge { rpm: None, redline: 0, ..driven(kind) };
            let (a, b) = (render(&Gauge { style: DASHBOARD, ..bare.clone() }, 1440).unwrap(), render(&bare, 1440).unwrap());
            assert!(a.pixels == b.pixels, "kind {kind}");
        }
    }

    #[test]
    fn the_dashboard_has_the_meters_the_vehicle_has() {
        let size = |g: &Gauge| render(&Gauge { style: DASHBOARD, ..g.clone() }, 1440).map(|p| (p.width, p.height)).unwrap();
        for kind in [1, 11] {
            let all = driven(kind);
            let none = Gauge { fuel: None, engine: None, nitrous: None, ..all.clone() };
            let electric = Gauge { fuel: None, nitrous: None, ..all.clone() };
            assert!(size(&all).1 > size(&none).1, "kind {kind}: a strip under the dials");
            // Fitting nitrous, or losing it, does not make the plate jump.
            assert_eq!(size(&all), size(&electric), "kind {kind}");
            for other in [Gauge { fuel: Some(5), ..all.clone() }, Gauge { engine: Some(10), ..all.clone() }, Gauge { nitrous: Some(0), ..all.clone() }, Gauge { boosting: true, ..all.clone() }] {
                let (a, b) = (render(&Gauge { style: DASHBOARD, ..all.clone() }, 1440).unwrap(), render(&Gauge { style: DASHBOARD, ..other }, 1440).unwrap());
                assert!(a.pixels != b.pixels, "kind {kind}: each shows");
            }
        }
        // No other style shows them.
        for style in [STANDARD, MINIMAL, WINDSHIELD] {
            let (a, b) = (render(&Gauge { style, ..driven(2) }, 1440).unwrap(), render(&Gauge { style, fuel: None, engine: None, nitrous: None, ..driven(2) }, 1440).unwrap());
            assert!(a.pixels == b.pixels, "style {style}");
        }
    }

    #[test]
    fn the_horizon_follows_the_aircraft() {
        // The middle of the attitude indicator's left and right side: sky or ground.
        let sky = |pitch: i16, roll: i16, x: u32| {
            let p = render(&Gauge { style: DASHBOARD, pitch: Some(pitch), roll: Some(roll), ..driven(16) }, 1440).unwrap();
            let px = p.pixels[(136 * p.width + x) as usize];
            px[2] > px[0]
        };
        let (left, right) = (138, 302);
        assert!(sky(15, 0, left) && sky(15, 0, right), "nose up: sky");
        assert!(!sky(-15, 0, left) && !sky(-15, 0, right), "nose down: ground");
        assert!(sky(0, 30, left) && !sky(0, 30, right), "banked right: the ground on the right");
        assert!(!sky(0, -30, left) && sky(0, -30, right), "banked left: the ground on the left");
    }

    /// With GAUGE_PREVIEW_DIR set: the styles (`stil-<style>-<vehicle>.rgba` and `.glass`).
    #[test]
    fn style_preview() {
        let Ok(dir) = std::env::var("GAUGE_PREVIEW_DIR") else { return };
        let vehicles = [
            ("bil", Gauge { route: Some(route::Directions { color: 0x40_D8E8, left: "3.4 km".into(), turn: Some((90, "250 m".into())) }), kind: 2, name: "Banshee".into(), kmh: 187, top_kmh: 296, rpm: Some(5400), functions: 1 | 2, ..driven(2) }),
            ("bil-rodt", Gauge { route: Some(route::Directions { color: 0xF0_5AB4, left: "850 m".into(), turn: Some((180, "40 m".into())) }), kind: 5, name: "Dubsta".into(), kmh: 0, top_kmh: 172, gear: Some(1), rpm: Some(6050), redline: 5952, functions: 8 | 32, fuel: Some(9), engine: Some(44), nitrous: None, ..driven(5) }),
            ("bil-nitro", Gauge { route: None, kind: 3, name: "Comet".into(), kmh: 243, top_kmh: 310, gear: Some(6), rpm: Some(6900), functions: 0, fuel: Some(31), engine: Some(22), nitrous: Some(46), boosting: true, ..driven(3) }),
            ("motorsykkel", Gauge { route: Some(route::Directions { color: 0xA0_6AF0, left: "12 km".into(), turn: Some((-45, "700 m".into())) }), kind: 11, name: "Sanchez".into(), kmh: 142, top_kmh: 210, gear: Some(4), rpm: Some(8200), redline: 10500, functions: 1, ..driven(11) }),
            ("sykkel", Gauge { route: Some(route::Directions { color: 0x40_D8E8, left: "180 m".into(), turn: None }), kind: 12, name: "BMX".into(), kmh: 23, top_kmh: 38, functions: 0, ..driven(12) }),
            ("baat", Gauge { kind: 13, name: "Squalo".into(), kmh: 61, top_kmh: 95, heading: 32, functions: 0, ..driven(13) }),
            ("fly", Gauge { kind: 16, name: "Dodo".into(), kmh: 310, top_kmh: 420, heading: 85, height_m: Some(640), functions: 0, ..driven(16) }),
        ];
        for (style, name) in [(STANDARD, "standard"), (MINIMAL, "minimal"), (DASHBOARD, "dashboard"), (WINDSHIELD, "windshield")] {
            for (vehicle, g) in &vehicles {
                let p = render(&Gauge { style, ..g.clone() }, 1440).expect("drawn");
                let mut bytes = Vec::with_capacity(8 + p.pixels.len() * 4);
                bytes.extend_from_slice(&p.width.to_le_bytes());
                bytes.extend_from_slice(&p.height.to_le_bytes());
                bytes.extend_from_slice(p.pixels.as_flattened());
                let file = std::path::Path::new(&dir).join(format!("stil-{name}-{vehicle}"));
                std::fs::write(file.with_extension("rgba"), bytes).expect("written");
                std::fs::write(file.with_extension("glass"), p.glass.as_flattened()).expect("written");
            }
        }
        let t = std::time::Instant::now();
        for v in 0..20 {
            render(&Gauge { style: DASHBOARD, kmh: v, ..driven(2) }, 1440).expect("drawn");
        }
        eprintln!("dashboard: {:.2} ms a draw", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
    }

    #[test]
    fn the_dial_follows_the_top_speed() {
        assert_eq!(scale_of(280, 240.0, 60.0), (320.0, 40.0));
        assert_eq!(scale_of(0, 240.0, 60.0), (240.0, 40.0));
        assert_eq!(scale_of(30, 45.0, 30.0), (40.0, 10.0));
    }

    /// A hint of `keys` for the function drawn as `icon`.
    fn hint(keys: &[&str], icon: &str, on: Option<bool>) -> Hint {
        Hint { keys: keys.iter().map(|k| (*k).to_owned()).collect(), icon: icon.to_owned(), on, label: icon.to_owned() }
    }

    /// A car's keys: the lights as bindings.ini has them, Evail's vehicle functions on 1 to 7.
    fn car_keys() -> Vec<Hint> {
        vec![
            hint(&["H"], "lights", None),
            hint(&["1"], "highbeam", Some(true)),
            hint(&["2"], "hazard", Some(false)),
            hint(&["3"], "windows", Some(false)),
            hint(&["4"], "trunk", Some(true)),
            hint(&["5"], "hood", Some(false)),
            hint(&["6"], "lock", Some(false)),
            hint(&["7"], "engine", Some(true)),
        ]
    }

    #[test]
    fn the_keys_go_above_the_gauge() {
        let bare = render(&car(), 1440).expect("drawn");
        let with = render(&Gauge { keys: car_keys(), ..car() }, 1440).expect("drawn");
        assert_eq!(with.width, bare.width);
        assert!(with.height > bare.height + 60, "a panel of two rows");
        // The gauge itself is the bottom of the picture, unchanged.
        let tail = &with.pixels[((with.height - bare.height) * with.width) as usize..];
        assert!(tail == bare.pixels.as_slice());
        // Drawn again from the kept panel: the same picture.
        let again = render(&Gauge { keys: car_keys(), kmh: 124, ..car() }, 1440).expect("drawn");
        assert_eq!(again.height, with.height);
        let t = std::time::Instant::now();
        for v in 0..20 {
            render(&Gauge { keys: car_keys(), kmh: v, ..car() }, 1440).expect("drawn");
        }
        eprintln!("gauge with keys: {:.2} ms a draw", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
    }

    /// With GAUGE_PREVIEW_DIR set: each kind drawn at 1440p into `<kind>.rgba` (width, height as
    /// two little-endian u32, then RGBA rows) for a look before a game test.
    #[test]
    fn preview() {
        let Ok(dir) = std::env::var("GAUGE_PREVIEW_DIR") else { return };
        let samples = [
            ("superbil", Gauge { kind: 2, kmh: 187, top_kmh: 296, gear: Some(5), rpm: Some(5400), redline: 7200, name: "Banshee".into(), keys: car_keys(), ..car() }),
            ("suv", Gauge { kind: 5, kmh: 64, top_kmh: 172, gear: Some(2), rpm: Some(3100), redline: 5952, name: "Granger 3600LX".into(), ..car() }),
            ("suv-rodt", Gauge { kind: 5, kmh: 42, top_kmh: 172, gear: Some(1), rpm: Some(6050), redline: 5952, name: "Dubsta".into(), ..car() }),
            ("suv-tomgang", Gauge { kind: 5, kmh: 0, top_kmh: 172, gear: Some(1), rpm: Some(800), redline: 5952, name: "Dubsta".into(), ..car() }),
            ("utrykning-rygger", Gauge { kind: 9, kmh: 12, top_kmh: 205, flags: REVERSING | ENGINE_ON, name: "Police Cruiser".into(), keys: vec![hint(&["H"], "lights", None), hint(&["1"], "highbeam", Some(false)), hint(&["2"], "hazard", Some(true)), hint(&["5"], "hood", Some(false)), hint(&["7"], "engine", Some(true))], ..car() }),
            ("motorsykkel", Gauge { kind: 11, kmh: 142, top_kmh: 210, name: "Sanchez".into(), keys: vec![hint(&["H"], "lights", None), hint(&["1"], "highbeam", Some(true)), hint(&["2"], "hazard", Some(false)), hint(&["7"], "engine", Some(true))], ..car() }),
            ("sykkel", Gauge { kind: 12, kmh: 23, top_kmh: 38, name: "BMX".into(), ..car() }),
            ("baat", Gauge { kind: 13, kmh: 61, top_kmh: 95, heading: 32, name: "Squalo".into(), keys: vec![hint(&["H"], "lights", None), hint(&["7"], "engine", Some(true))], ..car() }),
            ("vannscooter", Gauge { kind: 14, kmh: 78, top_kmh: 104, heading: 300, name: "Seashark".into(), ..car() }),
            ("helikopter", Gauge { kind: 15, kmh: 160, top_kmh: 260, heading: 178, height_m: Some(152), altitude_m: 171, climb_dm: 42, name: "Maverick".into(), keys: vec![hint(&["7"], "engine", Some(true))], ..car() }),
            ("fly", Gauge { kind: 16, kmh: 310, top_kmh: 420, heading: 85, height_m: Some(640), altitude_m: 655, climb_dm: -31, name: "Dodo".into(), keys: vec![hint(&["G"], "gear", None), hint(&["7"], "engine", Some(false))], ..car() }),
        ];
        for (file, g) in samples {
            let p = render(&g, 1440).expect("drawn");
            let mut bytes = Vec::with_capacity(8 + p.pixels.len() * 4);
            bytes.extend_from_slice(&p.width.to_le_bytes());
            bytes.extend_from_slice(&p.height.to_le_bytes());
            for px in &p.pixels {
                bytes.extend_from_slice(px);
            }
            std::fs::write(std::path::Path::new(&dir).join(format!("{file}.rgba")), bytes).expect("written");
            std::fs::write(std::path::Path::new(&dir).join(format!("{file}.glass")), p.glass.as_flattened()).expect("written");
        }
    }

    /// With GAUGE_PREVIEW_DIR set: Evail Speedometer's menu at 1440p (`meny-*.rgba`), with a
    /// row picked, while asking for a key, and the mph gauge.
    #[test]
    fn menu_preview() {
        use super::super::list::{ListKind, ListMenu, ListRow};
        let row = |label: &str, kind: ListKind, key: &str, icon: &str, detail: &str| ListRow { label: label.into(), detail: detail.into(), kind, key: key.into(), icon: icon.into() };
        let rows = vec![
            row("Speedometer", ListKind::Toggle(true), "", "", ""),
            row("Key panel", ListKind::Toggle(false), "", "", ""),
            row("Units", ListKind::Action, "", "", "km/h"),
            row("High beams", ListKind::Action, "1", "highbeam", ""),
            row("Hazard lights", ListKind::Action, "2", "hazard", ""),
            row("Windows", ListKind::Action, "3", "windows", ""),
            row("Trunk", ListKind::Action, "4", "trunk", ""),
            row("Hood", ListKind::Action, "5", "hood", ""),
            row("Lock doors", ListKind::Action, "", "lock", ""),
            row("Engine", ListKind::Action, "7", "engine", ""),
        ];
        let keys = |k: &[(&str, &str)]| k.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect::<Vec<_>>();
        let menu = ListMenu {
            brand: "EVAIL".into(),
            title: "Speedometer".into(),
            rows,
            highlighted: Some(4),
            total: 10,
            description: "Both indicators blinking, or off. Tab: change its key.".into(),
            keys: keys(&[("Enter", "select"), ("Tab", "set key"), ("F4", "close")]),
            ..ListMenu::default()
        };
        let binding = ListMenu { note: "Press the key for \"Lock doors\"".into(), highlighted: Some(8), keys: keys(&[("Esc", "cancel"), ("Bksp", "remove key")]), ..menu.clone() };
        let unknown = render_menu(&crate::unknown_build(), 1440).expect("drawn without rows");
        let first = ListMenu { note: "The vehicle functions got keys 1 2 3 4 5 6 7. Tab on a row changes its key.".into(), highlighted: Some(0), ..menu.clone() };
        let t = std::time::Instant::now();
        let drawn = render_menu(&menu, 1440).expect("drawn");
        eprintln!("speedometer menu: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(drawn.width, 300);
        let Ok(dir) = std::env::var("GAUGE_PREVIEW_DIR") else { return };
        // Double size, for the PortWatch banner.
        let big = render(&Gauge { kind: 2, kmh: 214, top_kmh: 296, gear: Some(6), rpm: Some(6300), redline: 7200, flags: ENGINE_ON, name: "Banshee".into(), keys: car_keys(), ..car() }, 2880).expect("drawn");
        let mph = render(&Gauge { kind: 2, kmh: 187, top_kmh: 296, gear: Some(5), rpm: Some(5400), redline: 7200, flags: ENGINE_ON | MPH, name: "Banshee".into(), keys: car_keys(), ..car() }, 1440).expect("drawn");
        for (file, p) in [("meny", drawn), ("meny-tast", render_menu(&binding, 1440).expect("drawn")), ("meny-ukjent", unknown), ("meny-1080", render_menu(&menu, 1080).expect("drawn")), ("mph", mph), ("meny-start", render_menu(&first, 1440).expect("drawn")), ("banner-gauge", big), ("banner-meny", render_menu(&menu, 2880).expect("drawn"))] {
            let mut bytes = Vec::with_capacity(8 + p.pixels.len() * 4);
            bytes.extend_from_slice(&p.width.to_le_bytes());
            bytes.extend_from_slice(&p.height.to_le_bytes());
            for px in &p.pixels {
                bytes.extend_from_slice(px);
            }
            std::fs::write(std::path::Path::new(&dir).join(format!("{file}.rgba")), bytes).expect("written");
            std::fs::write(std::path::Path::new(&dir).join(format!("{file}.glass")), p.glass.as_flattened()).expect("written");
        }
    }

    #[test]
    fn the_gear_box_says_r_backing_up() {
        let g = Gauge { flags: REVERSING | ENGINE_ON, ..car() };
        assert_eq!(gear_text(&g).0, "R");
        assert_eq!(gear_text(&car()).0, "D");
        assert_eq!(gear_text(&Gauge { gear: Some(3), ..car() }).0, "3");
        assert_eq!(gear_text(&Gauge { kmh: 0, flags: 0, ..car() }).0, "OFF");
        assert_eq!(gear_text(&Gauge { kmh: 0, flags: 0, gear: Some(-1), ..car() }).0, "OFF");
        assert_eq!(gear_text(&Gauge { gear: Some(-1), ..car() }).0, "R");
    }

    #[test]
    fn the_revs_add_a_strip() {
        let bare = render(&car(), 1440).expect("drawn");
        let revs = render(&Gauge { gear: Some(2), rpm: Some(3000), redline: 5952, ..car() }, 1440).expect("drawn");
        assert_eq!(revs.width, bare.width);
        assert!(revs.height > bare.height + 30, "a strip and its numbers");
        // No redline: no strip.
        let none = render(&Gauge { rpm: Some(3000), redline: 0, ..car() }, 1440).expect("drawn");
        assert_eq!(none.height, bare.height);
    }
}
