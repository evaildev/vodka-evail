//! Inline hooks by MinHook (built in, `build.rs`): a function's first bytes jump to ours, and the
//! trampoline runs what they did. Never taken out again: taking one out in another order than
//! another mod's would break the chain.
//!
//! No thread is halted for it (MinHook itself does; changed in `minhook/src/hook.c`): two mods that
//! halt every other thread at the same moment halt each other, and the game never starts.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

unsafe extern "system" {
    fn MH_Initialize() -> i32;
    fn MH_CreateHook(target: *mut c_void, detour: *mut c_void, original: *mut *mut c_void) -> i32;
    fn MH_EnableHook(target: *mut c_void) -> i32;
    fn MH_RemoveHook(target: *mut c_void) -> i32;
    fn MH_WriteHookAgain(target: *mut c_void) -> i32;
}

const MH_OK: i32 = 0;
const MH_ERROR_ALREADY_INITIALIZED: i32 = 1;
/// DriveHUD's own: another mod changed the function while the hook was made. Nothing was written.
const MH_ERROR_CHANGED: i32 = 100;
/// How often a hook is made again after that.
const TRIES: usize = 8;

fn ready() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    // SAFETY: MinHook's own start; it may be called once.
    *READY.get_or_init(|| matches!(unsafe { MH_Initialize() }, MH_OK | MH_ERROR_ALREADY_INITIALIZED))
}

/// Puts `detour` on `target`; the trampoline that runs the original is in `original` before the
/// hook is turned on (a call on another thread may reach the detour at once, and the detour calls
/// the original through it).
///
/// # Safety
/// `target` is a function's start, and `detour` has its signature.
pub unsafe fn hook(target: *mut c_void, detour: *mut c_void, original_at: &AtomicUsize) -> Result<(), String> {
    if !ready() {
        return Err("MinHook did not start".into());
    }
    for _ in 0..TRIES {
        let mut original = std::ptr::null_mut();
        // SAFETY: as the caller says.
        let made = unsafe { MH_CreateHook(target, detour, &mut original) };
        if made != MH_OK {
            return Err(format!("MinHook error {made} making the hook at {target:p}"));
        }
        original_at.store(original as usize, Ordering::Release);
        // SAFETY: just made, its original kept.
        match unsafe { MH_EnableHook(target) } {
            MH_OK => return Ok(()),
            // SAFETY: just made and not on: nothing runs its trampoline.
            MH_ERROR_CHANGED => unsafe {
                MH_RemoveHook(target);
            },
            on => return Err(format!("MinHook error {on} turning on the hook at {target:p}")),
        }
    }
    Err(format!("the function at {target:p} keeps changing (another mod?)"))
}

