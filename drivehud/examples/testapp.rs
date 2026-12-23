//! A stand-in for vodka's presenting, to try drivehud.dll without the game: a window, a Direct3D 12
//! swap chain, a picture copied into each buffer with CopyResource and an "interface" drawn over it
//! (a white box in the lower right corner, where the game's choices show), as vodka does. Loads
//! the DLL with `DRIVEHUD_DEMO=1` (a stand-in mod writes the page), presents for a while, and
//! saves pictures of what was presented as BMP files.
//!
//! `cargo run --release --example testapp -- <drivehud.dll> <out folder> [format] [seconds] [keys]`
//! format: 8 (R8G8B8A8), 10 (R10G10B10A2), 10hdr (with the HDR10 colour space), 16 (RGBA16F).
//! `TESTAPP_SIZE=3840x2160` and `TESTAPP_ADAPTER=warp` (or a part of a card's name) in the environment change those.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, w};

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn barrier(r: &ID3D12Resource, a: D3D12_RESOURCE_STATES, b: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(r) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: a,
                StateAfter: b,
            }),
        },
    }
}

fn buffer(device: &ID3D12Device, size: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut r = None;
    unsafe { device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut r) }.unwrap();
    r.unwrap()
}

/// A pixel of the "game's picture" at (x, y), in the buffer's format (bytes).
fn scene_pixel(format: DXGI_FORMAT, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    // Sky above a road: a blue gradient, a grey band, stripes.
    let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
    let (r, g, b) = if fy < 0.55 {
        (0.25 + 0.3 * fy, 0.45 + 0.3 * fy, 0.85)
    } else if ((fx * 24.0) as u32 + (fy * 14.0) as u32) % 2 == 0 {
        (0.30, 0.32, 0.30)
    } else {
        (0.55, 0.45, 0.25)
    };
    match format {
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 1023.0) as u32;
            (q(r) | q(g) << 10 | q(b) << 20 | 3 << 30).to_le_bytes().to_vec()
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => {
            let half = |v: f32| half_bits(v * v);
            [half(r), half(g), half(b), half(1.0)].iter().flat_map(|h| h.to_le_bytes()).collect()
        }
        _ => vec![(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 255],
    }
}

fn half_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    sign | ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

fn half_to_f32(h: u16) -> f32 {
    let exp = ((h >> 10) & 0x1F) as i32;
    let man = (h & 0x3FF) as f32;
    let v = if exp == 0 { man / 1024.0 * 2f32.powi(-14) } else { (1.0 + man / 1024.0) * 2f32.powi(exp - 15) };
    if h & 0x8000 != 0 { -v } else { v }
}

fn save_bmp(path: &std::path::Path, data: &[u8], pitch: usize, w: u32, h: u32, format: DXGI_FORMAT) {
    let row = (w as usize * 3).div_ceil(4) * 4;
    let mut out = Vec::with_capacity(54 + row * h as usize);
    let size = 54 + row * h as usize;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in (0..h as usize).rev() {
        let mut line = Vec::with_capacity(row);
        for x in 0..w as usize {
            let (r, g, b) = match format {
                DXGI_FORMAT_R10G10B10A2_UNORM => {
                    let p = u32::from_le_bytes(data[y * pitch + 4 * x..][..4].try_into().unwrap());
                    ((p & 1023) as f32 / 1023.0, (p >> 10 & 1023) as f32 / 1023.0, (p >> 20 & 1023) as f32 / 1023.0)
                }
                DXGI_FORMAT_R16G16B16A16_FLOAT => {
                    let c = |i: usize| half_to_f32(u16::from_le_bytes(data[y * pitch + 8 * x + 2 * i..][..2].try_into().unwrap())).max(0.0).sqrt();
                    (c(0), c(1), c(2))
                }
                _ => {
                    let p = &data[y * pitch + 4 * x..][..4];
                    (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0)
                }
            };
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
            line.extend_from_slice(&[q(b), q(g), q(r)]);
        }
        line.resize(row, 0);
        out.extend_from_slice(&line);
    }
    std::fs::write(path, out).unwrap();
}

