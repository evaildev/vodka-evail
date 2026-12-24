//! The DriveHUD mod itself: the Z-ROX speedometer (`zrox_speedometer.dll`, built in
//! the Evail source's `mods\examples\speedometer`), carried inside drivehud.dll.
//!
//! It is written to `<mods>\drivehud\zrox_speedometer.dll` (vodka loads only the top of `mods`) and
//! loaded by Windows' own `LoadLibraryExW`. A Z-ROX mod has no entry point, no imports and no TLS,
//! so loading it runs nothing of it; the loader maps its sections with their own protections,
//! rebases it and registers its unwind data, so a crash inside it is told by name and stack walks
//! pass through it. (Mapping it by hand would do the same with more code and none of that.)
//!
//! Then its link block (`ZROX_LINK`) gets what Z-ROX's patcher would have written, as Z-ROX's hot
//! reload does (`zrox_rt::hot`): the game's base and stamp, the game's import slots, its settings,
//! slot (0, 1) (one mod: its log stays `evail.log`, its store `mods\evail-speedometer`), and as
//! `hook_resume` the hook's trampoline.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::LoadLibraryExW;
use zrox_layout::{ACTION_EXPORT, ABI_VERSION, CONFIG_SIZE, HOOK_EXPORT, IMPORT_COUNT, LINK_EXPORT, LINK_MAGIC, STORE_EXPORT, UNLOAD_EXPORT, link_offsets as lo};
use zrox_rt::hot::{LinkValues, fill_link, find_export, fnv1a, is_dll};

use super::iat::IAT_RVA;

/// The mod, built before DriveHUD (`cargo build --release` in its folder).
pub static MOD_DLL: &[u8] =
    include_bytes!(env!("DRIVEHUD_MOD_DLL_PATH"));
/// Its settings, built in as Z-ROX's patcher embeds them.
pub static MOD_CONFIG: &str = include_str!(env!("DRIVEHUD_MOD_CONFIG_PATH"));
/// The file name it gets, and the folder under `mods`.
pub const MOD_FILE: &str = "zrox_speedometer.dll";
pub const MOD_FOLDER: &str = "drivehud";

/// `extern "C" fn(name: *const u8, len: usize) -> i32` (Z-ROX's `zrox_queue_action`).
pub type QueueAction = unsafe extern "C" fn(*const u8, usize) -> i32;
/// Z-ROX's `zrox_host_store`: who keeps a copy of the menu's choices (`crate::settings`).
pub type HostStore = extern "C" fn(crate::settings::Read, crate::settings::Write, crate::settings::Chose);
/// `extern "C" fn() -> i32` (Z-ROX's `zrox_unload`).
pub type Unload = extern "C" fn() -> i32;

/// The mod, loaded and not yet linked.
#[derive(Debug)]
pub struct Loaded {
    pub base: usize,
    pub path: PathBuf,
    /// Its link block.
    pub link: usize,
    /// Its hook entry (`zrox_input_hook`).
    pub entry: usize,
    pub queue_action: Option<QueueAction>,
    pub host_store: Option<HostStore>,
    pub unload: Option<Unload>,
}

impl Loaded {
    /// Unloads it again (only while nothing can call it: before the hook is in).
    pub fn release(self) {
        // SAFETY: the module `load` loaded; nothing of it runs.
        unsafe { FreeLibrary(self.base as _) };
    }
}

/// The settings text as the runtime reads it back, checked.
pub fn config_text() -> Result<String, String> {
    let (cfg, problems) = zrox_rt::config::Config::parse(MOD_CONFIG);
    if let Some(p) = problems.first() {
        return Err(format!("the mod's built-in settings: {p}"));
    }
    let text = cfg.to_text();
    if text.len() >= CONFIG_SIZE || text.as_bytes().contains(&0) {
        return Err(format!("the mod's built-in settings are {} bytes; at most {} fit", text.len(), CONFIG_SIZE - 1));
    }
    Ok(text)
}

