//! Evail's DriveHUD on the screen: a gauge for the player's vehicle (`draw::gauge`) and the mod's
//! small menu above it, both on the glass of the title's own map (`glass.rs`), drawn over each
//! picture vodka presents (`present.rs`, hooked on DXGI). The host part (`host.rs`) says what they
//! show. While neither shows, a present only reads two flags.

pub mod aside;
mod glass;
pub mod gpu;
pub mod present;
pub mod rescue;

use crate::draw::{ListMenu, gauge};
use gpu::Gpu as Host;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

/// The count of what was shown, over the menu and the gauge both: a new number is drawn anew.
static NUMBER: AtomicU64 = AtomicU64::new(0);
/// The menu shown, with its number.
static LIST: Mutex<Option<(u64, ListMenu)>> = Mutex::new(None);
static LIST_SHOWN: AtomicBool = AtomicBool::new(false);
/// The gauge shown, with its number.
static SPEED: Mutex<Option<(u64, gauge::Gauge)>> = Mutex::new(None);
static SPEED_SHOWN: AtomicBool = AtomicBool::new(false);
/// The gauge drawn by its thread: its number, the output height it was drawn for, the picture.
/// Cleared when it hides, so a vehicle's old gauge never shows for the next one.
static SPEED_DRAWN: Mutex<Option<(u64, u32, Arc<gauge::Rgba>)>> = Mutex::new(None);
/// The output height the present last drew the gauge at (0: not yet).
static SPEED_OUT_H: AtomicU32 = AtomicU32::new(0);
static SPEED_OUT_W: AtomicU32 = AtomicU32::new(0);
/// The place and size of both (the menu's Position and Size rows) as the mod writes them
/// ([`set_gauge_layout`]); 0: lower right, normal size.
static SPEED_LAYOUT: AtomicU32 = AtomicU32::new(0);
/// How many readings the gauge has been given, and how many times it was hidden (a picture begun
/// before that is not kept).
static SPEED_GIVEN: AtomicU64 = AtomicU64::new(0);
static SPEED_HIDDEN: AtomicU64 = AtomicU64::new(0);
/// Wakes the gauge's drawing thread.
static GAUGE_DRAWER: OnceLock<std::sync::mpsc::Sender<()>> = OnceLock::new();

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn next_number() -> u64 {
    NUMBER.fetch_add(1, Ordering::Relaxed) + 1
}

/// Shows the menu from the next present on, in place of the one shown.
pub fn show_list(menu: ListMenu) {
    *held(&LIST) = Some((next_number(), menu));
    LIST_SHOWN.store(true, Ordering::Release);
}

/// Shows no menu from the next present on.
pub fn hide_list() {
    LIST_SHOWN.store(false, Ordering::Release);
}

/// Shows a gauge from the next present on.
pub fn show_gauge(g: gauge::Gauge) {
    *held(&SPEED) = Some((next_number(), g));
    SPEED_GIVEN.fetch_add(1, Ordering::Relaxed);
    wake_gauge_drawer();
    SPEED_SHOWN.store(true, Ordering::Release);
}

/// Shows no gauge from the next present on.
pub fn hide_speed() {
    SPEED_SHOWN.store(false, Ordering::Release);
    SPEED_HIDDEN.fetch_add(1, Ordering::AcqRel);
    *held(&SPEED) = None;
    *held(&SPEED_DRAWN) = None;
}

/// Whether the gauge shows.
pub(crate) fn gauge_shown() -> bool {
    SPEED_SHOWN.load(Ordering::Acquire)
}

/// Whether the menu shows, which stands right above the gauge's corner.
pub(crate) fn menu_shown() -> bool {
    LIST_SHOWN.load(Ordering::Acquire)
}

/// Whether [`record`] has anything to draw.
pub(crate) fn shown() -> bool {
    menu_shown() || gauge_shown()
}

/// Whether the speedometer makes way by itself for what the game shows while `held` ([`aside`]), or stands
/// where that does not come; if not, it is to be hidden meanwhile.
pub fn gauge_makes_way(held: aside::Held) -> bool {
    let corner = Layout::now().spot == Spot::LowerRight;
    let by_itself = aside::held(if corner { held } else { aside::Held::Nothing });
    !corner || by_itself || aside::watching(Instant::now())
}

