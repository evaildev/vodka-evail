//! What runs beside DriveHUD (2026-12-22): the mods and overlays in the process, for the log (a
//! report then says what else was there), and x3GPS, which works together with DriveHUD: DriveHUD's
//! route is the one x3GPS makes, and where x3GPS lays arrows on the road DriveHUD lays none.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::ProcessStatus::EnumProcessModules;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// How often x3GPS's settings are looked at (it reads them itself every half second).
const EVERY: Duration = Duration::from_millis(500);

/// x3GPS, as far as DriveHUD needs to know it.
#[derive(Default)]
pub struct Beside {
    at: Option<Instant>,
    /// Its settings, once its DLL was found, and when they were last written.
    ini: Option<PathBuf>,
    written: Option<SystemTime>,
    arrows: bool,
}

/// What [`Beside::look`] saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub x3gps: bool,
    /// It lays arrows on the road.
    pub arrows: bool,
}

impl Beside {
    /// Looks again when it is time: `None` in between.
    pub fn look(&mut self, now: Instant) -> Option<Found> {
        if self.at.is_some_and(|at| now.duration_since(at) < EVERY) {
            return None;
        }
        self.at = Some(now);
        // SAFETY: a zero-terminated name; no reference is taken.
        let module = unsafe { GetModuleHandleW(wide("x3GPS.dll").as_ptr()) };
        if module.is_null() {
            self.ini = None;
            return Some(Found::default());
        }
        if self.ini.is_none() {
            self.ini = path_of(module).map(|p| p.with_file_name("x3gps.ini"));
            self.written = None;
            self.arrows = true;
        }
        if let Some(ini) = &self.ini {
            let written = std::fs::metadata(ini).and_then(|m| m.modified()).ok();
            if written != self.written {
                self.written = written;
                self.arrows = arrows(&std::fs::read(ini).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default());
            }
        }
        Some(Found { x3gps: true, arrows: self.arrows })
    }
}

/// Whether x3GPS's settings lay arrows on the road: `arrows` in `[x3gps]`, on when it is not there.
fn arrows(ini: &str) -> bool {
    let mut inside = false;
    for line in ini.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            inside = name.trim().eq_ignore_ascii_case("x3gps");
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("arrows")
        {
            // As Windows reads a number there: the digits it begins with, else 0.
            let digits: String = value.trim().chars().take_while(char::is_ascii_digit).collect();
            return digits.parse::<u32>().unwrap_or(0) != 0;
        }
    }
    true
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn path_of(module: HMODULE) -> Option<PathBuf> {
    let mut name = [0u16; 1024];
    // SAFETY: a buffer of that size.
    let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    (n > 0 && n < name.len()).then(|| PathBuf::from(String::from_utf16_lossy(&name[..n])))
}

/// The DLLs of the process that came from the play folder (the port's own, mods, injectors), by
/// name: from a folder `mods` first, then the rest.
pub fn dlls(play: &Path) -> (Vec<String>, Vec<String>) {
    sorted(play, modules().into_iter())
}

/// The files of all DLLs in the process.
fn modules() -> Vec<PathBuf> {
    let mut modules = vec![std::ptr::null_mut(); 1024];
    let mut bytes = 0u32;
    // SAFETY: a buffer of the size given; our own process.
    let ok = unsafe { EnumProcessModules(GetCurrentProcess(), modules.as_mut_ptr(), (modules.len() * size_of::<HMODULE>()) as u32, &mut bytes) };
    if ok == 0 {
        return Vec::new();
    }
    modules.truncate(bytes as usize / size_of::<HMODULE>());
    modules.into_iter().filter_map(path_of).collect()
}

/// Overlays that lie in Windows' own folders, by the start of their names.
const IN_WINDOWS: [&str; 4] = ["nvspcap", "nvpresent", "nvcamera", "amdihk"];

