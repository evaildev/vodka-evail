//! vodka's own key file, `bindings.ini`, read as vodka finds it (`mnk.rs`'s
//! `resolve_bindings_path` in vodka v0.8.1): which of the game's controls a key is, so the menu can
//! ask before a row takes a key the game has, and the key panel shows the game's own headlight key.
//!
//! larp and larp-more-better keep them otherwise: see [`larp`].
//!
//! The control names, labels and defaults are vodka's (`mnk.rs`'s `CONTROLS`, GPL-3.0-or-later).

mod larp;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A control of bindings.ini: its line's name (and older names), what F10 calls it, and its keys
/// when the file has no line for it.
struct Control {
    key: &'static str,
    aliases: &'static [&'static str],
    label: &'static str,
    default: &'static str,
}

const fn c(key: &'static str, aliases: &'static [&'static str], label: &'static str, default: &'static str) -> Control {
    Control { key, aliases, label, default }
}

const CONTROLS: &[Control] = &[
    c("MoveUp", &[], "Move / Gas (LS Up)", "W"),
    c("MoveDown", &[], "Back / Brake (LS Down)", "S"),
    c("MoveLeft", &[], "Strafe / Steer Left", "A"),
    c("MoveRight", &[], "Strafe / Steer Right", "D"),
    c("Sprint", &[], "Auto-Sprint (Optional)", "none"),
    c("RT", &[], "Shoot / Right Trigger", "Mouse1"),
    c("LT", &[], "Aim / Left Trigger", "Mouse2"),
    c("A", &[], "Sprint / Confirm (A)", "Shift, Enter"),
    c("B", &[], "Reload / Cancel (B)", "R, Backspace"),
    c("X", &[], "Jump / Melee (X)", "Space, X"),
    c("Y", &[], "Enter / Exit Vehicle (Y)", "F"),
    c("LB", &[], "Weapon Wheel / Loadout (LB)", "Tab"),
    c("RB", &[], "Cover / Car Fire (RB)", "Q, Mouse5"),
    c("LS", &[], "Crouch / Gear (LS)", "Ctrl"),
    c("RS", &[], "Look Behind (RS)", "C, Mouse3"),
    c("Focus", &[], "Focus / Special (LS+RS)", "CapsLock, Mouse4"),
    c("Menu", &[], "Pause / Menu (Start)", "Esc"),
    c("View", &[], "Map / View", "V"),
    c("DpadUp", &[], "D-Pad Up (Phone)", "Up"),
    c("DpadDown", &[], "D-Pad Down", "Down"),
    c("DpadLeft", &[], "D-Pad Left", "Left"),
    c("DpadRight", &[], "D-Pad Right / Interact", "E, Right"),
    c("Horn", &[], "Horn", "N"),
    c("Handbrake", &[], "Driving Handbrake (A)", "Space"),
    c("AircraftYawLeft", &["aircraft_yaw_left", "YawLeft"], "Aircraft Yaw Left (X)", "Q"),
    c("AircraftYawRight", &["aircraft_yaw_right", "YawRight"], "Aircraft Yaw Right (B)", "E"),
    c("AircraftPitchForward", &["AircraftPitchDown"], "Aircraft Pitch Forward", "Shift"),
    c("AircraftPitchBack", &["AircraftPitchUp"], "Aircraft Pitch Back", "Ctrl"),
    c("AircraftRollLeft", &[], "Aircraft Roll Left", "none"),
    c("AircraftRollRight", &[], "Aircraft Roll Right", "none"),
    c("AircraftFire", &[], "Aircraft Fire Override", "none"),
    c("AircraftGear", &["aircraft_gear", "LandingGear"], "Aircraft Landing Gear (LS)", "G"),
    c("Headlights", &["headlights"], "Vehicle Headlights (Native)", "H"),
    c("QuickThrow", &["quick_throw"], "Quick Throw / Detonate", "G"),
    c("SwitchShoulder", &["switch_shoulder"], "Switch Shoulder (Aiming)", "X"),
    c("Dive", &["dive"], "Swim Dive (Native)", "Ctrl"),
    c("VehicleAim", &["vehicle_aim"], "Vehicle Drive-By Aim", "Mouse2"),
    c("RightStickMouse", &["right_stick_mouse"], "Mouse -> Right Stick", "Alt"),
    c("LookUp", &[], "Right Stick Up (Minigame)", "I"),
    c("LookDown", &[], "Right Stick Down (Minigame)", "K"),
    c("LookLeft", &[], "Right Stick Left (Minigame)", "J"),
    c("LookRight", &[], "Right Stick Right (Minigame)", "L"),
];

/// A key's name as bindings.ini writes it (vodka's `vk_name`).
pub fn vk_name(vk: u8) -> String {
    if vk.is_ascii_uppercase() || vk.is_ascii_digit() {
        return (vk as char).to_string();
    }
    let named = match vk {
        1 => "Mouse1",
        2 => "Mouse2",
        4 => "Mouse3",
        5 => "Mouse4",
        6 => "Mouse5",
        8 => "Backspace",
        9 => "Tab",
        13 => "Enter",
        16 => "Shift",
        0xA0 => "LShift",
        0xA1 => "RShift",
        17 => "Ctrl",
        0xA2 => "LCtrl",
        0xA3 => "RCtrl",
        18 => "Alt",
        0xA4 => "LAlt",
        0xA5 => "RAlt",
        0x14 => "CapsLock",
        27 => "Esc",
        32 => "Space",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        37 => "Left",
        38 => "Up",
        39 => "Right",
        40 => "Down",
        0x2D => "Insert",
        0x2E => "Delete",
        0x60..=0x69 => return format!("Num{}", vk - 0x60),
        0x70..=0x7B => return format!("F{}", vk - 0x6F),
        0xBA => "Semicolon",
        0xBB => "Equals",
        0xBC => "Comma",
        0xBD => "Minus",
        0xBE => "Period",
        0xBF => "Slash",
        0xC0 => "Grave",
        0xDB => "LBracket",
        0xDC => "Backslash",
        0xDD => "RBracket",
        0xDE => "Quote",
        _ => return format!("0x{vk:02X}"),
    };
    named.to_owned()
}

/// The bindings.ini vodka uses: `LARP_MNK_BINDINGS`, else one up from a `bin` folder, else beside
/// vodka.exe, else `%LOCALAPPDATA%\larp` (`LARP_DATA_DIR` first); the first of those that is there.
pub fn path() -> Option<PathBuf> {
    let env = std::env::var_os("LARP_MNK_BINDINGS").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let local = std::env::var_os("LARP_DATA_DIR").or_else(|| std::env::var_os("LOCALAPPDATA")).map(PathBuf::from);
    resolve(env, exe_dir.as_deref(), local.as_deref(), &|p: &Path| p.is_file())
}

fn resolve(env: Option<PathBuf>, exe_dir: Option<&Path>, local: Option<&Path>, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(p) = env {
        return is_file(&p).then_some(p);
    }
    let in_bin = exe_dir.and_then(|d| d.file_name()).is_some_and(|n| n.eq_ignore_ascii_case("bin"));
    let mut candidates = Vec::new();
    if in_bin && let Some(root) = exe_dir.and_then(Path::parent) {
        candidates.push(root.join("bindings.ini"));
    }
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("bindings.ini"));
    }
    if let Some(l) = local {
        candidates.push(l.join("larp").join("bindings.ini"));
    }
    candidates.into_iter().find(|p| is_file(p))
}

