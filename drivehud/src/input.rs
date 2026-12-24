//! What DriveHUD reads of the keys and pads, and what it keeps from the game.
//!
//! vodka reads the keyboard with `GetAsyncKeyState`, the mouse with `GetRawInputData` and the pads
//! with `SDL3.dll` (else `XInputGetState`). DriveHUD puts its own functions in vodka.exe's import
//! slots for the first, second and fourth (calling what was there before: another mod's hook or
//! Windows), and hooks SDL's two read functions in SDL3.dll. While its menu is open the game gets
//! no keys, no mouse and pads at rest; while it is closed, only the keys that run rows, and what
//! was held as the menu closed, are kept from it.
//!
//! DriveHUD itself reads the keys through what was in the slot before (so a menu of another mod
//! that keeps keys from the game keeps them from DriveHUD too), and the pads with XInput and from
//! what SDL answers vodka.
//!
//! larp-more-better reads the same ones; its `XInputGetState` is a delay import (`delay_slot`).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

// XInput's buttons (as the pad bits below).
pub const DPAD_UP: u32 = 0x0001;
pub const DPAD_DOWN: u32 = 0x0002;
pub const DPAD_LEFT: u32 = 0x0004;
pub const DPAD_RIGHT: u32 = 0x0008;
pub const LEFT_THUMB: u32 = 0x0040;
pub const RIGHT_THUMB: u32 = 0x0080;
pub const LEFT_SHOULDER: u32 = 0x0100;
pub const RIGHT_SHOULDER: u32 = 0x0200;
pub const A: u32 = 0x1000;
pub const B: u32 = 0x2000;

/// The game gets no keys, no mouse and pads at rest.
static ALL_KEPT: AtomicBool = AtomicBool::new(false);
/// Keys kept from the game (bit `vk`), and pad buttons.
static KEYS_KEPT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static PAD_KEPT: AtomicU32 = AtomicU32::new(0);

/// What was in vodka's slots before ours.
static GET_ASYNC: AtomicUsize = AtomicUsize::new(0);
static GET_RAW: AtomicUsize = AtomicUsize::new(0);
static XINPUT_GET: AtomicUsize = AtomicUsize::new(0);
static SDL_BUTTON: AtomicUsize = AtomicUsize::new(0);
static SDL_AXIS: AtomicUsize = AtomicUsize::new(0);

/// What SDL last answered vodka: per button, the time (ms since start) it was last held; the left
/// stick's up-down and when.
static SDL_HELD_AT: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static SDL_LEFT_Y: AtomicI32 = AtomicI32::new(0);
static SDL_LEFT_Y_AT: AtomicU64 = AtomicU64::new(0);

fn ms() -> u64 {
    static FROM: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    FROM.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Sets what the game is not to get: everything (`all`), or the keys in `keys` and the pad
/// buttons in `pad`.
pub fn keep(all: bool, keys: &[u8], pad: u32) {
    let mut bits = [0u64; 4];
    for &vk in keys {
        bits[vk as usize / 64] |= 1 << (vk % 64);
    }
    for (i, b) in bits.iter().enumerate() {
        KEYS_KEPT[i].store(*b, Ordering::Relaxed);
    }
    PAD_KEPT.store(pad, Ordering::Relaxed);
    ALL_KEPT.store(all, Ordering::Release);
}

fn key_kept(vk: i32) -> bool {
    if ALL_KEPT.load(Ordering::Acquire) {
        return true;
    }
    let vk = (vk & 0xFF) as usize;
    KEYS_KEPT[vk / 64].load(Ordering::Relaxed) & (1 << (vk % 64)) != 0
}

// ---- The detours ---------------------------------------------------------------------------

unsafe extern "system" fn get_async_key_state(vk: i32) -> i16 {
    if key_kept(vk) {
        return 0;
    }
    below_key(vk)
}

/// A key as what was in vodka's slot before ours says.
fn below_key(vk: i32) -> i16 {
    let f = GET_ASYNC.load(Ordering::Acquire);
    if f == 0 {
        // SAFETY: a plain query.
        return unsafe { GetAsyncKeyState(vk) };
    }
    // SAFETY: the function that was in the slot, with its signature.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(i32) -> i16>(f)(vk) }
}

unsafe extern "system" fn get_raw_input_data(h: *mut c_void, command: u32, data: *mut c_void, size: *mut u32, header: u32) -> u32 {
    // SAFETY: the function that was in the slot, with what it was given.
    let r = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut u32, u32) -> u32>(GET_RAW.load(Ordering::Acquire))(h, command, data, size, header) };
    const RID_INPUT: u32 = 0x1000_0003;
    if ALL_KEPT.load(Ordering::Acquire) && command == RID_INPUT && !data.is_null() && r != u32::MAX && r as usize >= 48 {
        // RAWINPUTHEADER (24 bytes: type, size, device, wParam), then RAWMOUSE: flags (2), 2 of
        // padding, button flags (2), button data (2), raw buttons (4), x (4), y (4).
        // SAFETY: a filled RAWINPUT of at least that size.
        unsafe {
            let b = data.cast::<u8>();
            if b.cast::<u32>().read_unaligned() == 0 {
                b.add(28).cast::<u16>().write_unaligned(0);
                b.add(30).cast::<u16>().write_unaligned(0);
                b.add(32).cast::<u32>().write_unaligned(0);
                b.add(36).cast::<i32>().write_unaligned(0);
                b.add(40).cast::<i32>().write_unaligned(0);
            }
        }
    }
    r
}