/// The DLLs of other programs in the process (overlays, recorders), by name: from neither the play
/// folder nor Windows.
fn foreign(play: &Path, windows: &str, paths: impl Iterator<Item = PathBuf>) -> Vec<String> {
    let folder = |p: &str| format!("{}\\", p.to_lowercase().trim_end_matches('\\'));
    let (play, windows) = (folder(&play.to_string_lossy()), folder(windows));
    let mut names: Vec<String> = paths
        .filter(|p| {
            let (path, name) = (p.to_string_lossy().to_lowercase(), p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
            !path.starts_with(&play) && !name.ends_with(".exe") && (!path.starts_with(&windows) || IN_WINDOWS.iter().any(|n| name.starts_with(n)))
        })
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// Says in the log what other programs have in the process, when it is not what was said last.
pub fn say_foreign() {
    static SAID: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);
    let names = foreign(&crate::host::play_folder().unwrap_or_default(), &std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()), modules().into_iter());
    let mut said = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if said.as_ref() != Some(&names) {
        crate::log!("beside: other programs' DLLs: {}", if names.is_empty() { "none".into() } else { names.join(", ") });
        *said = Some(names);
    }
}

fn sorted(play: &Path, paths: impl Iterator<Item = PathBuf>) -> (Vec<String>, Vec<String>) {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let root = format!("{}\\", lower(play).trim_end_matches('\\'));
    let (mut mods, mut others) = (Vec::new(), Vec::new());
    for p in paths {
        let Some(below) = lower(&p).strip_prefix(&root).map(str::to_owned) else { continue };
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if below.ends_with(".exe") {
            continue;
        }
        if below.split('\\').any(|part| part == "mods") { mods.push(name) } else { others.push(name) }
    }
    mods.sort_by_key(|n| n.to_lowercase());
    others.sort_by_key(|n| n.to_lowercase());
    (mods, others)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x3gps_settings_are_read_as_it_reads_them() {
        assert!(arrows(""), "on when nothing says otherwise");
        assert!(arrows("[x3gps]\nopen_key = 36\n"));
        assert!(!arrows("; arrows = 1\n[x3gps]\r\narrows_colour = 7\r\narrows = 0\r\narrows_pulse = 1\r\n"));
        assert!(arrows("[X3GPS]\nArrows=1"));
        assert!(arrows("[x3gps]\narrows = 1 ; on"));
        assert!(!arrows("[x3gps]\narrows = off"), "no number is 0, as Windows has it");
        assert!(arrows("[other]\narrows = 0\n[x3gps]\n"), "another section's is not its");
    }

    #[test]
    fn only_what_lies_in_the_play_folder_is_named() {
        let paths = [
            r"C:\Play\vodka\bin\vodka.exe",
            r"C:\Play\vodka\bin\mods\ViceHook.dll",
            r"c:\play\Vodka\mods\drivehud\zrox_speedometer.dll",
            r"C:\Play\vodka\bin\dxgi.dll",
            r"C:\Windows\System32\d3d12.dll",
            r"C:\Play\vodka2\x.dll",
        ];
        let (mods, others) = sorted(Path::new(r"C:\Play\vodka"), paths.iter().map(PathBuf::from));
        assert_eq!(mods, ["ViceHook.dll", "zrox_speedometer.dll"]);
        assert_eq!(others, ["dxgi.dll"]);
    }

    #[test]
    fn other_programs_are_named() {
        let paths = [
            r"C:\Play\vodka\bin\vodka.exe",
            r"C:\Play\vodka\mods\drivehud.dll",
            r"C:\Windows\System32\dxgi.dll",
            r"C:\WINDOWS\system32\nvspcap64.dll",
            r"C:\Program Files (x86)\Steam\GameOverlayRenderer64.dll",
            r"C:\Users\Somebody\AppData\Local\Discord\DiscordHook64.dll",
        ];
        let names = foreign(Path::new(r"C:\Play\vodka"), r"C:\Windows", paths.iter().map(PathBuf::from));
        assert_eq!(names, ["DiscordHook64.dll", "GameOverlayRenderer64.dll", "nvspcap64.dll"]);
    }

    #[test]
    fn without_x3gps_nothing_is_found() {
        let mut b = Beside::default();
        let now = Instant::now();
        assert_eq!(b.look(now), Some(Found::default()));
        assert_eq!(b.look(now + Duration::from_millis(100)), None);
        assert!(b.look(now + Duration::from_millis(600)).is_some());
    }
}
