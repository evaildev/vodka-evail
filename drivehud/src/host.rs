//! DriveHUD's host part: the small menu's keys and the gauge's readings. The DriveHUD mod (the
//! zrox speedometer, linked into the game by `game.rs`) runs in the game and talks over a shared
//! page (`0x5A52_4F58_0000`, version 2: the host draws): this part gives it the menu key (F3, or
//! the one picked on the menu's Menu key row, kept as the `Menu key = ...` line of
//! `evail-keys.ini`) and, while its menu is open, the arrows, Enter, Escape, Backspace, letters and
//! digits, and the pad's d-pad, A, B and shoulders; the game then gets pads at rest and no keys
//! (`input.rs`). Tab on a row asks for a key that runs that row from then on with the menu closed
//! (the game does not get that key; a key the game has in bindings.ini is asked about first):
//! `evail-keys.ini` in the play folder keeps them (an older `evail-taster.ini` is still used). A
//! play folder without either gets the vehicle rows on the digits 1-7 that bindings.ini leaves
//! free. What the menu shows comes back as text on the page and is drawn by `crate::screen`.
//! (Up to v1.3.3 this was vodka's `gameinput/evail.rs`, inside a patched vodka.exe.)

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::draw::{ListKind, ListMenu, ListRow};
use crate::screen::aside::Held;
use crate::input::{A, B, DPAD_DOWN as DOWN, DPAD_LEFT, DPAD_UP as UP, LEFT_SHOULDER, RIGHT_SHOULDER, RIGHT_THUMB as RIGHT_STICK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};


// ---- The shared page (the trainer's `pad_share`) ------------------------

const PAGE: usize = 0x5A52_4F58_0000;
const PAGE_SIZE: usize = 0x1_0000;
const MAGIC: u32 = 0x5A52_4F58;
const VERSION: usize = 4;
const MENU_OPEN: usize = 12;
const HEARTBEAT: usize = 16;
const RING_HEAD: usize = 32;
const RING_TAIL: usize = 36;
const RING: usize = 64;
const RING_LEN: u32 = 64;
const PATH_SEQ: usize = 320;
const PATH_ACK: usize = 324;
const PATH_LEN: usize = 328;
const PATH_TEXT: usize = 512;
const PATH_MAX: usize = 1024;
const VIEW_SEQ: usize = 2048;
const VIEW_LEN: usize = 2052;
const VIEW_TEXT: usize = 2056;
const VIEW_MAX: usize = PAGE_SIZE - VIEW_TEXT;
// The speedometer (2026-12-14, zrox `pad_share::write_speed`): a count the trainer raises at each
// write, 1 in a vehicle with the speedometer on, and the speed in cm/s.
const SPEED_BEAT: usize = 1600;
const SPEED_SHOW: usize = 1604;
const SPEED_CMS: usize = 1608;
// Second version (2026-12-14, zrox `pad_share::write_reading`): what the vehicle is and does.
const SPEED_KIND: usize = 1612;
const SPEED_TOP: usize = 1616;
const SPEED_HEIGHT: usize = 1620;
const SPEED_ALT: usize = 1624;
const SPEED_CLIMB: usize = 1628;
const SPEED_HEADING: usize = 1632;
const SPEED_GEAR: usize = 1636;
// Gear and revs (2026-12-14 evening, found by test drives): the engine's speed in whole rpm
// (u32::MAX unknown) and its redline (rpm, 0 unknown; an older Evail leaves it 0).
const SPEED_RPM: usize = 1640;
const SPEED_FLAGS: usize = 1644;
const SPEED_NAME_LEN: usize = 1648;
const SPEED_NAME: usize = 1652;
const SPEED_NAME_MAX: usize = 64;
// The key panel (2026-12-14): the vehicle functions on (the trainer's functions.rs bits).
const SPEED_FUNCS: usize = 1716;
const SPEED_REDLINE: usize = 1720;
/// How the trainer's menu is drawn (zrox `speedo::menu_look`): 0 Evail's list at the left, 1 Evail
/// Speedometer's small menu above the gauge. Written before each heartbeat (2026-12-15).
const MENU_LOOK: usize = 1724;
/// Evail Speedometer's place and size (zrox `speedo::layout`, 2026-12-15): the place in the low
/// byte, the size in percent in the next; 0 (a trainer without them) the defaults.
const LAYOUT: usize = 1728;
/// The game's clock (zrox `runtime::clock_word`, 2026-12-16): the minutes since its midnight and
/// one, 0 from a trainer that does not say.
const CLOCK: usize = 1732;
/// An aircraft's pitch and roll (zrox `speedo::attitude`, 2026-12-18): hundredths of a degree,
/// `i32::MIN` unknown.
const ATT_PITCH: usize = 1736;
const ATT_ROLL: usize = 1740;
/// The GPS route (zrox `speedo::directions`, 2026-12-18): 1 while there is one, its colour
/// (0xRRGGBB), the metres left, the next turn in degrees (i32, left positive, 0 none) and the
/// metres to it.
const NAV_SHOW: usize = 1744;
const NAV_COLOR: usize = 1748;
const NAV_LEFT: usize = 1752;
const NAV_TURN: usize = 1756;
const NAV_TURN_AT: usize = 1760;
/// The dashboard's meters (zrox `speedo::meters`, 2026-12-22): the petrol, the engine and the
/// nitrous in percent and one (0: none), a byte each, and bit 24 while the nitrous is on.
const METERS: usize = 1764;
/// To the mod: what runs beside DriveHUD (`beside`): bit 0 x3GPS, bit 1 its arrows on the road.
const BESIDE: usize = 1772;
/// Where the gauge cannot see what the game shows in its corner (2026-12-23, zrox `speedo::corner`): to
/// the mod, the corner's left edge in ten-thousandths of the width (0: not now), and from it, the upper
/// edge of what is there in ten-thousandths of the height (0: nothing).
const CORNER_ASK: usize = 1776;
const CORNER_TOP: usize = 1780;
/// The hazard lights' bit in [`SPEED_FUNCS`], and half their blink.
const HAZARD: u32 = 2;
const BLINK: Duration = Duration::from_millis(420);
/// When the title's map has its day colours, in minutes since midnight (seen in the game).
const MAP_DAY: std::ops::Range<u32> = 7 * 60 + 15..19 * 60 + 30;
/// d-pad left held this long: the game's vehicle menu is open (a tap changes the station).
const VEHICLE_MENU_HOLD: Duration = Duration::from_millis(250);
/// d-pad up held this long: the choices of what to say come up.
const TALK_HOLD: Duration = Duration::from_millis(150);
/// What one can say to somebody shows while d-pad up is held, and goes this long after.
const TALK_LINGERS: Duration = Duration::from_millis(500);
/// The speedometer's count stood still this long: hidden (a load, the pause menu).
const SPEED_STALE: Duration = Duration::from_millis(1000);
const INPUT_KEY: u32 = 0;
const INPUT_TOGGLE: u32 = 1;
/// Between the labels of a menu path.
const SEP: char = '\u{1f}';

/// The trainer is in and the page made.
static ON: AtomicBool = AtomicBool::new(false);
/// The play folder's `evail-keys.ini` (or its older `evail-taster.ini`).
static KEYS_FILE: OnceLock<PathBuf> = OnceLock::new();
/// The key that opens and closes the menu: F3, or the one the `Menu key = ...` line of
/// `evail-keys.ini` names (F4 until v1.3.1, which other mods' menus use too).
static MENU_KEY: AtomicU8 = AtomicU8::new(F3);

fn menu_vk() -> u8 {
    MENU_KEY.load(Ordering::Relaxed)
}