/// The left edge of the gauge's corner, in parts of the output's width, where only the mod in the game
/// can say what the game shows there: a 4K picture as wide as the game's HUD (16:9).
pub fn corner_to_ask() -> Option<f32> {
    let out = [&SPEED_OUT_W, &SPEED_OUT_H].map(|n| n.load(Ordering::Relaxed));
    if !gauge_shown() || !aside::asks(out[1]) || out[0].abs_diff(out[1] * 16 / 9) > out[0] / 50 {
        return None;
    }
    look_rect(out).filter(|(_, room)| *room > 0).map(|([x, ..], _)| x as f32 / out[0] as f32)
}

/// What it says: the upper edge, in parts of the height.
pub fn corner_told(top: Option<f32>) {
    aside::told(top);
}

/// Where the gauge stands on an output of `out` (unlifted), and the lines above it that it may go
/// up into; `None` until it is drawn.
pub(crate) fn look_rect([width, height]: [u32; 2]) -> Option<([u32; 4], u32)> {
    let (w, h) = held(&SPEED_DRAWN).as_ref().map(|(_, _, p)| (p.width, p.height))?;
    let l = Layout::now();
    let (x, y) = speed_at((width, height), (w, h), l);
    Some(([x, y, w, h], lift_room(y, height, l)))
}

/// How far up the speedometer standing at the line `y` can go on an output `height` tall, to stand
/// above what a race or a call shows ([`aside`]): only from the lower right corner, where that is.
fn lift_room(y: u32, height: u32, l: Layout) -> u32 {
    if l.spot != Spot::LowerRight {
        return 0;
    }
    let k = height as f32 / 1440.0;
    ((RACE_TALL * k).round() as u32).min(y.saturating_sub((EDGE_Y * k).round() as u32))
}

/// The map's palette the speedometer has: by day (1) or by night (0), on its way between them, and
/// when that was last asked.
static DAY: Mutex<(bool, f32, Option<Instant>)> = Mutex::new((false, 0.0, None));

/// Gives the speedometer the map's colours by day or by night.
pub fn set_gauge_day(day: bool) {
    held(&DAY).0 = day;
}

/// How much of the day's colours the speedometer has at `now`: it goes over to the others in half
/// a second, at once if it did not show.
fn day_now(now: Instant) -> f32 {
    let mut d = held(&DAY);
    let to = f32::from(u8::from(d.0));
    let passed = d.2.map_or(1.0, |at| now.saturating_duration_since(at).as_secs_f32());
    d.1 = if passed >= 0.5 { to } else if to > d.1 { (d.1 + 2.0 * passed).min(to) } else { (d.1 - 2.0 * passed).max(to) };
    d.2 = Some(now);
    d.1
}

/// Where and how big the mod's gauge and its menu are drawn: the trainer's layout word
/// (the place in the low byte: 0 lower right, 1 lower middle, 2 right middle, 3 lower left; the size
/// in percent in the next; 0 for both: the defaults). A new one draws both again at once, also while the
/// reading and the menu stand still.
pub fn set_gauge_layout(word: u32) {
    if SPEED_LAYOUT.swap(word, Ordering::Relaxed) == word {
        return;
    }
    if let Some((number, _)) = held(&SPEED).as_mut() {
        *number = next_number();
    }
    if let Some((number, _)) = held(&LIST).as_mut() {
        *number = next_number();
    }
    wake_gauge_drawer();
}

/// the mod's place on the screen (its Position row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    LowerRight,
    LowerMiddle,
    RightMiddle,
    LowerLeft,
    BesideMap,
}

/// the mod's place and size.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    spot: Spot,
    /// 1 the normal size; the trainer offers 0.8 to 1.5.
    size: f32,
    /// How the gauge is drawn (`gauge::Gauge::style`).
    style: u32,
    /// Room for the GPS route's strip above it (`gauge::route`).
    route: bool,
}

impl Layout {
    fn from_word(word: u32) -> Layout {
        let spot = match word & 0xFF {
            1 => Spot::LowerMiddle,
            2 => Spot::RightMiddle,
            3 => Spot::LowerLeft,
            4 => Spot::BesideMap,
            _ => Spot::LowerRight,
        };
        let percent = (word >> 8) & 0xFF;
        let size = if (50..=200).contains(&percent) { percent as f32 / 100.0 } else { 1.0 };
        Layout { spot, size, style: (word >> 16) & 0xFF, route: word >> 24 & 1 != 0 }
    }

    /// The gauge's column in this style at 1440p and the normal size: its width, and the tallest
    /// gauge with a two-row key panel and the gap above it (the menu sits on that line, so it stays
    /// put whatever the gauge below it is).
    fn column(self) -> (f32, f32) {
        let (wide, tall) = match self.style {
            gauge::DASHBOARD => (520.0, 420.0),
            gauge::WINDSHIELD => (560.0, 440.0),
            _ => (340.0, 350.0),
        };
        (wide, if self.route { tall + gauge::route::ROOM } else { tall })
    }