/// The keys of a line: names split at commas, `none` none.
fn key_list(text: &str) -> Vec<String> {
    let named = |k: &&str| !k.is_empty() && !k.eq_ignore_ascii_case("none") && !k.eq_ignore_ascii_case("unbound");
    text.split(',').map(str::trim).filter(named).map(str::to_owned).collect()
}

/// The file's controls: each control's keys (as written: names split at commas, `none` none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings {
    /// Mouse and keyboard on (`Enabled`, 1 when the file has no such line).
    pub enabled: bool,
    keys: Vec<(usize, Vec<String>)>,
}

impl Bindings {
    pub fn parse(text: &str) -> Bindings {
        let mut written: Vec<(usize, String)> = Vec::new();
        let mut enabled = true;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else { continue };
            let (name, value) = (name.trim(), value.trim());
            if name.eq_ignore_ascii_case("Enabled") {
                enabled = value != "0";
                continue;
            }
            if let Some(i) = CONTROLS.iter().position(|c| c.key.eq_ignore_ascii_case(name) || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))) {
                written.retain(|(j, _)| *j != i);
                written.push((i, value.to_owned()));
            }
        }
        let keys = CONTROLS
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let text = written.iter().find(|(j, _)| *j == i).map_or(c.default, |(_, v)| v.as_str());
                (i, key_list(text))
            })
            .collect();
        Bindings { enabled, keys }
    }

    /// The controls `vk` is (their F10 names, without the pad button in brackets).
    pub fn game_controls(&self, vk: u8) -> Vec<&'static str> {
        if !self.enabled {
            return Vec::new();
        }
        let name = vk_name(vk);
        // Shift, Ctrl and Alt: either side's key is the same control.
        let generic = match vk {
            0xA0 | 0xA1 => Some("Shift"),
            0xA2 | 0xA3 => Some("Ctrl"),
            0xA4 | 0xA5 => Some("Alt"),
            _ => None,
        };
        self.keys
            .iter()
            .filter(|(_, keys)| keys.iter().any(|k| k.eq_ignore_ascii_case(&name) || generic.is_some_and(|g| k.eq_ignore_ascii_case(g))))
            .map(|(i, _)| CONTROLS[*i].label.split(" (").next().unwrap_or(CONTROLS[*i].label))
            .collect()
    }

    /// Whether one of the keys `held` is the control `control` (`DpadUp`).
    pub fn holds(&self, control: &str, held: &[u8]) -> bool {
        let Some(label) = CONTROLS.iter().find(|c| c.key.eq_ignore_ascii_case(control)).map(|c| c.label.split(" (").next().unwrap_or(c.label)) else { return false };
        held.iter().any(|&vk| self.game_controls(vk).contains(&label))
    }

    /// The first key of a control (`Headlights`), if it has one.
    pub fn first_key(&self, control: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let i = CONTROLS.iter().position(|c| c.key.eq_ignore_ascii_case(control))?;
        self.keys.iter().find(|(j, _)| *j == i).and_then(|(_, k)| k.first().cloned())
    }
}