unsafe extern "system" fn xinput_get_state(slot: u32, state: *mut XINPUT_STATE) -> u32 {
    // SAFETY: as above.
    let r = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32>(XINPUT_GET.load(Ordering::Acquire))(slot, state) };
    if r == 0 && !state.is_null() {
        // SAFETY: filled by the call.
        let pad = unsafe { &mut (*state).Gamepad };
        if ALL_KEPT.load(Ordering::Acquire) {
            *pad = unsafe { std::mem::zeroed() };
        } else {
            pad.wButtons &= !(PAD_KEPT.load(Ordering::Relaxed) as u16);
        }
    }
    r
}

/// SDL's gamepad buttons as XInput's.
const SDL_BUTTONS: [u32; 15] = [A, B, 0x4000, 0x8000, 0x0020, 0, 0x0010, LEFT_THUMB, RIGHT_THUMB, LEFT_SHOULDER, RIGHT_SHOULDER, DPAD_UP, DPAD_DOWN, DPAD_LEFT, DPAD_RIGHT];

unsafe extern "C" fn sdl_button(pad: *mut c_void, button: i32) -> bool {
    // SAFETY: as above.
    let held = unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut c_void, i32) -> bool>(SDL_BUTTON.load(Ordering::Acquire))(pad, button) };
    let Some(&bit) = usize::try_from(button).ok().and_then(|b| SDL_BUTTONS.get(b)) else { return held };
    if held {
        SDL_HELD_AT[button as usize].store(ms(), Ordering::Relaxed);
    }
    if ALL_KEPT.load(Ordering::Acquire) || bit & PAD_KEPT.load(Ordering::Relaxed) != 0 {
        return false;
    }
    held
}

unsafe extern "C" fn sdl_axis(pad: *mut c_void, axis: i32) -> i16 {
    // SAFETY: as above.
    let v = unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut c_void, i32) -> i16>(SDL_AXIS.load(Ordering::Acquire))(pad, axis) };
    if axis == 1 && (v.unsigned_abs() > 8000 || SDL_LEFT_Y.load(Ordering::Relaxed).unsigned_abs() <= 8000) {
        // SDL's up-down is down positive; XInput's up positive.
        SDL_LEFT_Y.store(-i32::from(v), Ordering::Relaxed);
        SDL_LEFT_Y_AT.store(ms(), Ordering::Relaxed);
    }
    if ALL_KEPT.load(Ordering::Acquire) {
        return 0;
    }
    v
}

// ---- Putting them in -----------------------------------------------------------------------

/// Puts `detour` in `slot`; what was there before is in `keep` first, and returned.
unsafe fn swap_slot(slot: *mut usize, detour: usize, keep: &AtomicUsize) -> Option<usize> {
    // SAFETY: the caller's slot is one of a mapped module's, and stays.
    unsafe {
        let mut old: PAGE_PROTECTION_FLAGS = 0;
        if VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut old) == 0 {
            return None;
        }
        // Another mod may write the slot at the same moment: what was there is kept first, and the
        // slot changed only if it still holds that.
        let at = AtomicUsize::from_ptr(slot);
        let mut before = at.load(Ordering::Acquire);
        loop {
            keep.store(before, Ordering::Release);
            match at.compare_exchange(before, detour, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(now) => before = now,
            }
        }
        let mut was = 0;
        VirtualProtect(slot.cast(), 8, old, &mut was);
        Some(before)
    }
}