/// Loads the DLLs named in an environment variable.
fn load_all(name: &str) {
    for dll in std::env::var(name).unwrap_or_default().split(';').filter(|d| !d.is_empty()) {
        let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
        // SAFETY: a DLL the tester names.
        let module = unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) };
        println!("{name}: {dll}: {module:?}");
    }
}

/// The module an address lies in and how far in, or the address.
fn place(at: usize) -> String {
    use windows::Win32::System::LibraryLoader::*;
    let mut m = Default::default();
    // SAFETY: plain queries.
    unsafe {
        if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(at as *const u16), &mut m).is_err() {
            return format!("{at:#x}");
        }
        let mut path = [0u16; 520];
        let n = GetModuleFileNameW(Some(m), &mut path) as usize;
        let path = String::from_utf16_lossy(&path[..n]);
        format!("{}+{:#x}", path.rsplit('\\').next().unwrap_or_default(), at - m.0 as usize)
    }
}

/// Where a jump at `at` goes, through up to five of them.
fn jumps(mut at: usize) -> String {
    let mut said = place(at);
    for _ in 0..5 {
        // SAFETY: code of a loaded function.
        let b = unsafe { std::slice::from_raw_parts(at as *const u8, 16) };
        at = match b {
            [0xE9, a, b1, c, d, ..] => (at as i64 + 5 + i32::from_le_bytes([*a, *b1, *c, *d]) as i64) as usize,
            [0xFF, 0x25, a, b1, c, d, ..] => unsafe { *((at as i64 + 6 + i32::from_le_bytes([*a, *b1, *c, *d]) as i64) as *const usize) },
            [0x48, 0xB8, ..] if b[10] == 0xFF && b[11] == 0xE0 => usize::from_le_bytes(b[2..10].try_into().unwrap()),
            _ => break,
        };
        said += &format!(" -> {}", place(at));
    }
    said
}