/// The keys as they stand, read again when a file of theirs changed (F10 can change it while the
/// game runs), at most once a second.
pub fn now() -> Bindings {
    type Files = Vec<(PathBuf, std::time::SystemTime)>;
    static KEPT: Mutex<Option<(Instant, Files, Bindings)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, _, b)) = kept.as_ref()
        && at.elapsed() < Duration::from_secs(1)
    {
        return b.clone();
    }
    let larp = larp::files();
    let is_larp = larp.is_some();
    let files: Files = larp
        .unwrap_or_else(|| path().into_iter().collect())
        .into_iter()
        .filter_map(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (p, t)))
        .collect();
    if let Some((at, was, b)) = kept.as_mut()
        && *was == files
    {
        *at = Instant::now();
        return b.clone();
    }
    let texts: Vec<(PathBuf, String)> = files.iter().filter_map(|(p, _)| std::fs::read_to_string(p).ok().map(|t| (p.clone(), t))).collect();
    let b = if is_larp {
        larp::read(&texts)
    } else {
        // No file: vodka makes one with its defaults at the start.
        Bindings::parse(texts.first().map_or("", |(_, t)| t.trim_start_matches('\u{FEFF}')))
    };
    *kept = Some((Instant::now(), files, b.clone()));
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_controls_that_have_it() {
        let b = Bindings::parse("Headlights = H\nA = Space, Enter\nB = Ctrl, Backspace\nMenu = Esc, P\nDpadUp = Up, T\nLS = Shift\nHorn = Shift\n");
        assert_eq!(b.game_controls(b'H'), vec!["Vehicle Headlights"]);
        assert_eq!(b.game_controls(b'P'), vec!["Pause / Menu"]);
        assert_eq!(b.game_controls(0xA0), vec!["Crouch / Gear", "Horn", "Aircraft Pitch Forward"]);
        assert!(b.game_controls(b'1').is_empty());
        // Defaults for what the file leaves out: E is the partner's.
        assert_eq!(b.game_controls(b'E'), vec!["D-Pad Right / Interact", "Aircraft Yaw Right"]);
        assert_eq!(b.first_key("Headlights").as_deref(), Some("H"));
        assert!(Bindings::parse("Enabled = 0\n").game_controls(b'W').is_empty());
        assert_eq!(Bindings::parse("Sprint = none\n").game_controls(b'N'), vec!["Horn"]);
    }

    #[test]
    fn the_file_is_found_as_vodka_finds_it() {
        let there = |names: &'static [&'static str]| move |p: &Path| names.iter().any(|n| p == Path::new(n));
        let bin = Path::new(r"C:\play\bin");
        assert_eq!(resolve(None, Some(bin), None, &there(&[r"C:\play\bindings.ini", r"C:\play\bin\bindings.ini"])), Some(PathBuf::from(r"C:\play\bindings.ini")));
        assert_eq!(resolve(None, Some(Path::new(r"C:\vodka")), None, &there(&[r"C:\vodka\bindings.ini"])), Some(PathBuf::from(r"C:\vodka\bindings.ini")));
        assert_eq!(resolve(None, Some(Path::new(r"C:\vodka")), Some(Path::new(r"C:\L")), &there(&[r"C:\L\larp\bindings.ini"])), Some(PathBuf::from(r"C:\L\larp\bindings.ini")));
        assert_eq!(resolve(Some(PathBuf::from(r"D:\b.ini")), Some(bin), None, &there(&[r"C:\play\bindings.ini"])), None);
    }

    #[test]
    fn key_names_are_vodkas() {
        assert_eq!(vk_name(b'7'), "7");
        assert_eq!(vk_name(0x72), "F3");
        assert_eq!(vk_name(0x20), "Space");
        assert_eq!(vk_name(0x63), "Num3");
    }
}