fn word(offset: usize) -> &'static AtomicU32 {
    // SAFETY: only called with `ON` set: the page is committed read-write for the life of the
    // process, and `offset` is inside it.
    unsafe { &*((PAGE + offset) as *const AtomicU32) }
}

/// The page is made (by `game.rs`): starts the host part. `play` is the play folder (where
/// bindings.ini is).
pub fn start(play: &std::path::Path) {
    ON.store(true, Ordering::Release);
    let keys_file = keys_file(play, crate::log::own_folder().as_deref());
    let _ = KEYS_FILE.set(keys_file.clone());
    let bound = load_keys(&keys_file);
    crate::log!("host: {} opens the menu; {} key(s) from {}", key_name(menu_vk()), bound.len(), keys_file.display());
    lock().keys = bound;
}

/// The file the keys are in: `evail-keys.ini` in the play folder or, with the other mods' settings,
/// beside `drivehud.dll`; else the older `evail-taster.ini`; with none of them, the first is made.
fn keys_file(play: &std::path::Path, own: Option<&std::path::Path>) -> PathBuf {
    let first = play.join("evail-keys.ini");
    let others = [own.map(|o| o.join("evail-keys.ini")), Some(play.join("evail-taster.ini"))];
    if first.exists() { first } else { others.into_iter().flatten().find(|p| p.exists()).unwrap_or(first) }
}

/// The play folder: where bindings.ini and evail-keys.ini are, one up from vodka.exe when it sits
/// in a `bin` folder, else beside it.
pub fn play_folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?.to_path_buf();
    let in_bin = bin.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin"));
    Some(if in_bin { bin.parent().map(PathBuf::from).unwrap_or(bin) } else { bin })
}

/// Whether the mod is linked and the page made.
pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

// ---- The page's traffic -----------------------------------------------

fn push(entry: u32) {
    let head = word(RING_HEAD).load(Ordering::Acquire);
    let tail = word(RING_TAIL).load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= RING_LEN {
        return;
    }
    word(RING + 4 * (head % RING_LEN) as usize).store(entry, Ordering::Release);
    word(RING_HEAD).store(head.wrapping_add(1), Ordering::Release);
}

/// Hands the trainer a menu path to run; false while it has not taken the last one.
fn send_path(path: &str) -> bool {
    let seq = word(PATH_SEQ).load(Ordering::Acquire);
    if seq != word(PATH_ACK).load(Ordering::Acquire) {
        return false;
    }
    let bytes = &path.as_bytes()[..path.len().min(PATH_MAX)];
    // SAFETY: inside the page; the trainer reads it only after the sequence moves.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (PAGE + PATH_TEXT) as *mut u8, bytes.len()) };
    word(PATH_LEN).store(bytes.len() as u32, Ordering::Release);
    word(PATH_SEQ).store(seq.wrapping_add(1), Ordering::Release);
    true
}

/// What the menu shows, when it changed since `seen` (its sequence number).
fn read_view(seen: u32) -> Option<(u32, String)> {
    for _ in 0..8 {
        let before = word(VIEW_SEQ).load(Ordering::Acquire);
        if before % 2 == 1 {
            std::hint::spin_loop();
            continue;
        }
        if before == seen {
            return None;
        }
        let len = (word(VIEW_LEN).load(Ordering::Acquire) as usize).min(VIEW_MAX);
        let mut bytes = vec![0u8; len];
        for (i, b) in bytes.iter_mut().enumerate() {
            // SAFETY: inside the page; a torn copy is thrown away below.
            *b = unsafe { std::ptr::read_volatile((PAGE + VIEW_TEXT + i) as *const u8) };
        }
        std::sync::atomic::fence(Ordering::Acquire);
        if word(VIEW_SEQ).load(Ordering::Acquire) == before {
            return Some((before, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    None
}

#[derive(Default, Clone)]
struct View {
    open: bool,
    title: String,
    search: Option<String>,
    position: usize,
    count: usize,
    highlighted: Option<usize>,
    description: String,
    prefix: Vec<String>,
    rows: Vec<(ListKind, String, String)>,
}

fn parse_view(text: &str) -> View {
    let mut v = View::default();
    for line in text.lines() {
        let mut f = line.split('\t');
        let field = |s: Option<&str>| s.unwrap_or("").to_owned();
        match f.next() {
            Some("O") => v.open = f.next() == Some("1"),
            Some("T") => v.title = field(f.next()),
            Some("S") => v.search = Some(field(f.next())),
            Some("C") => {
                v.position = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                v.count = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            }
            Some("H") => v.highlighted = f.next().and_then(|n| n.parse::<i64>().ok()).and_then(|n| usize::try_from(n).ok()),
            Some("D") => v.description = field(f.next()),
            Some("Q") => v.prefix = f.next().unwrap_or("").split(SEP).filter(|l| !l.is_empty()).map(str::to_owned).collect(),
            Some("R") => {
                let kind = match f.next() {
                    Some("s") => ListKind::Submenu,
                    Some("t0") => ListKind::Toggle(false),
                    Some("t1") => ListKind::Toggle(true),
                    _ => ListKind::Action,
                };
                let label = field(f.next());
                let detail = field(f.next());
                v.rows.push((kind, label, detail));
            }
            _ => {}
        }
    }
    v
}

impl View {
    /// The menu path of row `i` of those shown.
    fn path(&self, i: usize) -> Option<String> {
        let (_, label, _) = self.rows.get(i)?;
        let mut all = self.prefix.clone();
        all.push(label.clone());
        Some(all.join(&SEP.to_string()))
    }
}

// ---- Keys ---------------------------------------------------------------

const F3: u8 = 0x72;
const TAB: u8 = 0x09;
const ENTER: u8 = 0x0D;
const ESC: u8 = 0x1B;
const BACKSPACE: u8 = 0x08;
const DELETE: u8 = 0x2E;
/// Keys the menu itself or larp uses, which no row can have (nor the menu key, [`reserved`]).
const RESERVED: [u8; 27] = [
    0x71, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, // F2, and vodka's own: F5 to F8, F9 (panel), F10 (its menu)
    TAB, ENTER, ESC, BACKSPACE, DELETE, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28, // the menu's
    0xBB, 0x6B, 0xBD, 0x6D, // + and - (mouse speed)
    0x10, 0x11, 0x12, 0x5B, 0x5C, // Shift, Ctrl, Alt, the Windows keys
];
/// Whether a row can't have `vk`: the menu key, or one of [`RESERVED`].
fn reserved(vk: u8) -> bool {
    vk == menu_vk() || RESERVED.contains(&vk)
}

/// The name of the key file's line for the menu key, and of the menu's row that changes it.
const MENU_KEY_LINE: &str = "Menu key";

/// For a `Menu key = ...` line: the key it names, or `Some(None)` when the menu can't have that
/// one (one of [`RESERVED`]). `None` for any other line.
fn menu_key_line(line: &str) -> Option<Option<u8>> {
    let (name, key) = line.split_once('=')?;
    name.trim().eq_ignore_ascii_case(MENU_KEY_LINE).then(|| parse_key(key).filter(|vk| !RESERVED.contains(vk)))
}

/// Keys the menu takes while open (the trainer's `Input::from_key`), repeated while held.
const REPEATS: [u8; 4] = [0x26, 0x28, 0x21, 0x22];

const NAMES: [(u8, &str); 27] = [
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (0x13, "Pause"),
    (0x14, "CapsLock"),
    (0x1B, "Esc"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x6A, "Num*"),
    (0x6B, "Num+"),
    (0x6D, "Num-"),
    (0x6E, "NumDel"),
    (0x6F, "Num/"),
    (0xBC, "Comma"),
    (0xBE, "Period"),
    (0xBD, "Minus"),
    (0xBB, "Plus"),
    (0x10, "Shift"),
];

/// The character a key types on this keyboard (Ø on a Norwegian one), if any.
fn typed(vk: u8) -> Option<char> {
    // SAFETY: a plain query.
    let c = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) };
    if c == 0 || c & 0x8000_0000 != 0 {
        return None;
    }
    char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace()).map(capital)
}

/// The capital of `c`, or `c` where that is more than one letter (the German ß would be S here,
/// and its row on the S key after a restart).
fn capital(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// A key's name as the key file can hold it: its number where the name would be read back as
/// another key, or as no key at all (`#` begins a comment there, `=` ends the name).
fn file_name(vk: u8) -> String {
    let name = key_name(vk);
    let read_back = !name.starts_with('#') && !name.contains('=') && parse_key(&name) == Some(vk);
    if read_back { name } else { format!("0x{vk:02X}") }
}

/// A key's name, for the key cap (and the file, see [`file_name`]).
fn key_name(vk: u8) -> String {
    match vk {
        b'0'..=b'9' | b'A'..=b'Z' => char::from(vk).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        _ => match NAMES.iter().find(|(v, _)| *v == vk) {
            Some((_, n)) => (*n).to_owned(),
            None => typed(vk).map(String::from).unwrap_or_else(|| format!("0x{vk:02X}")),
        },
    }
}

fn parse_key(name: &str) -> Option<u8> {
    let name = name.trim();
    let upper = name.to_uppercase();
    if let Some(hex) = upper.strip_prefix("0X") {
        return u8::from_str_radix(hex, 16).ok().filter(|v| *v > 0 && *v < 255);
    }
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let c = capital(c);
        if c.is_ascii_alphanumeric() {
            return Some(c as u8);
        }
        return (0xBA..=0xE2).find(|&vk| typed(vk) == Some(c));
    }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    if let Some(n) = upper.strip_prefix("NUM").and_then(|n| n.parse::<u8>().ok()).filter(|n| *n <= 9) {
        return Some(0x60 + n);
    }
    NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(vk, _)| *vk)
}

