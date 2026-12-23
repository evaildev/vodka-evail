//! A stand-in for overlays that do not share `Present`, for `testapp` (`TESTAPP_BEFORE`, `_RACE`,
//! `_LATE`): what a real one did to DriveHUD in issue 11 is not known, these are the ways there are.
//! `OVERLAY_MODE`:
//! `restore`: puts back the bytes dxgi.dll's file has at the start of `Present` and `Present1`;
//! `over`: the same, then its own hook on them;
//! `swap`: its jump there, taken out for the call of the original and written again after it.
//! `OVERLAY_DELAY_MS`: how long it waits first.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, Interface, w};

static AT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static BELOW: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static CLEAN: std::sync::Mutex<[[u8; LONG]; 2]> = std::sync::Mutex::new([[0; LONG]; 2]);
static CALLS: AtomicUsize = AtomicUsize::new(0);

type PresentFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
type Present1Fn = unsafe extern "system" fn(*mut c_void, u32, u32, *const c_void) -> HRESULT;

const LONG: usize = 14;

/// Writes 14 bytes over a function's start.
unsafe fn write(at: usize, bytes: &[u8; LONG]) {
    unsafe {
        let mut old = 0;
        assert!(VirtualProtect(at as *const c_void, LONG, PAGE_EXECUTE_READWRITE, &mut old) != 0);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, LONG);
        VirtualProtect(at as *const c_void, LONG, old, &mut old);
    }
}

/// `jmp [rip]; address`.
fn jump(to: usize) -> [u8; LONG] {
    let mut j = [0u8; LONG];
    j[..2].copy_from_slice(&[0xFF, 0x25]);
    j[6..].copy_from_slice(&to.to_le_bytes());
    j
}

/// The function's own start, then on behind it.
unsafe fn trampoline(at: usize, clean: &[u8; LONG]) -> usize {
    // Present's and Present1's first instructions end after 14 bytes in the dxgi.dll this is for.
    assert_eq!((clean[0], clean[5], clean[10]), (0x48, 0x48, 0x55), "another dxgi.dll: look at its first bytes");
    unsafe {
        let p = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
        std::ptr::copy_nonoverlapping(clean.as_ptr(), p as *mut u8, LONG);
        std::ptr::copy_nonoverlapping(jump(at + LONG).as_ptr(), (p + LONG) as *mut u8, LONG);
        p
    }
}

unsafe extern "system" fn over(this: *mut c_void, i: u32, f: u32) -> HRESULT {
    CALLS.fetch_add(1, Ordering::Relaxed);
    unsafe { std::mem::transmute::<usize, PresentFn>(BELOW[0].load(Ordering::Acquire))(this, i, f) }
}
unsafe extern "system" fn over1(this: *mut c_void, i: u32, f: u32, p: *const c_void) -> HRESULT {
    unsafe { std::mem::transmute::<usize, Present1Fn>(BELOW[1].load(Ordering::Acquire))(this, i, f, p) }
}
unsafe extern "system" fn swap(this: *mut c_void, i: u32, f: u32) -> HRESULT {
    CALLS.fetch_add(1, Ordering::Relaxed);
    let at = AT[0].load(Ordering::Acquire);
    unsafe {
        write(at, &CLEAN.lock().unwrap()[0]);
        let r = std::mem::transmute::<usize, PresentFn>(at)(this, i, f);
        write(at, &jump(swap as *const () as usize));
        r
    }
}

/// The first 14 bytes at `rva` in the DLL's file.
fn in_the_file(module: HMODULE, rva: usize) -> [u8; LONG] {
    let mut path = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    let file = std::fs::read(String::from_utf16_lossy(&path[..n])).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let u16_at = |at: usize| u16::from_le_bytes(file[at..at + 2].try_into().unwrap()) as usize;
    let pe = u32_at(0x3C);
    let sections = pe + 24 + u16_at(pe + 20);
    for s in 0..u16_at(pe + 6) {
        let s = sections + 40 * s;
        let (size, start, raw) = (u32_at(s + 8), u32_at(s + 12), u32_at(s + 20));
        if (start..start + size).contains(&rva) {
            let at = raw + rva - start;
            return file[at..at + LONG].try_into().unwrap();
        }
    }
    panic!("not in the file");
}

fn start() {
    // `OVERLAY_DELAY_MS`: only then.
    std::thread::sleep(std::time::Duration::from_millis(std::env::var("OVERLAY_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
    let mode = std::env::var("OVERLAY_MODE").unwrap_or_default();
    unsafe {
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 8, 8, None, None, None, None).unwrap();
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC { Width: 8, Height: 8, Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            OutputWindow: HWND(hwnd.0),
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let (mut chain, mut device) = (None, None);
        D3D11CreateDeviceAndSwapChain(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&desc), Some(&mut chain), Some(&mut device), None, None).unwrap();
        let chain: IDXGISwapChain = chain.unwrap();
        let dxgi = GetModuleHandleW(w!("dxgi.dll")).unwrap();
        let table = *(chain.as_raw() as *const *const usize);
        for (i, slot) in [8, 22].into_iter().enumerate() {
            let at = *table.add(slot);
            let clean = in_the_file(dxgi, at - dxgi.0 as usize);
            AT[i].store(at, Ordering::Release);
            CLEAN.lock().unwrap()[i] = clean;
            write(at, &clean);
            match mode.as_str() {
                "over" => {
                    BELOW[i].store(trampoline(at, &clean), Ordering::Release);
                    write(at, &jump([over as *const () as usize, over1 as *const () as usize][i]));
                }
                "swap" if i == 0 => write(at, &jump(swap as *const () as usize)),
                _ => {}
            }
        }
        drop(chain);
        let _ = DestroyWindow(hwnd);
    }
}

#[unsafe(no_mangle)]
#[allow(non_snake_case)]
extern "system" fn DllMain(_: *mut c_void, reason: u32, _: *mut c_void) -> i32 {
    if reason == 1 {
        std::thread::spawn(start);
    }
    1
}