    fn now() -> Layout {
        Layout::from_word(SPEED_LAYOUT.load(Ordering::Relaxed))
    }

    /// The height the gauge and the menu are drawn for on an output `height` tall (they scale
    /// with it, `gauge.rs`).
    fn drawn_height(self, height: u32) -> u32 {
        ((height as f32 * self.size).round() as u32).max(1)
    }

    /// The scale `gauge.rs` then draws them at (to its 1440p sizes; never below a half).
    fn drawn_scale(self, height: u32) -> f32 {
        (self.drawn_height(height) as f32 / 1440.0).clamp(0.5, 3.0)
    }
}

/// Has the speedometer's thread (started the first time) draw the newest gauge at the output's
/// height.
fn wake_gauge_drawer() {
    let tx = GAUGE_DRAWER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let spawned = std::thread::Builder::new().name("evail-gauge".into()).spawn(move || {
            let mut pace = Pace::default();
            let mut painter = gauge::Painter::default();
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                if let Some(took) = draw_newest_gauge(&mut painter) {
                    pace.drawn(took, Instant::now());
                    // What came meanwhile is drawn after this, the newest of it.
                    std::thread::sleep(rest(took));
                }
            }
        });
        match spawned {
            Ok(thread) => before_the_title(&thread),
            Err(e) => crate::log!("screen: no thread for the speedometer: {e}"),
        }
        tx
    });
    let _ = tx.send(());
}

/// Puts the gauge's thread before the title's many: it has less than a millisecond of work at a time, and
/// a title that keeps every core busy would leave the gauge standing. One step above the most the
/// title's threads get on a processor of 12 threads or fewer (`larp_hle`'s `placement`: above normal):
/// among equals it waits for its turn behind all of them (2026-12-20). Told from here, as it may not
/// get to run at all before that.
fn before_the_title(thread: &std::thread::JoinHandle<()>) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::{SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    // SAFETY: the thread's own handle, open as long as `thread` is.
    unsafe { SetThreadPriority(thread.as_raw_handle().cast(), THREAD_PRIORITY_HIGHEST) };
}

/// How long the gauge's thread rests after a picture that `took` so long: it never keeps more than a
/// third of one core busy, and a slow processor gets fewer pictures, but steady ones.
fn rest(took: Duration) -> Duration {
    (took * 2).min(Duration::from_millis(150))
}

/// How often the gauge is drawn, for the log: after the first ten seconds of it, then now and then.
#[derive(Default)]
struct Pace {
    since: Option<(Instant, u64)>,
    told: bool,
    pictures: u32,
    work: Duration,
    longest: Duration,
}

impl Pace {
    fn drawn(&mut self, took: Duration, now: Instant) {
        let given = SPEED_GIVEN.load(Ordering::Relaxed);
        let (from, before) = *self.since.get_or_insert((now, given));
        self.pictures += 1;
        self.work += took;
        self.longest = self.longest.max(took);
        let passed = now.duration_since(from);
        if passed < Duration::from_secs(if self.told { 300 } else { 10 }) {
            return;
        }
        let ms = |d: Duration| (d.as_secs_f32() * 10_000.0).round() / 10.0;
        crate::log!(
            "screen: the speedometer: {} pictures of {} readings in {} s, {} ms each, the longest {} ms, at {} lines",
            self.pictures,
            given - before,
            passed.as_secs(),
            ms(self.work / self.pictures),
            ms(self.longest),
            Layout::now().drawn_height(SPEED_OUT_H.load(Ordering::Relaxed)),
        );
        *self = Pace { told: true, ..Pace::default() };
    }
}

/// Draws the newest gauge, unless it is drawn already at this height, and says how long that took.
/// It is kept also when there are newer numbers by then: they come faster than a busy processor
/// draws, and waiting for a picture nothing came after left the gauge standing for seconds
/// (2026-12-19). Not when the gauge was hidden meanwhile, or its size is another now.
fn draw_newest_gauge(painter: &mut gauge::Painter) -> Option<Duration> {
    let out_h = SPEED_OUT_H.load(Ordering::Relaxed);
    if out_h == 0 {
        return None;
    }
    let hidden = SPEED_HIDDEN.load(Ordering::Acquire);
    let (number, g) = held(&SPEED).clone()?;
    let drawn_h = Layout::now().drawn_height(out_h);
    if held(&SPEED_DRAWN).as_ref().is_some_and(|(n, h, _)| *n == number && *h == drawn_h) {
        return None;
    }
    let begun = Instant::now();
    let picture = painter.draw(&g, drawn_h)?;
    let took = begun.elapsed();
    let mut drawn = held(&SPEED_DRAWN);
    let same_size = Layout::now().drawn_height(SPEED_OUT_H.load(Ordering::Relaxed)) == drawn_h;
    if SPEED_HIDDEN.load(Ordering::Acquire) == hidden && same_size {
        *drawn = Some((number, drawn_h, picture));
    }
    Some(took)
}

