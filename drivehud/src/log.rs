//! DriveHUD's log: `DriveHUD.log` beside `drivehud.dll` (vodka's `mods` folder), started anew at
//! each start, with the time of each line; where nothing can be written there (vodka under Program
//! Files), in [`spare_folder`]. `log!` writes a line.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

struct Log {
    file: Option<std::fs::File>,
    from: Instant,
    lines: u32,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// The folder `drivehud.dll` lies in.
pub fn own_folder() -> Option<PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            use windows_sys::Win32::System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
            };
            let mut module = std::ptr::null_mut();
            let here = own_folder as *const ();
            // SAFETY: an address inside this module; out pointer ours.
            let found = unsafe {
                GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, here.cast(), &mut module)
            };
            if found == 0 {
                return None;
            }
            let mut name = vec![0u16; 1024];
            // SAFETY: our buffer and its length.
            let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
            let path = PathBuf::from(String::from_utf16_lossy(&name[..len]));
            path.parent().map(PathBuf::from)
        })
        .clone()
}

/// Where DriveHUD's files go when its own folder takes none: `%LOCALAPPDATA%\DriveHUD`, made here.
pub fn spare_folder() -> Option<PathBuf> {
    let folder = spare_path()?;
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// The same, not made.
pub fn spare_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?).join("DriveHUD"))
}

/// `text` with the player's own folder (`C:\Users\<name>`) written as `%USERPROFILE%`: people send
/// their log in public, and the folder has their name.
fn without_name(text: String, home: &str) -> String {
    let home = home.trim_end_matches(['\\', '/']);
    if home.len() < 4 {
        return text;
    }
    // ASCII letters only: every byte stays where it is.
    let (low, home) = (text.to_ascii_lowercase(), home.to_ascii_lowercase());
    let (mut out, mut from) = (String::new(), 0);
    while let Some(at) = low[from..].find(&home).map(|k| from + k) {
        let end = at + home.len();
        out.push_str(&text[from..at]);
        // `C:\Users\Ann` is not the start of `C:\Users\Anna`.
        let whole = low[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        out.push_str(if whole { "%USERPROFILE%" } else { &text[at..end] });
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// Writes one line (the `log!` macro).
pub fn write(text: std::fmt::Arguments<'_>) {
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let log = log.get_or_insert_with(|| Log {
        file: [own_folder as fn() -> Option<PathBuf>, spare_folder].iter().find_map(|d| std::fs::File::create(d()?.join("DriveHUD.log")).ok()),
        from: Instant::now(),
        lines: 0,
    });
    // A runaway message must not fill the disk.
    if log.lines > 200_000 {
        return;
    }
    log.lines += 1;
    let t = log.from.elapsed().as_secs_f64();
    static HOME: OnceLock<String> = OnceLock::new();
    let text = without_name(text.to_string(), HOME.get_or_init(|| std::env::var("USERPROFILE").unwrap_or_default()));
    if let Some(f) = log.file.as_mut() {
        let _ = writeln!(f, "{:>9.3} {}", t, text);
        let _ = f.flush();
    }
    #[cfg(test)]
    println!("{:>9.3} {}", t, text);
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write(format_args!($($t)*)) };
}

/// Time since DriveHUD's first moment (the first call).
pub fn since_start() -> std::time::Duration {
    static FROM: OnceLock<Instant> = OnceLock::new();
    FROM.get_or_init(Instant::now).elapsed()
}

/// The address `drivehud.dll` is loaded at (0 if not known).
pub fn own_module() -> usize {
    static AT: OnceLock<usize> = OnceLock::new();
    *AT.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW};
        let mut module = std::ptr::null_mut();
        // SAFETY: an address inside this module; out pointer ours.
        let found = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (own_module as *const ()).cast(), &mut module) };
        if found == 0 { 0 } else { module as usize }
    })
}

#[cfg(test)]
mod tests {
    use super::without_name;

    #[test]
    fn the_log_does_not_tell_the_players_name() {
        let at = |t: &str| without_name(t.into(), r"C:\Users\Ann Bø");
        assert_eq!(at(r"loaded C:\Users\Ann Bø\Games\vodka\mods\a.dll, c:\users\ann bø"), r"loaded %USERPROFILE%\Games\vodka\mods\a.dll, %USERPROFILE%");
        assert_eq!(at(r"C:\Users\Ann Børge\x and D:\Games"), r"C:\Users\Ann Børge\x and D:\Games");
        assert_eq!(without_name("a C:/x".into(), ""), "a C:/x");
        assert_eq!(without_name(r"a C:\x".into(), "C:\\"), r"a C:\x");
    }
}