const FILE_HEAD: &str = "\
# Evail: the key that opens the menu, and keys for menu rows.
# Menu key: opens and closes the menu. Change it on the menu's own Menu key row, or here
# and start the game again.
# Keys for rows: open the menu, go to a row, press Tab and then the key you want.
# Tab and then Backspace removes the key. You can also write them here:
#   KEY = Page > Row   (the speedometer's menu: KEY = Row)
";

/// The key file's text, however an editor saved it: with or without a byte order mark, as UTF-8 or
/// UTF-16, or in the old Windows letters (where an Ø is one byte; read as UTF-8 the whole file was
/// lost, and the next change wrote an empty one over it).
fn file_text(bytes: &[u8]) -> String {
    if let Some(wide) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = wide.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(t) => t.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Writes `text` to `file` so that a crash in the middle leaves the old one: to a new file beside
/// it first, which then takes its place.
fn write_whole(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    let new = file.with_extension("ini.new");
    let done = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, file));
    if done.is_ok() {
        return done;
    }
    // Held by another program for a moment, or no new files allowed there: straight into it.
    let _ = std::fs::remove_file(&new);
    std::fs::write(file, text)
}

/// Reads the bindings: key, then the menu path (labels split by `>`).
fn load_keys(file: &PathBuf) -> Vec<(u8, String)> {
    let text = match std::fs::read(file) {
        Ok(bytes) => file_text(&bytes),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::log!("host: {} not read: {e}", file.display());
            }
            return Vec::new();
        }
    };
    let mut out: Vec<(u8, String)> = Vec::new();
    // The menu key first, so that no row takes it.
    for (i, line) in text.lines().enumerate() {
        match menu_key_line(line) {
            Some(Some(vk)) => MENU_KEY.store(vk, Ordering::Relaxed),
            Some(None) => crate::log!("host: {} line {}: the menu can't have that key, it stays on {}", file.display(), i + 1, key_name(menu_vk())),
            None => {}
        }
    }
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || menu_key_line(line).is_some() {
            continue;
        }
        let Some((key, path)) = line.split_once('=') else { continue };
        let Some(vk) = parse_key(key).filter(|vk| !reserved(*vk)) else {
            crate::log!("host: {} line {}: no key {:?} for a row", file.display(), i + 1, key.trim());
            continue;
        };
        let labels: Vec<&str> = path.split('>').map(str::trim).filter(|l| !l.is_empty()).collect();
        if labels.is_empty() {
            continue;
        }
        out.retain(|(k, _)| *k != vk);
        out.push((vk, labels.join(&SEP.to_string())));
    }
    out
}

fn save_keys(keys: &[(u8, String)]) -> bool {
    let Some(file) = KEYS_FILE.get() else { return false };
    let mut text = FILE_HEAD.to_owned();
    text.push_str(&format!("{MENU_KEY_LINE} = {}\n", file_name(menu_vk())));
    for (vk, path) in keys {
        text.push_str(&format!("{} = {}\n", file_name(*vk), path.replace(SEP, " > ")));
    }
    match write_whole(file, &text) {
        Ok(()) => true,
        Err(e) => {
            crate::log!("host: {} not written: {e}", file.display());
            false
        }
    }
}

// ---- Each poll ------------------------------------------------------------