/// The gauge's distance from the edges, as the minimap's from the lower left (at 1440p).
const EDGE_X: f32 = 42.7;
const EDGE_Y: f32 = 37.3;
/// Where the gauge begins beside the minimap, which ends at 598, with room for what the map shows on its
/// edge (at 1440p).
const BESIDE_MAP: f32 = 626.0;
/// What a race shows in the corner, from the gauge's bottom line up, with room to spare (at 1440p;
/// the lap, the place and the time are 254 tall).
const RACE_TALL: f32 = 300.0;
/// Between the menu and the gauge when the menu goes beside it (at 1440p).
const MENU_GAP: f32 = 16.0;

/// The line the bottom of the gauge sits on, on an output `height` tall.
fn gauge_bottom(height: u32, l: Layout) -> f32 {
    let k = height as f32 / 1440.0;
    match l.spot {
        Spot::RightMiddle => ((height as f32 + l.column().1 * l.drawn_scale(height)) / 2.0).round(),
        Spot::LowerRight | Spot::LowerMiddle | Spot::LowerLeft | Spot::BesideMap => height as f32 - (EDGE_Y * k).round(),
    }
}

/// The left edge of a picture `w` wide in the gauge's column.
fn column_x(width: u32, w: u32, height: u32, l: Layout) -> f32 {
    let k = height as f32 / 1440.0;
    match l.spot {
        Spot::LowerMiddle => (width as f32 - w as f32) / 2.0,
        Spot::LowerRight | Spot::RightMiddle => width as f32 - w as f32 - (EDGE_X * k).round(),
        Spot::LowerLeft => (EDGE_X * k).round(),
        Spot::BesideMap => (BESIDE_MAP * k).round(),
    }
}

/// Where the speedometer of `size` goes on an output `width` x `height`: by default the lower
/// right corner, as far from the edges as the minimap is from the lower left (43 and 37 pixels at
/// 1440p).
fn speed_at((width, height): (u32, u32), (w, h): (u32, u32), l: Layout) -> (u32, u32) {
    let x = column_x(width, w, height, l);
    let y = gauge_bottom(height, l) - h as f32;
    (x.max(0.0).round() as u32, y.max(0.0).round() as u32)
}

/// Where the mod's small menu of `size` goes: in the gauge's column, its bottom just
/// above the tallest gauge (1050 of 1440 lines at the normal size in the corner). Where that
/// leaves no room (the gauge at the side's middle, or large), beside the gauge on its left (on its right
/// from the lower left corner).
fn gauge_menu_at((width, height): (u32, u32), (w, h): (u32, u32), l: Layout) -> (u32, u32) {
    let (k, s) = (height as f32 / 1440.0, l.drawn_scale(height));
    let bottom = gauge_bottom(height, l);
    let (wide, tall) = l.column();
    let top = (bottom - tall * s).round() - h as f32;
    let edge = (EDGE_Y * k).round();
    if top >= edge {
        return (column_x(width, w, height, l).max(0.0).round() as u32, top as u32);
    }
    let column = column_x(width, (wide * s).round() as u32, height, l);
    let x = if matches!(l.spot, Spot::LowerLeft | Spot::BesideMap) { column + (wide * s).round() + MENU_GAP * k } else { column - MENU_GAP * k - w as f32 };
    let y = (bottom - h as f32).max(edge);
    (x.max(0.0).round() as u32, y.round() as u32)
}

/// A picture in an upload buffer: its rows, and its glass's behind them.
struct Prepared {
    buffer: ID3D12Resource,
    pitch: u32,
    size: [u32; 2],
}

/// What was last drawn for an output: its size and format, the number of what is in the buffer.
struct Own {
    output: ([u32; 2], DXGI_FORMAT),
    number: u64,
    picture: Option<Prepared>,
}

