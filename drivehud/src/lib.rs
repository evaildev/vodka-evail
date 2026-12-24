//! Evail's DriveHUD as a mod of its own: `drivehud.dll` in vodka's `mods` folder (up to v1.3.3 it
//! came inside a patched vodka.exe). vodka loads it before the game starts; it waits for the game,
//! checks that it is the build it knows, links the DriveHUD mod into it (`game`), and draws the
//! gauge and the menu over vodka's pictures (`screen`), with the keys of `host` and `input`.
//! Anything it does not recognise, it leaves alone: the game then runs without DriveHUD.

pub mod beside;
pub mod bindings;
pub mod draw;
pub mod game;
mod hooks;
pub mod host;
pub mod input;
pub mod log;
pub mod screen;
pub mod settings;

use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// DriveHUD's own thread: everything but `DllMain`'s two calls.
fn worker() {
    let exe = std::env::current_exe().map(|e| e.display().to_string()).unwrap_or_default();
    let exe_name = std::path::Path::new(&exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    log!("DriveHUD {VERSION} in {exe_name} (process {})", std::process::id());
    // DXGI first, so the swap chain vodka makes at its first present is seen being made (with the
    // queue it presents on). Until the game is known, the hooks only pass everything on.
    if let Err(e) = screen::present::start() {
        log!("DriveHUD does not start: the screen could not be hooked ({e})");
        return;
    }
    let demo = std::env::var_os("DRIVEHUD_DEMO").is_some_and(|v| v == "1");
    if demo {
        if !host::demo() {
            return;
        }
    } else {
        match game::attach() {
            Ok(_) => {}
            Err(e) => {
                log!("DriveHUD does not start: {e}");
                if e.starts_with(game::UNKNOWN_BUILD) {
                    say_unknown_build();
                }
                return;
            }
        }
    }
    input::start();
    let play = host::play_folder().unwrap_or_default();
    host::start(&play);
    let mut said = Instant::now();
    let began = Instant::now();
    let mut surroundings = false;
    loop {
        host::poll();
        screen::rescue::tick(Instant::now());
        // Once the game shows: every mod is in by then. After a while also when it does not, for a
        // report of just that.
        if !surroundings && (screen::present::counts().0 > 0 || began.elapsed() >= Duration::from_secs(90)) {
            surroundings = true;
            let (mods, others) = beside::dlls(&play);
            log!("beside: mods: {}", mods.join(", "));
            log!("beside: other DLLs from the play folder: {}", others.join(", "));
            beside::say_foreign();
            log!("screen: {}", screen::present::card().unwrap_or_else(|| "the graphics card is not known".into()));
        }
        if said.elapsed() >= Duration::from_secs(60) {
            said = Instant::now();
            let (drawn, missed) = screen::present::counts();
            log!("screen: {} presents came, {drawn} drawn on ({} with the gauge under the game's interface), {missed} missed", screen::present::calls(), screen::present::under_count());
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// A game build DriveHUD does not know: the player is told on the screen, for a quarter of a
/// minute from the first picture on, that DriveHUD is not on and why.
fn say_unknown_build() {
    screen::show_list(unknown_build());
    let since = Instant::now();
    while screen::present::counts().0 == 0 && since.elapsed() < Duration::from_secs(20 * 60) {
        std::thread::sleep(Duration::from_millis(250));
    }
    std::thread::sleep(Duration::from_secs(15));
    screen::hide_list();
}

/// What it says.
pub fn unknown_build() -> draw::ListMenu {
    draw::ListMenu {
        brand: "EVAIL".into(),
        title: "DriveHUD is off".into(),
        rows: vec![draw::ListRow { label: "This game version is new to it".into(), detail: String::new(), kind: draw::ListKind::Action, key: String::new(), icon: String::new() }],
        note: format!("DriveHUD {VERSION} needs game version 1.0.2.1. Look for a newer DriveHUD."),
        ..Default::default()
    }
}

#[cfg(windows)]
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
extern "system" fn DllMain(module: *mut std::ffi::c_void, reason: u32, _: *mut std::ffi::c_void) -> i32 {
    use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: our own module.
        unsafe { DisableThreadLibraryCalls(module) };
        // The thread runs once the loader is done with us; nothing else happens under its lock.
        let _ = std::thread::Builder::new().name("DriveHUD".into()).spawn(worker);
    }
    1
}