/// The slot of `function` from `dll` in the *delay* imports of the module at `base`: Windows'
/// loader does not fill those, the module's own code does at its first call of the function, and
/// until then they point into the module itself.
unsafe fn delay_slot(base: usize, dll: &str, function: &str) -> Option<*mut usize> {
    // SAFETY: as `patch_import`.
    unsafe {
        let rd32 = |at: usize| (at as *const u32).read_unaligned();
        if (base as *const u16).read_unaligned() != 0x5A4D {
            return None;
        }
        let nt = base + rd32(base + 0x3C) as usize;
        if rd32(nt) != 0x4550 {
            return None;
        }
        // Data directory 13; each entry is 32 bytes, its offsets from the base (attribute 1).
        let table = rd32(nt + 24 + 0x70 + 13 * 8) as usize;
        if table == 0 {
            return None;
        }
        let mut desc = base + table;
        while rd32(desc + 4) != 0 {
            let dll_name = std::ffi::CStr::from_ptr((base + rd32(desc + 4) as usize) as *const std::ffi::c_char).to_string_lossy();
            if rd32(desc) & 1 != 0 && dll_name.eq_ignore_ascii_case(dll) {
                let (slots, names) = (base + rd32(desc + 12) as usize, base + rd32(desc + 16) as usize);
                for i in 0.. {
                    let thunk = ((names + 8 * i) as *const u64).read_unaligned();
                    if thunk == 0 {
                        break;
                    }
                    if thunk & (1 << 63) == 0 && std::ffi::CStr::from_ptr((base + thunk as usize + 2) as *const std::ffi::c_char).to_bytes() == function.as_bytes() {
                        return Some((slots + 8 * i) as *mut usize);
                    }
                }
            }
            desc += 32;
        }
        None
    }
}

/// Whether `at` is inside the module at `base`.
unsafe fn inside(base: usize, at: usize) -> bool {
    // SAFETY: a mapped module's headers.
    let size = unsafe { ((base + ((base + 0x3C) as *const u32).read_unaligned() as usize + 24 + 56) as *const u32).read_unaligned() } as usize;
    (base..base + size).contains(&at)
}

/// Puts `detour` in the import slot of `function` from `dll` of the module at `base`; what was
/// there before is in `keep` before the slot changes (a call on another thread may reach the detour
/// at once, and it calls on through `keep`). `None` if the module does not import it by name.
unsafe fn patch_import(base: usize, dll: &str, function: &str, detour: usize, keep: &AtomicUsize) -> Option<usize> {
    // SAFETY: the caller's module is mapped; every offset is read inside its headers' bounds as
    // the loader wrote them.
    unsafe {
        let rd32 = |at: usize| (at as *const u32).read_unaligned();
        if (base as *const u16).read_unaligned() != 0x5A4D {
            return None;
        }
        let nt = base + rd32(base + 0x3C) as usize;
        if rd32(nt) != 0x4550 {
            return None;
        }
        // The optional header's import directory (PE32+: data directory 1 at +0x78 + 8).
        let opt = nt + 24;
        let imports = rd32(opt + 0x78) as usize;
        if imports == 0 {
            return None;
        }
        let mut desc = base + imports;
        loop {
            let names = rd32(desc) as usize;
            let name = rd32(desc + 12) as usize;
            let slots = rd32(desc + 16) as usize;
            if name == 0 && slots == 0 {
                return None;
            }
            let dll_name = std::ffi::CStr::from_ptr((base + name) as *const std::ffi::c_char).to_string_lossy();
            if dll_name.eq_ignore_ascii_case(dll) && names != 0 {
                let mut i = 0;
                loop {
                    let thunk = ((base + names + 8 * i) as *const u64).read_unaligned();
                    if thunk == 0 {
                        break;
                    }
                    if thunk & (1 << 63) == 0 {
                        let f = std::ffi::CStr::from_ptr((base + thunk as usize + 2) as *const std::ffi::c_char);
                        if f.to_bytes() == function.as_bytes() {
                            return swap_slot((base + slots + 8 * i) as *mut usize, detour, keep);
                        }
                    }
                    i += 1;
                }
            }
            desc += 20;
        }
    }
}