/// The menu's and the gauge's.
static OWN: [Mutex<Option<Own>>; 2] = [const { Mutex::new(None) }; 2];
const MENU: usize = 0;
const GAUGE: usize = 1;

fn prepare(host: &Host, picture: &gauge::Rgba) -> Option<Prepared> {
    let pitch = u64::from(picture.width) * 4;
    let rows = (pitch * u64::from(picture.height)) as usize;
    if picture.pixels.len() * 4 != rows || picture.glass.len() * 4 != rows {
        return None;
    }
    let (buffer, data) = host.upload_buffer(2 * rows as u64)?;
    // SAFETY: the new mapped buffer holds the picture's rows, `pitch` bytes each, and as many of
    // its glass behind them; nothing reads it yet.
    unsafe {
        std::ptr::copy_nonoverlapping(picture.pixels.as_ptr().cast::<u8>(), data, rows);
        std::ptr::copy_nonoverlapping(picture.glass.as_ptr().cast::<u8>(), data.add(rows), rows);
    }
    Some(Prepared { buffer, pitch: pitch as u32, size: [picture.width, picture.height] })
}

/// Records the menu, and with `gauge_too` the gauge, into `back` (a copy destination of `width` x
/// `height` pixels, left so): the gauge stepped aside for what the game shows ([`aside`]). The
/// buffers drawn from, which the caller keeps until the list has run.
pub(crate) fn record(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    gauge_too: bool,
) -> Vec<ID3D12Resource> {
    let out = ([width, height], format);
    let gauge = (gauge_too && gauge_shown()).then(|| record_gauge(host, list, back, out, aside::step(Instant::now(), height, gauge_bottom(height, Layout::now()) / height as f32))).flatten();
    let menu = menu_shown().then(|| record_menu(host, list, back, out)).flatten();
    gauge.into_iter().chain(menu).collect()
}