#[derive(Default)]
struct State {
    /// The trainer's heartbeat, and when it last moved.
    beat: u32,
    beat_at: Option<Instant>,
    view_seq: u32,
    view: View,
    /// Keys (and pad buttons as keys) held at the last poll.
    held: Vec<u8>,
    /// The game's window had the keyboard at the last poll.
    focused: bool,
    repeat: Option<(u8, Instant)>,
    /// Asking for a key for this row: its path and label.
    binding: Option<(String, String)>,
    /// While asking for a key: one the game has, pressed once; pressed again, the row takes it.
    confirm: Option<u8>,
    note: Option<(String, Instant)>,
    /// [`first_look`] ran, and what it has to say when the menu first opens.
    checked: bool,
    start_note: Option<String>,
    /// Held as the menu closed: the title does not get them until let go.
    swallow: Vec<u8>,
    pad_swallow: u32,
    was_taking: bool,
    shown: Option<ListMenu>,
    keys: Vec<(u8, String)>,
    pending: VecDeque<String>,
    /// The speedometer's count when it last changed, the reading then, and the gauge shown
    /// (None: hidden).
    speed_beat: u32,
    speed_at: Option<Instant>,
    speed_read: Option<crate::draw::gauge::Gauge>,
    speed_shown: Option<crate::draw::gauge::Gauge>,
    /// The game's own keys in the key panel for the vehicle kind shown (looked up once a vehicle;
    /// again after the gauge was hidden, so keys changed on foot show).
    speed_keys: Option<(u32, Vec<crate::draw::gauge::Hint>)>,
    /// Since when d-pad left is held (the game's vehicle menu).
    menu_held: Option<Instant>,
    /// The pad's buttons at the last poll (for [`PAD_CHORD`]).
    pad_before: u32,
    /// Left, or the pad's d-pad left, is held (the game's vehicle menu).
    left_held: bool,
    /// The pad's d-pad up, or its keys, is held (what one can say to somebody), and since when and
    /// until when that shows.
    up_held: bool,
    talk_held: Option<Instant>,
    talk_until: Option<Instant>,
    /// The menu was last worked from a pad: its bottom line shows the pad's buttons.
    pad_used: bool,
    /// A pad's button came once (said in the log).
    pad_seen: bool,
    /// x3GPS, looked for now and then, and what was last found.
    beside: crate::beside::Beside,
    found: crate::beside::Found,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

struct Guard(std::sync::MutexGuard<'static, Option<State>>);
impl std::ops::Deref for Guard {
    type Target = State;
    fn deref(&self) -> &State {
        self.0.as_ref().unwrap()
    }
}
impl std::ops::DerefMut for Guard {
    fn deref_mut(&mut self) -> &mut State {
        self.0.as_mut().unwrap()
    }
}

fn lock() -> Guard {
    let mut g = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if g.is_none() {
        *g = Some(State::default());
    }
    Guard(g)
}

/// The trainer's heartbeat stood still this long: it is not running (a load, a pause).
const STALE: Duration = Duration::from_millis(1500);
const REPEAT_FIRST: Duration = Duration::from_millis(350);
const REPEAT_NEXT: Duration = Duration::from_millis(90);
const NOTE_FOR: Duration = Duration::from_secs(3);

/// Pad buttons that work the menu, as the keys they stand for.
const PAD_KEYS: [(u32, u8); 6] = [(UP, 0x26), (DOWN, 0x28), (A, ENTER), (B, ESC), (LEFT_SHOULDER, 0x21), (RIGHT_SHOULDER, 0x22)];

/// The pad's menu key (2026-12-15): the right stick held in, then d-pad down. The title has the
/// stick as look behind and d-pad down as the objective, so neither does harm; from the press that
/// makes the chord the title gets neither until both are let go.
const PAD_CHORD: u32 = RIGHT_STICK | DOWN;

/// Whether `buttons` make the pad's menu key now: d-pad down pressed with the stick held in
/// already at the last poll (`before`). The other way round, d-pad down held and then the stick,
/// is the game's own: it sets the objective as the destination (GitHub issue #5).
fn chord_pressed(before: u32, buttons: u32) -> bool {
    buttons & PAD_CHORD == PAD_CHORD && before & PAD_CHORD == RIGHT_STICK
}

/// One poll (every 8 ms, on DriveHUD's own thread): the menu key, the menu's keys while it is open
/// (then the game gets a pad at rest and no keys) and the rows' keys while it is closed.
pub fn poll() {
    if !ON.load(Ordering::Acquire) {
        return;
    }
    crate::input::hook_sdl();
    crate::input::hook_xinput_late();
    let focused = crate::input::focused();
    let keys = if focused { crate::input::keys() } else { Vec::new() };
    let (pad_buttons, left_y) = crate::input::pad();
    let now = Instant::now();
    let menu = menu_vk();
    let mut s = lock();
    let beat = word(HEARTBEAT).load(Ordering::Acquire);
    if beat != s.beat || s.beat_at.is_none() && beat != 0 {
        s.beat = beat;
        s.beat_at = Some(now);
    }
    let alive = s.beat_at.is_some_and(|t| now.duration_since(t) < STALE);
    if let Some((seq, text)) = read_view(s.view_seq) {
        s.view_seq = seq;
        s.view = parse_view(&text);
    }
    // While no picture reaches DriveHUD, a menu could not be seen: the keys stay the game's.
    let open = alive && word(MENU_OPEN).load(Ordering::Acquire) != 0 && s.view.open && !crate::screen::present::silent();
    if alive && !s.checked {
        s.checked = true;
        first_look(&mut s);
    }
    if open && let Some(text) = s.start_note.take() {
        s.note = Some((text, now + Duration::from_secs(12)));
    }

    // What is held: the keys, and the pads' menu buttons as keys.
    let mut held: Vec<u8> = keys.clone();
    for (bit, vk) in PAD_KEYS {
        if pad_buttons & bit != 0 {
            held.push(vk);
        }
    }
    if left_y > 0.5 {
        held.push(0x26);
    }
    if left_y < -0.5 {
        held.push(0x28);
    }
    held.sort_unstable();
    held.dedup();
    // What is held as the window gets the keyboard back was pressed in another one.
    let back = focused && !s.focused;
    s.focused = focused;
    let pressed: Vec<u8> = held.iter().copied().filter(|vk| !s.held.contains(vk) && !(back && keys.contains(vk))).collect();
    s.held = held.clone();
    s.left_held = keys.contains(&0x25) || pad_buttons & DPAD_LEFT != 0;
    s.up_held = !open && (pad_buttons & UP != 0 || !keys.is_empty() && crate::bindings::now().holds("DpadUp", &keys));
    let shift = held.iter().any(|vk| matches!(vk, 0x10 | 0xA0 | 0xA1));
    crate::screen::set_gauge_layout(word(LAYOUT).load(Ordering::Acquire));
    crate::screen::set_gauge_day(word(CLOCK).load(Ordering::Acquire).checked_sub(1).is_some_and(|m| MAP_DAY.contains(&m)));

    // The pad's chord: its d-pad down is not the menu's Down, and the game gets neither button
    // until they are let go.
    let chord = alive && chord_pressed(s.pad_before, pad_buttons);
    let pad_new = pad_buttons & !s.pad_before;
    s.pad_before = pad_buttons;
    if chord {
        s.pad_swallow |= PAD_CHORD;
    }
    if pad_new != 0 && !s.pad_seen {
        s.pad_seen = true;
        crate::log!("input: a controller's buttons come");
    }
    // The menu's bottom line follows what was pressed last: a pad button or a key.
    if chord || pad_new != 0 {
        s.pad_used = true;
    } else if keys.iter().any(|k| pressed.contains(k)) {
        s.pad_used = false;
    }
    // Not with Alt: the graphics driver's overlay has its own Alt + F keys.
    let alt = held.iter().any(|vk| matches!(vk, 0x12 | 0xA4 | 0xA5));
    if (pressed.contains(&menu) && !alt || chord) && alive {
        push(INPUT_TOGGLE << 16);
        s.binding = None;
    }

    if open {
        for &vk in pressed.iter().filter(|&&vk| vk != menu && !(chord && vk == 0x28)) {
            menu_key(&mut s, vk, shift, now);
        }
        // Up, Down, Page Up and Page Down repeat while held.
        match s.repeat {
            Some((vk, at)) if held.contains(&vk) => {
                if now >= at {
                    push(INPUT_KEY << 16 | u32::from(vk));
                    s.repeat = Some((vk, now + REPEAT_NEXT));
                }
            }
            _ => s.repeat = None,
        }
        s.was_taking = true;
        crate::input::keep(true, &[], 0);
    } else {
        if s.was_taking {
            // Closed: what is still held (the Escape or Enter that closed it) stays ours.
            s.was_taking = false;
            s.swallow = held.clone();
            s.pad_swallow = pad_buttons;
            s.repeat = None;
            s.binding = None;
        }
        // The rows' keys; not with Alt or the Windows key, which make them Windows' or the graphics
        // driver's (Win + 1 is the first program of the taskbar).
        let windows = held.iter().any(|vk| matches!(vk, 0x5B | 0x5C));
        let fired: Vec<(u8, String)> = s.keys.iter().filter(|(k, _)| alive && !alt && !windows && pressed.contains(k)).cloned().collect();
        for (vk, path) in fired {
            crate::log!("host: {} runs {}", key_name(vk), path.replace(SEP, " > "));
            s.pending.push_back(path);
        }
        s.swallow.retain(|vk| held.contains(vk));
        s.pad_swallow &= pad_buttons;
        let mut kept: Vec<u8> = s.keys.iter().map(|(k, _)| *k).collect();
        kept.extend_from_slice(&s.swallow);
        kept.push(menu);
        crate::input::keep(false, &kept, s.pad_swallow);
    }
    while let Some(path) = s.pending.front() {
        if !send_path(path) {
            break;
        }
        s.pending.pop_front();
    }
    if let Some(found) = s.beside.look(now) {
        word(BESIDE).store(u32::from(found.x3gps) | u32::from(found.arrows) << 1, Ordering::Relaxed);
        if found != s.found {
            s.found = found;
            crate::log!(
                "host: x3GPS {}",
                if !found.x3gps { "is gone" } else if found.arrows { "is here: its arrows show the way to your own mark, DriveHUD's none there" } else { "is here, its own arrows off" }
            );
        }
    }
    let extra = s.pending.len().saturating_sub(8);
    s.pending.drain(..extra);

    // The picture.
    if s.note.as_ref().is_some_and(|(_, until)| now >= *until) {
        s.note = None;
    }
    let menu = open.then(|| list_menu(&s));
    if menu != s.shown {
        match &menu {
            Some(m) => crate::screen::show_list(m.clone()),
            None => crate::screen::hide_list(),
        }
        s.shown = menu;
    }
    speedometer(&mut s, now);
    }

/// Evail's speedometer: the trainer's reading while it writes one, drawn in the lower right
/// corner when what it shows changes. It makes way by itself for what the game shows there; where it
/// cannot see that (a 4K output) it is told what is held: the game's own vehicle menu (its card sits in
/// the same corner), or the choices of what to say to somebody (`crate::screen::gauge_makes_way`).
fn speedometer(s: &mut State, now: Instant) {
    let beat = word(SPEED_BEAT).load(Ordering::Acquire);
    if beat != s.speed_beat {
        s.speed_beat = beat;
        s.speed_at = Some(now);
        s.speed_read = (word(SPEED_SHOW).load(Ordering::Acquire) == 1).then(read_gauge);
        if let Some(g) = s.speed_read.as_mut()
            && g.flags & crate::draw::gauge::KEY_HINTS != 0
        {
            let kind = g.kind;
            if s.speed_keys.as_ref().is_none_or(|(k, _)| *k != kind) {
                s.speed_keys = Some((kind, game_keys(kind)));
            }
            let own = s.speed_keys.as_ref().map(|(_, keys)| keys.as_slice()).unwrap_or_default();
            g.keys = key_hints(kind, own, &s.keys, word(SPEED_FUNCS).load(Ordering::Relaxed));
        }
    }
    let ask = crate::screen::corner_to_ask();
    word(CORNER_ASK).store(ask.map_or(0, |x| ((x * 10_000.0) as u32).max(1)), Ordering::Relaxed);
    let top = word(CORNER_TOP).load(Ordering::Relaxed);
    crate::screen::corner_told((ask.is_some() && top != 0).then(|| top as f32 / 10_000.0));
    // The game's vehicle menu opens on a held d-pad left: Left here, the pad's too (PAD_KEYS).
    let menu_key = s.left_held;
    s.menu_held = if menu_key { s.menu_held.or(Some(now)) } else { None };
    // What one can say to somebody (issue 14): as many choices as reach up into the gauge.
    s.talk_held = if s.up_held { s.talk_held.or(Some(now)) } else { None };
    if s.talk_held.is_some_and(|t| now.duration_since(t) >= TALK_HOLD) {
        s.talk_until = Some(now + TALK_LINGERS);
    }
    let held = if s.menu_held.is_some_and(|t| now.duration_since(t) >= VEHICLE_MENU_HOLD) {
        Held::Card
    } else if s.talk_until.is_some_and(|t| now < t) {
        Held::Talk
    } else {
        Held::Nothing
    };
    let in_menu = !crate::screen::gauge_makes_way(held) && held != Held::Nothing;
    let fresh = s.speed_at.is_some_and(|t| now.duration_since(t) < SPEED_STALE);
    let shown = if fresh && !in_menu { s.speed_read.clone() } else { None };
    if shown != s.speed_shown {
        match &shown {
            Some(g) => crate::screen::show_gauge(g.clone()),
            None => {
                crate::screen::hide_speed();
                if !in_menu {
                    s.speed_keys = None;
                }
            }
        }
        s.speed_shown = shown;
    }
}

/// The game's own keys the key panel shows for a vehicle of `kind` (zrox `speedo::Kind`): the
/// lights, and a plane's landing gear, as bindings.ini has them (the first key of each).
fn game_keys(kind: u32) -> Vec<crate::draw::gauge::Hint> {
    let bindings = crate::bindings::now();
    let first = |control: &str| bindings.first_key(control);
    let hint = |control: &str, icon: &str| {
        first(control).map(|key| crate::draw::gauge::Hint { keys: vec![key], icon: icon.to_owned(), on: None, label: control.to_owned() })
    };
    match kind {
        12 | 14 | 15 => Vec::new(),
        16 => hint("AircraftGear", "gear").into_iter().collect(),
        _ => hint("Headlights", "lights").into_iter().collect(),
    }
}

/// The vehicle functions the panel shows when Evail's row for them has a key (evail-taster.ini),
/// with the bit the trainer's `functions.rs` sets while it is on.
const FUNCTION_ROWS: [(&str, &str, u32); 7] = [
    ("High beams", "highbeam", 1),
    ("Hazard lights", "hazard", 2),
    ("Windows", "windows", 4),
    ("Trunk", "trunk", 8),
    ("Hood", "hood", 16),
    ("Lock doors", "lock", 32),
    ("Engine", "engine", 64),
];

/// The key panel for a vehicle of `kind`: the game's own keys (`own`), then each of Evail's
/// vehicle functions that has a key and fits the vehicle, lit while `functions` says it is on.
fn key_hints(kind: u32, own: &[crate::draw::gauge::Hint], keys: &[(u8, String)], functions: u32) -> Vec<crate::draw::gauge::Hint> {
    let fits = |icon: &str| match kind {
        11 => matches!(icon, "highbeam" | "hazard" | "engine"),
        13 | 15 | 16 => icon == "engine",
        12 | 14 => false,
        _ => true,
    };
    let mut out = own.to_vec();
    for (row, icon, bit) in FUNCTION_ROWS {
        if !fits(icon) {
            continue;
        }
        // Evail's Vehicle page, or the speedometer's only page.
        let path = format!("Vehicle{SEP}{row}");
        if let Some((vk, _)) = keys.iter().find(|(_, p)| *p == path || p == row) {
            out.push(crate::draw::gauge::Hint {
                keys: vec![key_name(*vk)],
                icon: icon.to_owned(),
                on: Some(functions & bit != 0),
                label: row.to_owned(),
            });
        }
    }
    out
}

/// Hundredths of a degree off the page in whole degrees, `None` if the trainer does not know.
fn degrees(word: u32) -> Option<i16> {
    let v = word as i32;
    (v != i32::MIN).then(|| (v as f32 / 100.0).round().clamp(-360.0, 360.0) as i16)
}

/// Whether a blinking lamp is lit now.
fn blink_lit() -> bool {
    static FROM: OnceLock<Instant> = OnceLock::new();
    (FROM.get_or_init(Instant::now).elapsed().as_millis() / BLINK.as_millis()).is_multiple_of(2)
}

/// The trainer's reading off the page, rounded to what the gauge shows. A trainer before the
/// second version writes no kind (0): its gauge is a car's, without a gear.
fn read_gauge() -> crate::draw::gauge::Gauge {
    let r = |offset: usize| word(offset).load(Ordering::Relaxed);
    let cms = word(SPEED_CMS).load(Ordering::Acquire);
    let kind = r(SPEED_KIND);
    let len = (r(SPEED_NAME_LEN) as usize).min(SPEED_NAME_MAX);
    let mut name = Vec::with_capacity(SPEED_NAME_MAX);
    for i in 0..SPEED_NAME_MAX / 4 {
        name.extend_from_slice(&r(SPEED_NAME + 4 * i).to_le_bytes());
    }
    name.truncate(if kind == 0 { 0 } else { len });
    let height = r(SPEED_HEIGHT) as i32;
    let gear = r(SPEED_GEAR) as i32;
    let (rpm, redline) = (r(SPEED_RPM), r(SPEED_REDLINE));
    let (style, functions) = ((r(LAYOUT) >> 16) & 0xFF, r(SPEED_FUNCS));
    let meters = if style == crate::draw::gauge::DASHBOARD { r(METERS) } else { 0 };
    let meter = |n: u32| ((meters >> (8 * n)) as u8).checked_sub(1);
    crate::draw::gauge::Gauge {
        kind,
        kmh: (cms as f32 * 0.036).round() as u32,
        top_kmh: (r(SPEED_TOP) as f32 * 0.036).round() as u32,
        height_m: (kind != 0 && height != i32::MIN).then(|| (height as f32 / 100.0).round() as i32),
        altitude_m: ((r(SPEED_ALT) as i32) as f32 / 100.0).round() as i32,
        climb_dm: ((r(SPEED_CLIMB) as i32) as f32 / 10.0).round() as i32,
        heading: ((r(SPEED_HEADING) as f32 / 100.0).round() as u32 % 360) as u16,
        gear: (kind != 0 && gear != i32::MIN).then_some(gear),
        rpm: (kind != 0 && rpm != u32::MAX && redline != 0).then_some(rpm),
        redline,
        flags: if kind == 0 { crate::draw::gauge::ENGINE_ON } else { r(SPEED_FLAGS) },
        name: String::from_utf8_lossy(&name).into_owned(),
        keys: Vec::new(),
        // The layout word's third byte (zrox `speedo::style`); 0 from a trainer without styles.
        style,
        // Only the styles' lamps and horizon show these: the standard gauge is not drawn anew for them.
        functions: if style == 0 { 0 } else { functions },
        pitch: if style == 0 { None } else { degrees(r(ATT_PITCH)) },
        roll: if style == 0 { None } else { degrees(r(ATT_ROLL)) },
        blink: style != 0 && functions & HAZARD != 0 && blink_lit(),
        fuel: meter(0),
        engine: meter(1),
        nitrous: meter(2),
        boosting: meters >> 24 & 1 != 0,
        route: (word(NAV_SHOW).load(Ordering::Acquire) == 1).then(read_route),
        // The layout word's place (zrox `speedo::LOWER_LEFT`).
        left: matches!(r(LAYOUT) & 0xFF, 3 | 4),
    }
}

/// The GPS route's strip, rounded to what it shows.
fn read_route() -> crate::draw::gauge::route::Directions {
    use crate::draw::gauge::{route::{distance_text, Directions}, MPH};
    let r = |offset: usize| word(offset).load(Ordering::Relaxed);
    let mph = r(SPEED_FLAGS) & MPH != 0;
    let turn = r(NAV_TURN) as i32;
    Directions {
        color: r(NAV_COLOR),
        left: distance_text(r(NAV_LEFT), mph),
        turn: (turn != 0).then(|| (turn.clamp(-180, 180), distance_text(r(NAV_TURN_AT), mph))),
    }
}

/// Once, at the first poll with the trainer running (2026-12-15, for other people's setups): a
/// play folder without a key file gets the vehicle rows on the digits 1-7 that bindings.ini
/// leaves free; one with keys is told which of them the game also has (in the menu, when it
/// first opens).
fn first_look(s: &mut State) {
    let Some(file) = KEYS_FILE.get() else { return };
    if !file.exists() {
        let mut keys = Vec::new();
        for (i, (row, _, _)) in FUNCTION_ROWS.iter().enumerate() {
            let vk = b'1' + i as u8;
            if crate::bindings::now().game_controls(vk).is_empty() {
                // Evail's vehicle rows are on its Vehicle page; the speedometer's on its only page.
                keys.push((vk, if speedometer_menu() { (*row).to_owned() } else { format!("Vehicle{SEP}{row}") }));
            }
        }
        s.keys = keys;
        if save_keys(&s.keys) {
            crate::log!("host: {} made, {} vehicle row(s) on keys the game leaves free", file.display(), s.keys.len());
            let names: Vec<String> = s.keys.iter().map(|(vk, _)| key_name(*vk)).collect();
            if !names.is_empty() {
                s.start_note = Some(if speedometer_menu() {
                    format!("The vehicle functions got keys {}. Tab on a row changes its key.", names.join(" "))
                } else {
                    format!("Vehicle rows got keys {} - Tab on a row changes its key", names.join(" "))
                });
            }
        }
        return;
    }
    let clashes: Vec<String> = s
        .keys
        .iter()
        .filter_map(|(vk, path)| {
            let game = crate::bindings::now().game_controls(*vk);
            (!game.is_empty()).then(|| {
                crate::log!("host: {} runs {} and is also the game's {}", key_name(*vk), path.replace(SEP, " > "), game.join(", "));
                format!("{} ({})", key_name(*vk), game.join(", "))
            })
        })
        .collect();
    if !clashes.is_empty() {
        s.start_note = Some(format!("The game also uses {} - Tab on the row to change", clashes.join(", ")));
    }
}

/// A key pressed with the menu open.
fn menu_key(s: &mut State, vk: u8, shift: bool, now: Instant) {
    if let Some((path, label)) = s.binding.clone() {
        // Asking for a key: this one, or Escape to give up, or Backspace / Delete to take the
        // row's key away.
        match vk {
            0x10 | 0x11 | 0x12 | 0xA0..=0xA5 => return,
            ESC => {
                s.binding = None;
                s.confirm = None;
                s.note = Some(("No key set".into(), now + NOTE_FOR));
            }
            BACKSPACE | DELETE if path == MENU_KEY_PATH => {
                s.binding = None;
                s.confirm = None;
                set_menu_key(s, F3, now);
            }
            BACKSPACE | DELETE => {
                s.binding = None;
                s.confirm = None;
                let before = s.keys.len();
                s.keys.retain(|(_, p)| *p != path);
                let saved = before == s.keys.len() || save_keys(&s.keys);
                let text = if !saved {
                    "Could not save the keys".into()
                } else if before == s.keys.len() {
                    format!("\"{label}\" had no key")
                } else {
                    format!("The key for \"{label}\" is removed")
                };
                s.note = Some((text, now + NOTE_FOR));
            }
            _ if reserved(vk) => {
                s.note = Some((format!("The menu uses {} - pick another key", key_name(vk)), now + Duration::from_secs(60)));
            }
            _ => {
                let name = key_name(vk);
                let game = crate::bindings::now().game_controls(vk);
                if !game.is_empty() && s.confirm != Some(vk) {
                    // Asks first (2026-12-15): with the row on it, the game no longer gets it.
                    // The note says what the game does with it, the hint line below how to take it.
                    s.confirm = Some(vk);
                    s.note = Some((format!("{name} is the game's {}", game.join(", ")), now + Duration::from_secs(60)));
                    return;
                }
                s.binding = None;
                s.confirm = None;
                if path == MENU_KEY_PATH {
                    set_menu_key(s, vk, now);
                    return;
                }
                let old = s.keys.iter().find(|(k, _)| *k == vk).map(|(_, p)| p.clone());
                s.keys.retain(|(k, p)| *k != vk && *p != path);
                s.keys.push((vk, path.clone()));
                let saved = save_keys(&s.keys);
                let text = if !saved {
                    "Could not save the keys".to_owned()
                } else if old.as_ref().is_some_and(|p| *p != path) {
                    format!("{name} now runs \"{label}\" (instead of what it did before)")
                } else if !game.is_empty() {
                    format!("{name} now runs \"{label}\" - the game no longer gets {name}")
                } else {
                    format!("{name} now runs \"{label}\"")
                };
                crate::log!("host: {name} bound to {}", path.replace(SEP, " > "));
                s.note = Some((text, now + NOTE_FOR + NOTE_FOR));
            }
        }
        return;
    }
    let row = s.view.highlighted.and_then(|h| s.view.rows.get(h).map(|r| (h, r.clone())));
    if matches!(vk, TAB | ENTER) && row.as_ref().is_some_and(|(_, (_, label, _))| is_menu_key_row(label)) {
        s.binding = Some((MENU_KEY_PATH.to_owned(), MENU_KEY_LINE.to_owned()));
        s.confirm = None;
        s.note = None;
        return;
    }
    if vk == TAB {
        match row {
            Some((h, (kind, label, _))) if kind != ListKind::Submenu => {
                if let Some(path) = s.view.path(h) {
                    s.binding = Some((path, label));
                    s.confirm = None;
                    s.note = None;
                }
            }
            Some(_) => s.note = Some(("A key goes on a row, not on a submenu".into(), now + NOTE_FOR)),
            None => {}
        }
        return;
    }
    s.note = None;
    push(INPUT_KEY << 16 | u32::from(shift) << 8 | u32::from(vk));
    if REPEATS.contains(&vk) {
        s.repeat = Some((vk, now + REPEAT_FIRST));
    }
}

/// What [`State::binding`] has for a path while the menu's own key is asked for.
const MENU_KEY_PATH: &str = "\u{1f}menu key";

/// Whether the row of this label is the one that changes the menu's own key: the host's, not the
/// trainer's, as the host keeps the keys.
fn is_menu_key_row(label: &str) -> bool {
    speedometer_menu() && label == MENU_KEY_LINE
}

/// Gives the menu the key `vk`, and takes it from the row that had it.
fn set_menu_key(s: &mut State, vk: u8, now: Instant) {
    MENU_KEY.store(vk, Ordering::Relaxed);
    let name = key_name(vk);
    let old = s.keys.iter().find(|(k, _)| *k == vk).map(|(_, p)| p.rsplit(SEP).next().unwrap_or("").to_owned());
    s.keys.retain(|(k, _)| *k != vk);
    let text = if !save_keys(&s.keys) {
        "Could not save the keys".to_owned()
    } else if let Some(row) = old {
        format!("{name} now opens this menu (and no longer runs \"{row}\")")
    } else {
        format!("{name} now opens this menu")
    };
    crate::log!("host: {name} is the menu key now");
    s.note = Some((text, now + NOTE_FOR + NOTE_FOR));
}

/// Whether the trainer is Evail Speedometer, whose menu is drawn small above the gauge.
fn speedometer_menu() -> bool {
    word(MENU_LOOK).load(Ordering::Acquire) == 1
}

/// The keys at the bottom of the speedometer's menu, as keycaps and what each does.
fn menu_keys(s: &State) -> Vec<(String, String)> {
    let pair = |k: &str, what: &str| (k.to_owned(), what.to_owned());
    match (&s.binding, s.confirm) {
        (Some(_), Some(vk)) => vec![pair(&key_name(vk), "use it anyway"), pair("Esc", "cancel")],
        (Some((path, _)), None) if path == MENU_KEY_PATH => vec![pair("Esc", "cancel"), pair("Bksp", &format!("back to {}", key_name(F3)))],
        (Some(_), None) => vec![pair("Esc", "cancel"), pair("Bksp", "remove key")],
        // Worked from a pad (2026-12-15): its buttons; a key is set from the keyboard.
        (None, _) if s.pad_used => vec![pair("A", "select"), pair("B", "close")],
        (None, _) => vec![pair("Enter", "select"), pair("Tab", "set key"), pair(&key_name(menu_vk()), "close")],
    }
}

/// What the side shows for the menu as it stands.
fn list_menu(s: &State) -> ListMenu {
    let v = &s.view;
    let first = v.highlighted.map_or(0, |h| v.position.saturating_sub(1 + h));
    let rows = v
        .rows
        .iter()
        .enumerate()
        .map(|(i, (kind, label, detail))| {
            let path = v.path(i).unwrap_or_default();
            let key = if *kind == ListKind::Submenu {
                String::new()
            } else if is_menu_key_row(label) {
                key_name(menu_vk())
            } else {
                s.keys.iter().find(|(_, p)| *p == path).map(|(vk, _)| key_name(*vk)).unwrap_or_default()
            };
            let icon = FUNCTION_ROWS.iter().find(|(row, _, _)| row == label).map(|(_, icon, _)| (*icon).to_owned()).unwrap_or_default();
            ListRow { label: label.clone(), detail: detail.clone(), kind: *kind, key, icon }
        })
        .collect();
    let note = match &s.binding {
        // While asking for a key, a note (a key that is taken, or one the game has) shows instead
        // of the ask.
        Some((_, label)) => {
            s.note.as_ref().map(|(t, _)| t.clone()).unwrap_or_else(|| {
                if is_menu_key_row(label) { "Press the key that is to open this menu".to_owned() } else { format!("Press the key for \"{label}\"") }
            })
        }
        None => s.note.as_ref().map(|(t, _)| t.clone()).unwrap_or_default(),
    };
    ListMenu {
        brand: "EVAIL".into(),
        title: v.title.clone(),
        rows,
        highlighted: v.highlighted,
        first,
        total: v.count,
        description: v.description.clone(),
        note,
        keys: menu_keys(s),
    }
}


// ---- A stand-in for the mod (`DRIVEHUD_DEMO=1`: no game) ------------------------------------

/// Makes the page and plays the mod's part on it: a car's gauge that speeds up and slows down, and
/// a small menu of three rows that the menu key opens. For trying the drawing and the keys
/// without the game (the test program, pictures).
pub fn demo() -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // SAFETY: a fresh reservation at a fixed address.
    let page = unsafe { VirtualAlloc(PAGE as *const std::ffi::c_void, PAGE_SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    if page as usize != PAGE {
        crate::log!("demo: the page not made");
        return false;
    }
    word(VERSION).store(2, Ordering::Release);
    word(0).store(MAGIC, Ordering::Release);
    word(MENU_LOOK).store(1, Ordering::Release);
    let style = std::env::var("DRIVEHUD_DEMO_STYLE").ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    word(LAYOUT).store(style << 16, Ordering::Release);
    word(CLOCK).store(12 * 60 + 1, Ordering::Release);
    std::thread::spawn(move || {
        let from = Instant::now();
        let mut beat = 0u32;
        let mut open = false;
        let mut row = 0usize;
        let mut on = [false, true, false];
        let rows = ["Hazard lights", "Engine", "Hide in first person"];
        loop {
            beat = beat.wrapping_add(1);
            word(HEARTBEAT).store(beat, Ordering::Release);
            // The input ring.
            loop {
                let tail = word(RING_TAIL).load(Ordering::Acquire);
                if tail == word(RING_HEAD).load(Ordering::Acquire) {
                    break;
                }
                let e = word(RING + 4 * (tail % RING_LEN) as usize).load(Ordering::Acquire);
                word(RING_TAIL).store(tail.wrapping_add(1), Ordering::Release);
                match (e >> 16, (e & 0xFF) as u8) {
                    (INPUT_TOGGLE, _) => open = !open,
                    (_, 0x26) => row = (row + rows.len() - 1) % rows.len(),
                    (_, 0x28) => row = (row + 1) % rows.len(),
                    (_, 0x0D) => on[row] = !on[row],
                    (_, 0x1B) => open = false,
                    _ => {}
                }
            }
            if word(PATH_SEQ).load(Ordering::Acquire) != word(PATH_ACK).load(Ordering::Acquire) {
                let len = word(PATH_LEN).load(Ordering::Acquire) as usize;
                // SAFETY: inside the page.
                let path = unsafe { std::slice::from_raw_parts((PAGE + PATH_TEXT) as *const u8, len.min(PATH_MAX)) };
                let path = String::from_utf8_lossy(path).into_owned();
                if let Some(i) = rows.iter().position(|r| *r == path) {
                    on[i] = !on[i];
                }
                word(PATH_ACK).store(word(PATH_SEQ).load(Ordering::Acquire), Ordering::Release);
            }
            word(MENU_OPEN).store(u32::from(open), Ordering::Release);
            let mut view = format!("O\t{}\nT\tDriveHUD\nC\t{}\t{}\nH\t{row}\nD\tDemo\nQ\t\n", u32::from(open), row + 1, rows.len());
            for (i, r) in rows.iter().enumerate() {
                view.push_str(&format!("R\tt{}\t{r}\t\n", u32::from(on[i])));
            }
            let seq = word(VIEW_SEQ).load(Ordering::Acquire);
            word(VIEW_SEQ).store(seq.wrapping_add(1), Ordering::Release);
            // SAFETY: inside the page; the reader throws a torn copy away.
            unsafe { std::ptr::copy_nonoverlapping(view.as_ptr(), (PAGE + VIEW_TEXT) as *mut u8, view.len()) };
            word(VIEW_LEN).store(view.len() as u32, Ordering::Release);
            word(VIEW_SEQ).store(seq.wrapping_add(2), Ordering::Release);
            // The gauge: 0 to 180 km/h and back in 12 s.
            let t = from.elapsed().as_secs_f32();
            let kmh = 90.0 - 90.0 * (t * std::f32::consts::TAU / 12.0).cos();
            let rpm = 900.0 + (kmh % 45.0) / 45.0 * 5200.0;
            word(SPEED_CMS).store((kmh / 0.036) as u32, Ordering::Relaxed);
            word(SPEED_KIND).store(1, Ordering::Relaxed);
            word(SPEED_TOP).store((240.0 / 0.036) as u32, Ordering::Relaxed);
            word(SPEED_HEIGHT).store(i32::MIN as u32, Ordering::Relaxed);
            word(SPEED_GEAR).store((kmh / 45.0) as u32 + 1, Ordering::Relaxed);
            word(SPEED_RPM).store(rpm as u32, Ordering::Relaxed);
            word(SPEED_REDLINE).store(6400, Ordering::Relaxed);
            word(SPEED_FLAGS).store(crate::draw::gauge::ENGINE_ON | crate::draw::gauge::KEY_HINTS, Ordering::Relaxed);
            word(SPEED_FUNCS).store(u32::from(on[0]) * HAZARD | u32::from(on[1]) * 64, Ordering::Relaxed);
            let name = b"Demo GT\0\0";
            for i in 0..2 {
                word(SPEED_NAME + 4 * i).store(u32::from_le_bytes(name[4 * i..4 * i + 4].try_into().unwrap()), Ordering::Relaxed);
            }
            word(SPEED_NAME_LEN).store(7, Ordering::Relaxed);
            word(SPEED_SHOW).store(1, Ordering::Relaxed);
            word(SPEED_BEAT).store(beat, Ordering::Release);
            std::thread::sleep(Duration::from_millis(33));
        }
    });
    crate::log!("demo: the page is made, a stand-in mod writes it");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_reads_whole() {
        let text = "O\t1\nT\tPlayer\nC\t3\t15\nH\t2\nD\tPuts cash in\nQ\tMain\u{1f}Player\nR\ta\tHeal\t\nR\tt1\tInvincible\t\nR\ts\tOutfits\tx\n";
        let v = parse_view(text);
        assert!(v.open);
        assert_eq!((v.position, v.count, v.highlighted), (3, 15, Some(2)));
        assert_eq!(v.rows.len(), 3);
        assert_eq!(v.rows[1].0, ListKind::Toggle(true));
        assert_eq!(v.path(0).unwrap(), "Main\u{1f}Player\u{1f}Heal");
        assert!(!parse_view("O\t0\n").open);
        assert_eq!(parse_view("H\t-1\n").highlighted, None);
    }

    #[test]
    fn the_pad_chord_fires_once_a_press() {
        use crate::input::{A, DPAD_DOWN as DOWN, DPAD_UP as UP, RIGHT_THUMB as RIGHT_STICK};
        assert!(chord_pressed(RIGHT_STICK, RIGHT_STICK | DOWN));
        assert!(chord_pressed(RIGHT_STICK | A, RIGHT_STICK | DOWN | A));
        assert!(!chord_pressed(DOWN, RIGHT_STICK | DOWN), "the game's own: sets the destination");
        assert!(!chord_pressed(0, RIGHT_STICK | DOWN), "both at once could be the game's");
        assert!(!chord_pressed(RIGHT_STICK | DOWN, RIGHT_STICK | DOWN), "held: once");
        assert!(!chord_pressed(0, DOWN));
        assert!(!chord_pressed(0, RIGHT_STICK | UP));
    }

    /// Every key comes back from the file as itself, on the keyboard this runs with.
    #[test]
    fn the_file_gives_every_key_back() {
        for vk in 1..=254u8 {
            let name = file_name(vk);
            assert_eq!(parse_key(&name), Some(vk), "{name}");
            let line = format!("{name} = Vehicle > Trunk");
            assert!(!line.starts_with('#') && line.split_once('=').is_some_and(|(k, _)| parse_key(k) == Some(vk)), "{line}");
        }
        assert_eq!((capital('ß'), capital('ø'), capital('#')), ('ß', 'Ø', '#'));
    }

    #[test]
    fn the_key_file_reads_however_it_was_saved() {
        let text = "Menu key = F6\nØ = Route in HUD\n";
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(text.bytes()).collect();
        let old: Vec<u8> = text.chars().map(|c| c as u8).collect();
        for bytes in [text.as_bytes(), &wide, &marked, &old] {
            assert_eq!(file_text(bytes), text);
        }
    }

    #[test]
    fn the_key_file_is_written_whole() {
        let dir = std::env::temp_dir().join(format!("drivehud-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("evail-keys.ini");
        for text in ["one\n", "another\n"] {
            write_whole(&file, text).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_key_file_may_lie_with_the_mods() {
        let dir = std::env::temp_dir().join(format!("drivehud-keys-where-{}", std::process::id()));
        let mods = dir.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let at = || keys_file(&dir, Some(&mods));
        assert_eq!(at(), dir.join("evail-keys.ini"), "made there when there is none");
        std::fs::write(dir.join("evail-taster.ini"), "").unwrap();
        assert_eq!(at(), dir.join("evail-taster.ini"));
        std::fs::write(mods.join("evail-keys.ini"), "").unwrap();
        assert_eq!(at(), mods.join("evail-keys.ini"));
        std::fs::write(dir.join("evail-keys.ini"), "").unwrap();
        assert_eq!(at(), dir.join("evail-keys.ini"), "the play folder's first");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keys_name_and_parse_both_ways() {
        for vk in [b'G', b'7', 0x70, 0x7B, 0x60, 0x69, 0x2D, 0x24, 0x20] {
            assert_eq!(parse_key(&key_name(vk)), Some(vk), "{vk:#x}");
        }
        assert_eq!(parse_key("0xC0"), Some(0xC0));
        assert_eq!(parse_key("f3"), Some(F3));
    }

    #[test]
    fn the_menu_key_line() {
        assert_eq!(menu_key_line("Menu key = F3"), Some(Some(F3)));
        assert_eq!(menu_key_line("  menu KEY=f4 "), Some(Some(0x73)), "a file from before v1.3.1 keeps its key");
        assert_eq!(menu_key_line("Menu key = Enter"), Some(None), "the menu's own keys");
        assert_eq!(menu_key_line("Menu key = F10"), Some(None), "vodka's menu");
        assert_eq!(menu_key_line("3 = Windows"), None);
        assert_eq!(menu_key_line("Menu"), None);
    }
}