/// Writes the mod into `folder` (unless the same bytes are there) and loads it.
pub fn load(folder: &Path) -> Result<Loaded, String> {
    if !is_dll(MOD_DLL) {
        return Err(format!("the built-in mod is not a 64-bit DLL ({} bytes)", MOD_DLL.len()));
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let mut path = folder.join(MOD_FILE);
    if std::fs::read(&path).ok().as_deref() != Some(MOD_DLL) {
        if let Err(e) = std::fs::write(&path, MOD_DLL) {
            // In use by another running game, as a rule: a copy of its own then.
            let other = folder.join(format!("zrox_speedometer-{:016x}.dll", fnv1a(MOD_DLL)));
            if std::fs::read(&other).ok().as_deref() != Some(MOD_DLL) {
                std::fs::write(&other, MOD_DLL).map_err(|e2| format!("cannot write {} ({e}) nor {} ({e2})", path.display(), other.display()))?;
            }
            path = other;
        }
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide_z();
    // SAFETY: a NUL-terminated path. The mod has no entry point and no imports: loading runs nothing.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) } as usize;
    if module == 0 {
        return Err(format!("Windows did not load {}: {}", path.display(), std::io::Error::last_os_error()));
    }
    // SAFETY: an image the system loader just mapped.
    let (link, entry, queue, store, unload) = unsafe {
        (
            find_export(module, LINK_EXPORT),
            find_export(module, HOOK_EXPORT),
            find_export(module, ACTION_EXPORT),
            find_export(module, STORE_EXPORT),
            find_export(module, UNLOAD_EXPORT),
        )
    };
    let fail = |why: String| {
        // SAFETY: just loaded; nothing of it runs.
        unsafe { FreeLibrary(module as _) };
        Err(why)
    };
    let (Some(link), Some(entry)) = (link, entry) else {
        return fail(format!("{} is not a Z-ROX mod (no {LINK_EXPORT} and {HOOK_EXPORT})", path.display()));
    };
    if let Err(why) = unlinked(link) {
        return fail(format!("{}: {why}", path.display()));
    }
    Ok(Loaded {
        base: module,
        path,
        link,
        entry,
        // SAFETY: the exports `register!` emits, with these signatures.
        queue_action: queue.map(|f| unsafe { std::mem::transmute::<usize, QueueAction>(f) }),
        host_store: store.map(|f| unsafe { std::mem::transmute::<usize, HostStore>(f) }),
        // SAFETY: as above.
        unload: unload.map(|f| unsafe { std::mem::transmute::<usize, Unload>(f) }),
    })
}

/// Whether the block at `link` is a Z-ROX link block of this ABI that nobody filled yet.
fn unlinked(link: usize) -> Result<(), String> {
    let b = super::mem::bytes(link, lo::SIZE).ok_or("its link block is not readable")?;
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if u64::from_le_bytes(b[lo::MAGIC..lo::MAGIC + 8].try_into().unwrap()) != LINK_MAGIC {
        return Err("its link block is not a Z-ROX link block".into());
    }
    if u32_at(lo::ABI) != ABI_VERSION {
        return Err(format!("it was built against Z-ROX link ABI {}, DriveHUD has {ABI_VERSION}", u32_at(lo::ABI)));
    }
    if u32_at(lo::LINKED) != 0 {
        return Err("its link block is filled already (DriveHUD started twice?)".into());
    }
    Ok(())
}

/// What the link block gets for the game at `base` (stamp `timestamp`) and a hook whose
/// trampoline is `tramp`.
pub fn values(base: usize, timestamp: u32, tramp: usize, config: &str) -> LinkValues<'_> {
    let mut imports = [0u64; IMPORT_COUNT];
    for (slot, &rva) in imports.iter_mut().zip(&IAT_RVA) {
        *slot = (base + rva as usize) as u64;
    }
    LinkValues {
        game_base: base as u64,
        game_timestamp: timestamp,
        slot: (0, 1),
        imports,
        hook_resume: tramp as u64,
        config: config.as_bytes(),
    }
}

/// Fills the loaded mod's link block (marked linked last).
pub fn fill(m: &Loaded, v: &LinkValues<'_>) -> Result<(), String> {
    // SAFETY: the mod's exported link block, in its writable data, `lo::SIZE` bytes (checked readable).
    unsafe { fill_link(m.link as *mut u8, v) }.map_err(|e| format!("{}: {e}", m.path.display()))
}

trait WideZ {
    fn encode_wide_z(&self) -> Vec<u16>;
}

impl WideZ for std::ffi::OsStr {
    fn encode_wide_z(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_mod_and_settings() {
        assert!(is_dll(MOD_DLL));
        let text = config_text().expect("settings parse");
        assert!(text.contains("log_file"), "{text}");
        assert!(text.len() < CONFIG_SIZE);
    }

    /// Writes and loads the built-in mod as `attach` does, finds its exports, and fills a copy of
    /// its link block (the loaded block itself is left unfilled).
    #[test]
    fn load_find_exports_and_fill_a_copy() {
        let _turn = crate::game::tests::ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join("drivehud-link-test");
        let m = load(&dir).expect("loads");
        assert!(m.path.starts_with(&dir));
        assert!(m.entry > m.base && m.link > m.base);
        assert!(m.queue_action.is_some() && m.unload.is_some() && m.host_store.is_some(), "a current Z-ROX mod");
        assert!(super::super::mem::executable_image(m.entry), "its code is executable where Windows mapped it");
        // Loading it again (same bytes): the file is left as it is.
        let again = load(&dir).expect("again");
        assert_eq!(again.base, m.base, "the same module");

        let mut copy = super::super::mem::bytes(m.link, lo::SIZE).unwrap().to_vec();
        let (base, tramp) = (0x7ff6_0000_0000usize, 0x7ff5_fff0_0010usize);
        let cfg = config_text().unwrap();
        let v = values(base, zrox_layout::game::TIMESTAMP, tramp, &cfg);
        // SAFETY: our own buffer of lo::SIZE bytes.
        unsafe { fill_link(copy.as_mut_ptr(), &v) }.unwrap();
        let u64_at = |o: usize| u64::from_le_bytes(copy[o..o + 8].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(copy[o..o + 4].try_into().unwrap());
        assert_eq!(u32_at(lo::LINKED), 1);
        assert_eq!(u64_at(lo::GAME_BASE), base as u64);
        assert_eq!(u64_at(lo::HOOK_RESUME), tramp as u64);
        assert_eq!(u32_at(lo::GAME_TIMESTAMP), zrox_layout::game::TIMESTAMP);
        assert_eq!(u32_at(lo::MODS), 1 << 16, "mod 0 of 1");
        assert_eq!(zrox_layout::Link::slot(u32_at(lo::MODS)), (0, 1));
        assert_eq!(u64_at(lo::IMPORTS), (base + 0x067948f0) as u64, "malloc's slot");
        assert_eq!(u64_at(lo::IMPORTS + 8 * (IMPORT_COUNT - 1)), (base + 0x06793518) as u64, "GetModuleFileNameW's slot");
        assert_eq!(&copy[lo::CONFIG..lo::CONFIG + cfg.len()], cfg.as_bytes());
        assert_eq!(copy[lo::CONFIG + cfg.len()], 0);
        // A filled block is refused a second time.
        assert!(unsafe { fill_link(copy.as_mut_ptr(), &v) }.is_err());
        // The loaded block is still free.
        assert!(unlinked(m.link).is_ok());
    }
}