/// Records the gauge alone into `back` right after vodka put the picture there and before it draws
/// the game's interface over it (`present::copy_resource`). As [`record`] otherwise.
pub(crate) fn record_gauge_under(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Option<ID3D12Resource> {
    record_gauge(host, list, back, ([width, height], format), aside::step(Instant::now(), height, gauge_bottom(height, Layout::now()) / height as f32))
}

/// What is kept for `output` in `slot`, empty for another one than the last.
fn kept(slot: &mut Option<Own>, output: ([u32; 2], DXGI_FORMAT)) -> &mut Own {
    if slot.as_ref().is_some_and(|o| o.output != output) {
        *slot = None;
    }
    slot.get_or_insert(Own { output, number: 0, picture: None })
}

fn record_menu(host: &Host, list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, output: ([u32; 2], DXGI_FORMAT)) -> Option<ID3D12Resource> {
    let ([width, height], format) = output;
    let mut slot = held(&OWN[MENU]);
    let own = kept(&mut slot, output);
    let fresh = held(&LIST).as_ref().filter(|(n, _)| *n != own.number).cloned();
    if let Some((number, menu)) = fresh
        && let Some(picture) = gauge::render_menu(&menu, Layout::now().drawn_height(height))
    {
        own.picture = Some(prepare(host, &picture)?);
        own.number = number;
    }
    let picture = own.picture.as_ref()?;
    let at = gauge_menu_at((width, height), picture.size.into(), Layout::now());
    put(host, list, back, format, [width, height], picture, at, aside::Way::default(), MENU)
}

fn record_gauge(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    output: ([u32; 2], DXGI_FORMAT),
    way: aside::Way,
) -> Option<ID3D12Resource> {
    let ([width, height], format) = output;
    let mut slot = held(&OWN[GAUGE]);
    let own = kept(&mut slot, output);
    // Drawn on its own thread whenever the reading changes: some milliseconds the present does not
    // wait for.
    SPEED_OUT_W.store(width, Ordering::Relaxed);
    if SPEED_OUT_H.swap(height, Ordering::Relaxed) != height {
        wake_gauge_drawer();
    }
    let (number, drawn_h, picture) = held(&SPEED_DRAWN).clone()?;
    if number != own.number {
        if drawn_h != Layout::now().drawn_height(height) {
            return None;
        }
        own.picture = Some(prepare(host, &picture)?);
        own.number = number;
    }
    let picture = own.picture.as_ref()?;
    if way.gone() {
        return None;
    }
    let (x, y) = speed_at((width, height), picture.size.into(), Layout::now());
    // Above what a race or a call shows (from the lower right corner only, and only as high as there
    // is room), unless the small menu stands there.
    let lift = if way.lift > 0.0 && !menu_shown() { ((way.lift * height as f32).round() as u32).min(lift_room(y, height, Layout::now())) } else { 0 };
    put(host, list, back, format, [width, height], picture, (x, y.saturating_sub(lift)), way, GAUGE)
}

#[allow(clippy::too_many_arguments)]
fn put(
    host: &Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    out: [u32; 2],
    picture: &Prepared,
    at: (u32, u32),
    way: aside::Way,
    slot: usize,
) -> Option<ID3D12Resource> {
    if picture.size[0] > out[0] || picture.size[1] > out[1] {
        return None;
    }
    let painted = glass::Painted { buffer: &picture.buffer, pitch: picture.pitch, size: picture.size };
    let how = glass::Drawn { fade: way.fade, all: way.all, day: day_now(Instant::now()) };
    glass::draw(host, list, back, format, out, &painted, at.into(), how, slot).then(|| picture.buffer.clone())
}

/// One test at a time shows a gauge.
#[cfg(test)]
pub(crate) static ONE_GAUGE: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use gauge::{Gauge, Hint, ENGINE_ON};
    use crate::draw::{ListKind, ListRow};

    const SCREENS: [(u32, u32); 9] =
        [(1280, 720), (1920, 1080), (1920, 1200), (2560, 1080), (2560, 1440), (3440, 1440), (3840, 1600), (3840, 2160), (5120, 1440)];
    const SPOTS: [Spot; 5] = [Spot::LowerRight, Spot::LowerMiddle, Spot::RightMiddle, Spot::LowerLeft, Spot::BesideMap];
    const SIZES: [f32; 4] = [0.8, 1.0, 1.25, 1.5];

    /// The tallest gauge: a car with the revs strip and a two-row key panel.
    fn tallest() -> Gauge {
        let hint = |k: &str, icon: &str| Hint { keys: vec![k.into()], icon: icon.into(), on: Some(false), label: icon.into() };
        Gauge {
            kind: 2, kmh: 187, top_kmh: 296, height_m: None, altitude_m: 4, climb_dm: 0, heading: 245, gear: Some(5), rpm: Some(5400), redline: 7200,
            flags: ENGINE_ON, name: "Banshee".into(),
            keys: vec![hint("H", "lights"), hint("1", "highbeam"), hint("2", "hazard"), hint("3", "windows"), hint("4", "trunk"), hint("5", "hood"), hint("6", "lock"), hint("7", "engine")],
            ..Gauge::default()
        }
    }

    fn menu() -> ListMenu {
        let row = |label: &str| ListRow { label: label.into(), detail: String::new(), kind: ListKind::Action, key: String::new(), icon: String::new() };
        let labels = ["Speedometer", "Key panel", "Units", "Position", "Size", "High beams", "Hazard lights", "Windows", "Trunk", "Hood", "Lock doors", "Engine"];
        ListMenu {
            title: "Speedometer".into(),
            rows: labels.iter().map(|l| row(l)).collect(),
            highlighted: Some(0),
            total: labels.len(),
            description: "Where the speedometer and this menu sit on the screen.".into(),
            keys: vec![("Enter".into(), "select".into()), ("Tab".into(), "set key".into()), ("F4".into(), "close".into())],
            ..ListMenu::default()
        }
    }

    /// New numbers all the time, faster than they can be drawn: the gauge keeps up all the same, and
    /// what it shows once it is hidden is nothing (2026-12-19: it stood still for seconds).
    #[test]
    fn the_gauge_moves_while_the_numbers_do() {
        let _one = held(&ONE_GAUGE);
        SPEED_OUT_H.store(2160, Ordering::Relaxed);
        let from = Instant::now();
        let (mut kmh, mut seen, mut last) = (0, Vec::new(), from);
        while from.elapsed() < Duration::from_secs(3) {
            kmh = (kmh + 1) % 290;
            show_gauge(Gauge { kmh, rpm: Some(1000 + kmh * 20), ..tallest() });
            std::thread::sleep(Duration::from_micros(500));
            let number = held(&SPEED_DRAWN).as_ref().map(|d| d.0);
            if number.is_some() && seen.last() != Some(&number) {
                seen.push(number);
                last = Instant::now();
            }
        }
        println!("{} pictures of {kmh}+ readings in 3 s", seen.len());
        assert!(seen.len() >= 6, "only {} pictures in 3 s", seen.len());
        assert!(last.elapsed() < Duration::from_millis(1000), "it stopped");
        hide_speed();
        std::thread::sleep(Duration::from_millis(400));
        assert!(held(&SPEED_DRAWN).is_none(), "an old picture after it was hidden");
        SPEED_OUT_H.store(0, Ordering::Relaxed);
    }

    /// What one picture costs, the standard gauge with its keys (with --nocapture): the first, and
    /// those after it.
    #[test]
    fn what_a_picture_costs() {
        for height in [1080, 1440, 2160] {
            let g = |kmh| Gauge { kmh, rpm: Some(1000 + 30 * kmh), ..tallest() };
            let mut painter = gauge::Painter::default();
            let from = Instant::now();
            assert!(painter.draw(&g(60), height).is_some());
            let first = from.elapsed();
            let from = Instant::now();
            for kmh in 61..161 {
                assert!(painter.draw(&g(kmh), height).is_some());
            }
            println!("{height} lines: the first {:.1} ms, then {:.2} ms a picture", first.as_secs_f32() * 1000.0, from.elapsed().as_secs_f32() * 10.0);
        }
    }

    #[test]
    fn the_gauges_thread_rests_twice_as_long_as_it_works() {
        assert_eq!(rest(Duration::from_millis(4)), Duration::from_millis(8));
        assert_eq!(rest(Duration::from_secs(1)), Duration::from_millis(150));
    }

    #[test]
    fn the_layout_word_reads_back() {
        assert_eq!(Layout::from_word(0), Layout { spot: Spot::LowerRight, size: 1.0, style: 0, route: false });
        assert_eq!(Layout::from_word(1 | 125 << 8), Layout { spot: Spot::LowerMiddle, size: 1.25, style: 0, route: false });
        assert_eq!(Layout::from_word(2 | 80 << 8), Layout { spot: Spot::RightMiddle, size: 0.8, style: 0, route: false });
        // Unknown places and sizes out of range: the defaults.
        assert_eq!(Layout::from_word(9 | 250 << 8), Layout { spot: Spot::LowerRight, size: 1.0, style: 0, route: false });
        assert_eq!(Layout::from_word(150 << 8).drawn_height(1080), 1620);
        assert_eq!(Layout::from_word(1 << 24 | 2 << 16 | 100 << 8 | 1), Layout { spot: Spot::LowerMiddle, size: 1.0, style: gauge::DASHBOARD, route: true });
        assert_eq!(Layout::from_word(100 << 8 | 3), Layout { spot: Spot::LowerLeft, size: 1.0, style: 0, route: false });
        assert_eq!(Layout::from_word(100 << 8 | 4), Layout { spot: Spot::BesideMap, size: 1.0, style: 0, route: false });
    }

    #[test]
    fn the_default_layout_is_the_old_corner() {
        let l = Layout::from_word(0);
        for (width, height) in SCREENS {
            let small = Gauge { keys: Vec::new(), rpm: None, ..tallest() };
            let pictures = [gauge::render(&tallest(), height), gauge::render(&small, height), gauge::render_menu(&menu(), height)];
            for p in pictures.into_iter().map(|p| p.expect("drawn")) {
                let (w, h) = (p.width, p.height);
                let k = height as f32 / 1440.0;
                let (mx, my) = ((42.7 * k).round() as u32, (37.3 * k).round() as u32);
                assert_eq!(speed_at((width, height), (w, h), l), (width - w - mx, height - h - my), "{width}x{height}");
                let bottom = (1052.7 * k).round() as u32;
                assert_eq!(gauge_menu_at((width, height), (w, h), l), (width - w - mx, bottom - h), "{width}x{height}");
            }
        }
    }

    #[test]
    fn every_place_and_size_fits_on_screen_apart() {
        let m = menu();
        let strip = gauge::route::Directions { color: 0x40_E0D0, left: "12.4 km".into(), turn: Some((90, "850 m".into())) };
        let styles = (0..=gauge::WINDSHIELD).flat_map(|style| {
            let strip = strip.clone();
            [2, 11, 16].map(move |kind| Gauge { style, kind, route: (kind != 16).then(|| strip.clone()), ..tallest() })
        });
        for (g, (width, height)) in styles.flat_map(|g| SCREENS.map(|s| (g.clone(), s))) {
            for size in SIZES {
                for spot in SPOTS {
                    let l = Layout { spot, size, style: g.style, route: g.route.is_some() };
                    let g = Gauge { left: matches!(spot, Spot::LowerLeft | Spot::BesideMap), ..g.clone() };
                    let at = l.drawn_height(height);
                    let gp = gauge::render(&g, at).expect("gauge drawn");
                    let mp = gauge::render_menu(&m, at).expect("menu drawn");
                    let (gx, gy) = speed_at((width, height), (gp.width, gp.height), l);
                    let (mx, my) = gauge_menu_at((width, height), (mp.width, mp.height), l);
                    let case = format!("{width}x{height} {spot:?} {size}: gauge {gx},{gy} {}x{}, menu {mx},{my} {}x{}", gp.width, gp.height, mp.width, mp.height);
                    assert!(gx + gp.width <= width && gy + gp.height <= height, "gauge off screen: {case}");
                    assert!(mx + mp.width <= width && my + mp.height <= height, "menu off screen: {case}");
                    let apart = mx + mp.width <= gx || gx + gp.width <= mx || my + mp.height <= gy || gy + gp.height <= my;
                    assert!(apart, "menu over the gauge: style {} kind {} {case}", g.style, g.kind);
                }
            }
        }
    }

    /// With GAUGE_PREVIEW_DIR set: whole screens at half size (`plass-<w>x<h>-<spot>-<size>.rgba`,
    /// width and height as two little-endian u32, then RGBA rows), the gauge and the menu laid in.
    #[test]
    fn layout_preview() {
        let Ok(dir) = std::env::var("GAUGE_PREVIEW_DIR") else { return };
        let (g, m) = (tallest(), menu());
        let cases = [
            ((1920, 1080), Spot::LowerRight, 1.0), ((1920, 1080), Spot::LowerMiddle, 1.0), ((1920, 1080), Spot::RightMiddle, 1.0),
            ((1920, 1080), Spot::LowerRight, 1.5), ((1920, 1080), Spot::RightMiddle, 1.5), ((3840, 2160), Spot::LowerRight, 0.8),
            ((3440, 1440), Spot::LowerRight, 1.0), ((3440, 1440), Spot::LowerMiddle, 1.25), ((5120, 1440), Spot::RightMiddle, 1.0),
            ((1920, 1080), Spot::LowerLeft, 1.0), ((2560, 1440), Spot::LowerLeft, 1.5), ((2560, 1440), Spot::BesideMap, 1.0),
        ];
        for ((width, height), spot, size) in cases {
            let l = Layout { spot, size, style: 0, route: false };
            let g = Gauge { left: matches!(spot, Spot::LowerLeft | Spot::BesideMap), ..g.clone() };
            let at = l.drawn_height(height);
            let mut screen = vec![[38u8, 42, 50, 255]; (width * height) as usize];
            for (p, (x, y)) in [
                (gauge::render(&g, at).expect("drawn"), None),
                (gauge::render_menu(&m, at).expect("drawn"), Some(())),
            ]
            .map(|(p, menu)| {
                let xy = if menu.is_some() { gauge_menu_at((width, height), (p.width, p.height), l) } else { speed_at((width, height), (p.width, p.height), l) };
                (p, xy)
            }) {
                for row in 0..p.height {
                    for col in 0..p.width {
                        let s = p.pixels[(row * p.width + col) as usize];
                        let d = &mut screen[((y + row) * width + x + col) as usize];
                        let a = s[3] as u32;
                        for c in 0..3 {
                            d[c] = ((s[c] as u32 * a + d[c] as u32 * (255 - a)) / 255) as u8;
                        }
                    }
                }
            }
            let (hw, hh) = (width / 2, height / 2);
            let mut bytes = Vec::with_capacity(8 + (hw * hh * 4) as usize);
            bytes.extend_from_slice(&hw.to_le_bytes());
            bytes.extend_from_slice(&hh.to_le_bytes());
            for y in 0..hh {
                for x in 0..hw {
                    bytes.extend_from_slice(&screen[(2 * y * width + 2 * x) as usize]);
                }
            }
            let name = format!("plass-{width}x{height}-{spot:?}-{}.rgba", (size * 100.0) as u32);
            std::fs::write(std::path::Path::new(&dir).join(name), bytes).expect("written");
        }
    }
}

/// Whether the pictures are HDR10 (PQ, BT.2020; the swap chain's colour space says).
pub(crate) fn hdr_active() -> bool {
    present::pq()
}

/// The HDR paper white in nits: `LARP_HDR_PAPER_WHITE` (vodka's own switch), else vodka's default.
pub(crate) fn paper_white() -> f32 {
    static NITS: OnceLock<f32> = OnceLock::new();
    *NITS.get_or_init(|| {
        std::env::var("LARP_HDR_PAPER_WHITE").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map_or(150.0, |v| v.clamp(80.0, 500.0))
    })
}