/// What stands in the swap chain's table and at the start of its functions.
fn say_hooks(when: &str, chain: &IDXGISwapChain3) {
    println!("{when}:");
    for (slot, name) in [(8, "Present"), (22, "Present1"), (13, "ResizeBuffers"), (38, "SetColorSpace1")] {
        // SAFETY: a live swap chain's table.
        let at = unsafe { *(*(chain.as_raw() as *const *const usize)).add(slot) };
        println!("  {name}: {}", jumps(at));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dll = args.get(1).expect("the DLL");
    let out = std::path::PathBuf::from(args.get(2).expect("a folder for the pictures"));
    let fmt_arg = args.get(3).map(String::as_str).unwrap_or("8");
    let seconds: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(6.0);
    let press_keys = args.get(5).is_some_and(|k| k == "keys");
    let format = match fmt_arg {
        "10" | "10hdr" => DXGI_FORMAT_R10G10B10A2_UNORM,
        "16" => DXGI_FORMAT_R16G16B16A16_FLOAT,
        _ => DXGI_FORMAT_R8G8B8A8_UNORM,
    };
    std::fs::create_dir_all(&out).unwrap();
    let size = std::env::var("TESTAPP_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
    let (w, h): (u32, u32) = size.unwrap_or((1920, 1080));

    // `TESTAPP_BEFORE`, `TESTAPP_RACE`, `TESTAPP_LATE`: overlays' DLLs (`;` between them), loaded before
    // DriveHUD, `TESTAPP_RACE_MS` (0) after it is loaded, and two seconds into the presenting.
    load_all("TESTAPP_BEFORE");
    // The mod first, as vodka loads mods before anything else.
    unsafe { std::env::set_var("DRIVEHUD_DEMO", "1") };
    let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    let module = unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) };
    println!("loaded {dll}: {:?}", module.is_ok());
    std::thread::sleep(Duration::from_millis(std::env::var("TESTAPP_RACE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
    load_all("TESTAPP_RACE");
    std::thread::sleep(Duration::from_millis(1500));

    unsafe {
        let class = w!("DriveHUDTest");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: class, ..Default::default() });
        let mut rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let _ = AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("DriveHUD test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            40,
            40,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
        let mut device: Option<ID3D12Device> = None;
        // `TESTAPP_ADAPTER`: `warp` for Windows' own software card, or a part of a card's name.
        let wanted = std::env::var("TESTAPP_ADAPTER").unwrap_or_default().to_lowercase();
        let mut adapter: Option<IDXGIAdapter1> = None;
        if wanted == "warp" {
            adapter = Some(factory.EnumWarpAdapter().unwrap());
        } else if !wanted.is_empty() {
            adapter = (0..).map_while(|i| factory.EnumAdapters1(i).ok()).find(|a| String::from_utf16_lossy(&a.GetDesc1().unwrap().Description).to_lowercase().contains(&wanted));
            assert!(adapter.is_some(), "no card named {wanted}");
        }
        windows::Win32::Graphics::Direct3D12::D3D12CreateDevice(adapter.as_ref().map(|a| a.cast::<windows::core::IUnknown>().unwrap()).as_ref(), D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
        if let Some(a) = &adapter {
            println!("card: {}", String::from_utf16_lossy(&a.GetDesc1().unwrap().Description).trim_end_matches('\0'));
        }
        let device = device.unwrap();
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let chain: IDXGISwapChain3 = factory.CreateSwapChainForHwnd(&queue, hwnd, &desc, None, None).unwrap().cast().unwrap();
        if fmt_arg == "10hdr" {
            chain.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020).unwrap();
        }

        // `TESTAPP_TABLE=1`: the swap chain gets a table of its own, as some mods give it.
        if std::env::var_os("TESTAPP_TABLE").is_some() {
            let at = chain.as_raw() as *mut *const usize;
            let copy: Vec<usize> = std::slice::from_raw_parts(*at, 64).to_vec();
            *at = copy.leak().as_ptr();
        }

        // The game's picture, a texture of the buffers' size and format.
        let tex_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: w as u64,
            Height: h,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let mut scene: Option<ID3D12Resource> = None;
        device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }, D3D12_HEAP_FLAG_NONE, &tex_desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut scene).unwrap();
        let scene = scene.unwrap();
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0u64;
        device.GetCopyableFootprints(&tex_desc, 0, 1, 0, Some(&mut layout), None, None, Some(&mut total));
        let upload = buffer(&device, total, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let mut p = std::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).unwrap();
        let pitch = layout.Footprint.RowPitch as usize;
        for y in 0..h {
            for x in 0..w {
                let px = scene_pixel(format, x, y, w, h);
                std::ptr::copy_nonoverlapping(px.as_ptr(), (p as *mut u8).add(y as usize * pitch + x as usize * px.len()), px.len());
            }
        }
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        list.CopyTextureRegion(
            &D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&scene), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } },
            0,
            0,
            0,
            &D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&upload), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout } },
            None,
        );
        list.ResourceBarrier(&[barrier(&scene, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        list.Close().unwrap();
        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let event = CreateEventW(None, false, false, None).unwrap();
        let mut fv = 0u64;
        let mut wait = |queue: &ID3D12CommandQueue| {
            fv += 1;
            queue.Signal(&fence, fv).unwrap();
            fence.SetEventOnCompletion(fv, event).unwrap();
            WaitForSingleObject(event, 5000);
        };
        wait(&queue);

        let rtv_heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() }).unwrap();
        let rtv = rtv_heap.GetCPUDescriptorHandleForHeapStart();
        let readback_size = layout.Footprint.RowPitch as u64 * h as u64;
        let readback = buffer(&device, readback_size, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);

        let from = Instant::now();
        let mut frames = 0u32;
        let mut shots = 0;
        let mut worst = Duration::ZERO;
        let mut key_step = 0;
        let mut late = false;
        say_hooks("at the start", &chain);
        while from.elapsed().as_secs_f32() < seconds {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !late && from.elapsed().as_secs_f32() > 2.0 {
                late = true;
                load_all("TESTAPP_LATE");
                say_hooks("at two seconds", &chain);
            }
            // Keys: F3 opens the menu at 2 s, Down at 2.5 s, F3 closes at 4 s (only while our
            // window is in front).
            if press_keys {
                let t = from.elapsed().as_secs_f32();
                let at = [(2.0, 0x72u16), (2.5, 0x28), (4.0, 0x72)];
                if key_step < at.len() && t >= at[key_step].0 {
                    if GetForegroundWindow() == hwnd {
                        use windows::Win32::UI::Input::KeyboardAndMouse::*;
                        let vk = at[key_step].1;
                        let input = |up: bool| INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
                        };
                        SendInput(&[input(false)], std::mem::size_of::<INPUT>() as i32);
                        std::thread::sleep(Duration::from_millis(60));
                        SendInput(&[input(true)], std::mem::size_of::<INPUT>() as i32);
                        println!("pressed {vk:#x} at {t:.1} s");
                    } else {
                        println!("not in front: no key pressed");
                    }
                    key_step += 1;
                }
            }
            let t0 = Instant::now();
            let index = chain.GetCurrentBackBufferIndex();
            let back: ID3D12Resource = chain.GetBuffer(index).unwrap();
            alloc.Reset().unwrap();
            list.Reset(&alloc, None).unwrap();
            // As vodka: the picture copied in, then the interface drawn over it.
            list.ResourceBarrier(&[barrier(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&back, &scene);
            list.ResourceBarrier(&[barrier(&back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            device.CreateRenderTargetView(&back, None, rtv);
            // A "choice" in the lower right corner: a white box with a dark key cap.
            let white = [1.0f32, 1.0, 1.0, 1.0];
            let dark = [0.05f32, 0.05, 0.05, 1.0];
            let bx = w as i32 - 300;
            let by = h as i32 - 200;
            list.ClearRenderTargetView(rtv, &white, Some(&[RECT { left: bx, top: by, right: bx + 160, bottom: by + 36 }]));
            list.ClearRenderTargetView(rtv, &dark, Some(&[RECT { left: bx + 6, top: by + 6, right: bx + 30, bottom: by + 30 }]));
            list.ResourceBarrier(&[barrier(&back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT)]);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let _ = chain.Present(1, DXGI_PRESENT(0));
            worst = worst.max(t0.elapsed());
            frames += 1;
            wait(&queue);
            // Pictures of what was presented now and then.
            let t = from.elapsed().as_secs_f32();
            let due = [1.5f32, 3.0, seconds - 0.5];
            if shots < due.len() && t >= due[shots] {
                alloc.Reset().unwrap();
                list.Reset(&alloc, None).unwrap();
                list.ResourceBarrier(&[barrier(&back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let mut fp = layout;
                fp.Offset = 0;
                list.CopyTextureRegion(
                    &D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&readback), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: fp } },
                    0,
                    0,
                    0,
                    &D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&back), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } },
                    None,
                );
                list.ResourceBarrier(&[barrier(&back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT)]);
                list.Close().unwrap();
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                wait(&queue);
                let mut data = std::ptr::null_mut();
                readback.Map(0, None, Some(&mut data)).unwrap();
                let bytes = std::slice::from_raw_parts(data as *const u8, readback_size as usize);
                let name = out.join(format!("shot-{fmt_arg}-{shots}.bmp"));
                save_bmp(&name, bytes, layout.Footprint.RowPitch as usize, w, h, format);
                readback.Unmap(0, None);
                println!("saved {}", name.display());
                shots += 1;
            }
        }
        say_hooks("at the end", &chain);
        println!("{frames} frames in {seconds} s; slowest frame's recording and present {:.2} ms", worst.as_secs_f64() * 1000.0);
        let _ = DestroyWindow(hwnd);
        let _: *mut c_void = std::ptr::null_mut();
    }
}