/// Puts DriveHUD's functions in the port's executable's import slots. Once.
pub fn start() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        // SAFETY: our own process's executable.
        let exe = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let name = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "the port".into());
        let put = |dll: &str, f: &str, detour: usize, keep: &AtomicUsize| {
            // SAFETY: the executable is mapped; the detour has the function's signature.
            match unsafe { patch_import(exe, dll, f, detour, keep) } {
                Some(_) => {
                    crate::log!("input: {f} of {name} goes through DriveHUD");
                    true
                }
                None => {
                    crate::log!("input: {name} does not import {f} from {dll}");
                    false
                }
            }
        };
        put("user32.dll", "GetAsyncKeyState", get_async_key_state as *const () as usize, &GET_ASYNC);
        put("user32.dll", "GetRawInputData", get_raw_input_data as *const () as usize, &GET_RAW);
        // SAFETY: as above.
        if let Some(slot) = unsafe { delay_slot(exe, "xinput1_4.dll", "XInputGetState") } {
            crate::log!("input: {name} finds XInputGetState at its first use of it: DriveHUD waits for that");
            XINPUT_LATE.store(slot as usize, Ordering::Release);
        } else {
            put("xinput1_4.dll", "XInputGetState", xinput_get_state as *const () as usize, &XINPUT_GET);
        }
    });
}

/// The port's delay-import slot of `XInputGetState` while it is still to be changed (larp-more-better;
/// changed before the port's first call, the port's own code would write over it).
static XINPUT_LATE: AtomicUsize = AtomicUsize::new(0);

/// Puts DriveHUD's function in that slot once the port has filled it. Called at each poll.
pub fn hook_xinput_late() {
    let slot = XINPUT_LATE.load(Ordering::Acquire);
    if slot == 0 {
        return;
    }
    // SAFETY: a slot of our own process's executable (`delay_slot`).
    unsafe {
        let exe = GetModuleHandleW(std::ptr::null()) as usize;
        if inside(exe, (*(slot as *const AtomicUsize)).load(Ordering::Acquire)) {
            return;
        }
        XINPUT_LATE.store(0, Ordering::Release);
        match swap_slot(slot as *mut usize, xinput_get_state as *const () as usize, &XINPUT_GET) {
            Some(_) => crate::log!("input: XInputGetState goes through DriveHUD"),
            None => crate::log!("input: XInputGetState's slot could not be changed"),
        }
    }
}

/// Hooks SDL's two read functions once SDL3.dll is loaded (vodka loads it when the game first asks
/// for input). Called at each poll until done.
pub fn hook_sdl() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.load(Ordering::Relaxed) {
        return;
    }
    let name: Vec<u16> = "SDL3.dll\0".encode_utf16().collect();
    // SAFETY: a plain query.
    let sdl = unsafe { GetModuleHandleW(name.as_ptr()) };
    if sdl.is_null() {
        return;
    }
    DONE.store(true, Ordering::Relaxed);
    for (f, detour, keep) in [(c"SDL_GetGamepadButton", sdl_button as *const () as usize, &SDL_BUTTON), (c"SDL_GetGamepadAxis", sdl_axis as *const () as usize, &SDL_AXIS)] {
        // SAFETY: a loaded module and a terminated name.
        let Some(at) = (unsafe { GetProcAddress(sdl, f.as_ptr().cast()) }) else {
            crate::log!("input: SDL3.dll has no {}", f.to_string_lossy());
            continue;
        };
        // SAFETY: SDL's own function, and ours has its signature.
        match unsafe { crate::hooks::hook(at as *mut c_void, detour as *mut c_void, keep) } {
            Ok(()) => {
                crate::log!("input: {} hooked", f.to_string_lossy());
            }
            Err(e) => crate::log!("input: {} not hooked: {e}", f.to_string_lossy()),
        }
    }
}

// ---- Reading -------------------------------------------------------------------------------

/// Whether a window of this process has the keyboard.
pub fn focused() -> bool {
    // SAFETY: plain queries.
    unsafe {
        let w = GetForegroundWindow();
        if w.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        pid == std::process::id()
    }
}