/// Writes a hook's jump anew where another program put back the bytes from before it.
///
/// # Safety
/// `target` was hooked with [`hook`].
pub unsafe fn write_again(target: *mut c_void) -> Result<(), String> {
    // SAFETY: as the caller says; nothing is written where the bytes are others by now.
    match unsafe { MH_WriteHookAgain(target) } {
        MH_OK => Ok(()),
        MH_ERROR_CHANGED => Err("it changed again".into()),
        e => Err(format!("MinHook error {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_SUSPEND_RESUME};

    /// `mov eax, 21; ret`: its first instruction is as long as the jump.
    const F21: [u8; 6] = [0xB8, 21, 0, 0, 0, 0xC3];
    /// `xor eax, eax; ret`, then other code at once: the jump goes into the padding above.
    const SHORT: [u8; 8] = [0x31, 0xC0, 0xC3, 0x90, 0x48, 0x89, 0xC8, 0xC3];
    const ROOM: usize = 0x1_0000;

    type F = extern "C" fn() -> i32;

    /// A code block with the functions at the given places, between int3s.
    fn code(functions: &[(usize, &[u8])]) -> usize {
        let mut old = 0;
        // SAFETY: a fresh block of our own.
        unsafe {
            let p = VirtualAlloc(std::ptr::null(), ROOM, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) as usize;
            assert!(p != 0);
            std::ptr::write_bytes(p as *mut u8, 0xCC, ROOM);
            for (at, f) in functions {
                std::ptr::copy_nonoverlapping(f.as_ptr(), (p + at) as *mut u8, f.len());
            }
            assert!(VirtualProtect(p as *const _, ROOM, PAGE_EXECUTE_READ, &mut old) != 0);
            p
        }
    }

    fn call(at: usize) -> i32 {
        // SAFETY: one of the functions above.
        let f: F = unsafe { std::mem::transmute(at) };
        f()
    }

    extern "C" fn forty_two() -> i32 {
        42
    }

    /// Wherever the function lies: in one 8-byte write, in one of 16, over both, and with its jump
    /// above it. The original still runs through the trampoline.
    #[test]
    fn hooked_wherever_it_lies() {
        let at = code(&[(0x100, &F21), (0x204, &F21), (0x30D, &F21), (0x400, &SHORT)]);
        for (offset, was) in [(0x100, 21), (0x204, 21), (0x30D, 21), (0x400, 0)] {
            let f = at + offset;
            assert_eq!(call(f), was);
            let original = AtomicUsize::new(0);
            // SAFETY: our own function, and the detour has its signature.
            unsafe { hook(f as *mut c_void, forty_two as *mut c_void, &original) }.unwrap();
            assert_eq!(call(f), 42, "at {offset:#x}");
            assert_eq!(call(original.load(Ordering::Acquire)), was, "at {offset:#x}");
        }
    }

    /// Another mod's jump that came after the trampoline was made is left alone.
    #[test]
    fn a_function_changed_meanwhile_is_not_written() {
        assert!(ready());
        let f = code(&[(0, &F21)]);
        let mut original = std::ptr::null_mut();
        let mut old = 0;
        // SAFETY: our own function.
        unsafe {
            assert_eq!(MH_CreateHook(f as *mut c_void, forty_two as *mut c_void, &mut original), MH_OK);
            VirtualProtect(f as *const _, 8, windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE, &mut old);
            *((f + 1) as *mut u8) = 22;
            assert_eq!(MH_EnableHook(f as *mut c_void), MH_ERROR_CHANGED);
            assert_eq!(call(f), 22, "untouched");
            assert_eq!(MH_RemoveHook(f as *mut c_void), MH_OK);
            let original = AtomicUsize::new(0);
            hook(f as *mut c_void, forty_two as *mut c_void, &original).unwrap();
            assert_eq!((call(f), call(original.load(Ordering::Acquire))), (42, 22));
        }
    }

    /// Another program puts back the bytes it read before DriveHUD came.
    #[test]
    fn a_hook_taken_out_is_written_again() {
        let f = code(&[(0x20, &F21)]) + 0x20;
        let original = AtomicUsize::new(0);
        let mut old = 0;
        // SAFETY: our own function.
        unsafe {
            hook(f as *mut c_void, forty_two as *mut c_void, &original).unwrap();
            VirtualProtect(f as *const _, 8, windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE, &mut old);
            std::ptr::copy_nonoverlapping(F21.as_ptr(), f as *mut u8, F21.len());
            assert_eq!(call(f), 21, "taken out");
            write_again(f as *mut c_void).unwrap();
            assert_eq!((call(f), call(original.load(Ordering::Acquire))), (42, 21));
            *((f + 1) as *mut u8) = 0;
            assert!(write_again(f as *mut c_void).is_err(), "another's bytes are left alone");
        }
    }

    #[repr(C)]
    struct ThreadEntry32 {
        size: u32,
        usage: u32,
        thread_id: u32,
        owner_process_id: u32,
        base_pri: i32,
        delta_pri: i32,
        flags: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
        fn Thread32First(snap: HANDLE, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snap: HANDLE, entry: *mut ThreadEntry32) -> i32;
    }

    /// What another mod's MinHook does for each hook: halts every other thread, then lets them go.
    fn halt_all_others_once(threads: &mut Vec<HANDLE>) {
        // SAFETY: plain Win32 calls with our own buffers; `threads` has room, so nothing is
        // allocated while the others are halted.
        unsafe {
            let snap = CreateToolhelp32Snapshot(4, 0);
            assert!(snap != INVALID_HANDLE_VALUE);
            let mut e: ThreadEntry32 = std::mem::zeroed();
            e.size = size_of::<ThreadEntry32>() as u32;
            let mut more = Thread32First(snap, &mut e) != 0;
            while more && threads.len() < threads.capacity() {
                if e.owner_process_id == GetCurrentProcessId() && e.thread_id != GetCurrentThreadId() {
                    let h = OpenThread(THREAD_SUSPEND_RESUME, 0, e.thread_id);
                    if !h.is_null() {
                        threads.push(h);
                    }
                }
                more = Thread32Next(snap, &mut e) != 0;
            }
            CloseHandle(snap);
            for &h in threads.iter() {
                SuspendThread(h);
            }
            for &h in threads.iter() {
                ResumeThread(h);
                CloseHandle(h);
            }
            threads.clear();
        }
    }

    const MANY: usize = 1500;

    /// The process [`a_mod_that_halts_every_thread_does_not_stop_us`] starts: hooks go in while
    /// another thread keeps halting all the others and four more run the functions.
    #[test]
    #[ignore = "run by a_mod_that_halts_every_thread_does_not_stop_us"]
    fn the_race_itself() {
        let functions: Vec<(usize, &[u8])> = (0..MANY).map(|i| (i * 32, &F21[..])).collect();
        let at = code(&functions);
        static STOP: AtomicBool = AtomicBool::new(false);
        let mut all = Vec::new();
        for _ in 0..4 {
            all.push(std::thread::spawn(move || {
                while !STOP.load(Ordering::Relaxed) {
                    for i in 0..MANY {
                        let n = call(at + i * 32);
                        assert!(n == 21 || n == 42, "{n}");
                    }
                }
            }));
        }
        all.push(std::thread::spawn(|| {
            let mut room = Vec::with_capacity(256);
            while !STOP.load(Ordering::Relaxed) {
                halt_all_others_once(&mut room);
            }
        }));
        let start = Instant::now();
        let originals: Vec<AtomicUsize> = (0..MANY).map(|_| AtomicUsize::new(0)).collect();
        for (i, original) in originals.iter().enumerate() {
            // SAFETY: our own function, and the detour has its signature.
            unsafe { hook((at + i * 32) as *mut c_void, forty_two as *mut c_void, original) }.unwrap();
        }
        STOP.store(true, Ordering::Relaxed);
        for t in all {
            t.join().unwrap();
        }
        assert!((0..MANY).all(|i| call(at + i * 32) == 42));
        println!("{MANY} hooks in {} ms", start.elapsed().as_millis());
    }

    /// Issue seen on 2026-12-22: DriveHUD and ViceHook halted each other while the game started.
    #[test]
    fn a_mod_that_halts_every_thread_does_not_stop_us() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "hooks::tests::the_race_itself", "--ignored", "--nocapture"])
            .spawn()
            .unwrap();
        let start = Instant::now();
        loop {
            if let Some(s) = child.try_wait().unwrap() {
                assert!(s.success(), "{s}");
                break;
            }
            if start.elapsed() > Duration::from_secs(60) {
                child.kill().unwrap();
                panic!("the two halted each other");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