/// The keys held now (none without focus), as vodka reads them: left and right modifiers, no
/// mouse buttons.
pub fn keys() -> Vec<u8> {
    if !focused() {
        return Vec::new();
    }
    (0x08..=0xFE_u8).filter(|vk| !(0x10..=0x12).contains(vk)).filter(|&vk| below_key(i32::from(vk)) < 0).collect()
}

/// Whether SDL answered that less than 60 ms ago (0: it never did, also in the first moments).
fn lately(at: &AtomicU64, now: u64) -> bool {
    let at = at.load(Ordering::Relaxed);
    at != 0 && now.saturating_sub(at) < 60
}

/// The pads' buttons held now (XInput's bits, all pads together) and the left stick's up-down
/// (-1 to 1, up positive) of the one pushed furthest.
pub fn pad() -> (u32, f32) {
    let mut buttons = 0u32;
    let mut y = 0i32;
    for slot in 0..4 {
        let mut s: XINPUT_STATE = unsafe { std::mem::zeroed() };
        // SAFETY: ours to fill.
        if unsafe { XInputGetState(slot, &mut s) } == 0 {
            buttons |= u32::from(s.Gamepad.wButtons);
            let ly = i32::from(s.Gamepad.sThumbLY);
            if ly.abs() > y.abs() {
                y = ly;
            }
        }
    }
    // What SDL answered vodka in the last 60 ms (a DualSense, which XInput does not list).
    let now = ms();
    for (i, at) in SDL_HELD_AT.iter().enumerate() {
        if i < SDL_BUTTONS.len() && lately(at, now) {
            buttons |= SDL_BUTTONS[i];
        }
    }
    if lately(&SDL_LEFT_Y_AT, now) {
        let sy = SDL_LEFT_Y.load(Ordering::Relaxed);
        if sy.abs() > y.abs() {
            y = sy;
        }
    }
    (buttons, (y as f32 / 32767.0).clamp(-1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is kept is one for the whole program: one test at a time.
    static KEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn nothing_is_held_in_the_first_moments() {
        assert!(!lately(&AtomicU64::new(0), 0) && !lately(&AtomicU64::new(0), 30));
        assert!(lately(&AtomicU64::new(1), 30) && !lately(&AtomicU64::new(1), 61));
    }

    #[test]
    fn kept_keys_are_kept() {
        let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
        keep(false, &[b'1', 0x72, 0xFE], 0);
        assert!(key_kept(i32::from(b'1')) && key_kept(0x72) && key_kept(0xFE));
        assert!(!key_kept(i32::from(b'2')) && !key_kept(0x71));
        keep(true, &[], 0);
        assert!(key_kept(0x41));
        keep(false, &[], 0);
        assert!(!key_kept(0x41));
    }

    /// A made-up pad: A, B and d-pad down held, the left stick up.
    unsafe extern "system" fn made_up_pad(slot: u32, state: *mut XINPUT_STATE) -> u32 {
        if slot != 0 {
            return 1167;
        }
        // SAFETY: the test's own.
        unsafe {
            (*state).Gamepad.wButtons = (A | B | DPAD_DOWN) as u16;
            (*state).Gamepad.sThumbLY = 32767;
        }
        0
    }
    unsafe extern "C" fn made_up_button(_: *mut c_void, button: i32) -> bool {
        button == 1 || button == 12
    }
    unsafe extern "C" fn made_up_axis(_: *mut c_void, axis: i32) -> i16 {
        if axis == 1 { -32768 } else { 0 }
    }

    #[test]
    fn a_pad_is_kept_from_the_game_and_read_all_the_same() {
        let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
        XINPUT_GET.store(made_up_pad as *const () as usize, Ordering::Release);
        SDL_BUTTON.store(made_up_button as *const () as usize, Ordering::Release);
        SDL_AXIS.store(made_up_axis as *const () as usize, Ordering::Release);
        let game = |slot| {
            // SAFETY: plain data; the detours call the functions above.
            let mut s: XINPUT_STATE = unsafe { std::mem::zeroed() };
            let r = unsafe { xinput_get_state(slot, &mut s) };
            (r, u32::from(s.Gamepad.wButtons), s.Gamepad.sThumbLY)
        };
        let null = std::ptr::null_mut();
        // The menu closed: all of it reaches the game.
        keep(false, &[], 0);
        assert_eq!(game(0), (0, A | B | DPAD_DOWN, 32767));
        assert_eq!(game(1).0, 1167, "no pad there");
        // SAFETY: the detours take any pointer here.
        unsafe {
            assert!(sdl_button(null, 1) && sdl_button(null, 12) && !sdl_button(null, 0) && !sdl_button(null, 99));
            assert_eq!(sdl_axis(null, 1), -32768);
        }
        // One button kept: only that one.
        keep(false, &[], DPAD_DOWN);
        assert_eq!(game(0), (0, A | B, 32767));
        assert!(unsafe { sdl_button(null, 1) && !sdl_button(null, 12) });
        // The menu open: a pad at rest, and DriveHUD reads what is held.
        keep(true, &[], 0);
        assert_eq!(game(0), (0, 0, 0));
        assert!(unsafe { !sdl_button(null, 1) && !sdl_button(null, 12) && sdl_axis(null, 1) == 0 });
        let (buttons, up) = pad();
        assert!(buttons & (B | DPAD_DOWN) == B | DPAD_DOWN && up == 1.0, "{buttons:#x} {up}");
        keep(false, &[], 0);
    }

    /// A made-up module: its delay imports have `XInputGetState` second.
    #[test]
    fn a_late_import_is_found_and_waited_for() {
        #[repr(align(4096))]
        struct Page([u8; 4096]);
        let mut p = Box::new(Page([0; 4096]));
        let mut put = |at: usize, b: &[u8]| p.0[at..at + b.len()].copy_from_slice(b);
        put(0, &0x5A4Du16.to_le_bytes());
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, &0x4550u32.to_le_bytes());
        put(0x80 + 24 + 56, &4096u32.to_le_bytes());
        put(0x80 + 24 + 0x70 + 13 * 8, &0x400u32.to_le_bytes());
        for (i, v) in [1u32, 0x500, 0, 0x600, 0x700].iter().enumerate() {
            put(0x400 + 4 * i, &v.to_le_bytes());
        }
        put(0x500, b"XINPUT1_4.dll\0");
        put(0x700, &0x800u64.to_le_bytes());
        put(0x708, &0x820u64.to_le_bytes());
        put(0x802, b"XInputSetState\0");
        put(0x822, b"XInputGetState\0");
        let base = p.0.as_ptr() as usize;
        // SAFETY: the page above is laid out as a module's.
        unsafe {
            assert_eq!(delay_slot(base, "xinput1_4.dll", "XInputGetState"), Some((base + 0x608) as *mut usize));
            assert_eq!(delay_slot(base, "xinput1_4.dll", "XInputEnable"), None);
            assert_eq!(delay_slot(base, "user32.dll", "XInputGetState"), None);
            assert!(inside(base, base + 0x900) && !inside(base, base + 4096) && !inside(base, 0x1234));
            let kept = AtomicUsize::new(0);
            let slot = (base + 0x608) as *mut usize;
            *slot = 0x7777;
            assert_eq!(swap_slot(slot, 0x1234, &kept), Some(0x7777));
            assert_eq!((*slot, kept.load(Ordering::Relaxed)), (0x1234, 0x7777));
        }
    }

    #[test]
    fn our_own_imports_are_found() {
        // The test executable imports from kernel32 by name: a slot is found and put back.
        // The other tests call it meanwhile: what stands in the slot for a moment hands them on.
        static KEEP: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn hands_on() -> u32 {
            // SAFETY: the function that was in the slot, kept before the slot changed.
            unsafe { std::mem::transmute::<usize, extern "system" fn() -> u32>(KEEP.load(Ordering::Acquire))() }
        }
        // SAFETY: our own executable.
        let exe = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        // SAFETY: as above; the slot gets its own value back at once.
        let before = unsafe { patch_import(exe, "kernel32.dll", "GetCurrentProcessId", hands_on as usize, &KEEP) };
        if let Some(b) = before {
            assert_eq!(KEEP.load(Ordering::Relaxed), b, "kept before the slot changed");
            let last = AtomicUsize::new(0);
            let again = unsafe { patch_import(exe, "kernel32.dll", "GetCurrentProcessId", b, &last) };
            assert_eq!(again, Some(hands_on as usize));
        }
        assert_eq!(unsafe { patch_import(exe, "nothere.dll", "Nothing", 1, &AtomicUsize::new(0)) }, None);
    }
}
