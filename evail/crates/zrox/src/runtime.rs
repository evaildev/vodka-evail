//! The dispatcher behind the hook. Z-ROX hooks the game's cheat-input handler to run trainer
//! actions: on the first call it sets up, then on every call it reads the keyboard, detects hotkey
//! presses and runs the actions they are bound to, before the handler itself runs.
//!
//! **Threads.** The game runs the cheat-input handler as a job on any of its worker threads (about
//! eight; measured in the game), about 30 times a second in all. Engine calls are made on one of
//! them at a time, the *home* thread. When the home thread hasn't called for [`HOME_STALE_MS`], or
//! a call has a key press to act on (Evail), that call's thread becomes home, so presses don't wait
//! while the game schedules the job elsewhere. A queued press is dropped
//! only if no thread calls for [`QUEUED_PRESS_MAX_AGE_MS`] (e.g. while the game loads).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{RefCell, UnsafeCell};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use zrox_rt::config::{Config, Settings};
use zrox_rt::keys::{self, Hotkeys, Key, KeyPresses, KeyState};
use zrox_rt::ui;
use zrox_rt::layout::Link;
use zrox_rt::{link, log, sys};

use crate::events::{Args, ExportError, ExportInfo, Export, GameEvent, ModEvent};
use crate::game::State;
use zrox_rt::bus;
use crate::menu::{Event, Input, Menu, MenuHandler, Row, RowKind, View};
use crate::{Error, Game, Mod};

/// The menu movie (see `menu/Menu.hx`).
static MENU_MOVIE: &[u8] = include_bytes!("../menu/menu.gfx");

const CONFIG_FILE: &str = "zrox.toml";
const LOG_FILE: &str = "evail.log";
const MAX_CONFIG_FILE: usize = 64 * 1024;
/// A press queued on another thread is dropped if the home thread doesn't come by within this.
pub const QUEUED_PRESS_MAX_AGE_MS: u64 = 2000;
/// How many home-thread moves get a log line.
const HOME_MOVES_LOGGED: u32 = 5;
/// If the home thread hasn't called for this long, the next thread to call becomes home.
/// Evail (2026-12-15, a lag was felt): 60 ms, was 500. The game spreads the ~30 calls a
/// second over about eight threads, so one thread came by only 3 to 4 times a second, and so did
/// the speedometer and the key panel's lit icons. Engine calls already ran on whichever worker had
/// become home (the game runs its own scripts on any worker too), one thread at a time (`BUSY`);
/// every repeating task counts time, not calls.
/// 2026-12-19: 25 ms, so nearly every call counts: at 60 the speedometer got 10 to 15 readings a second.
pub const HOME_STALE_MS: u64 = 25;
/// How many distinct foreign thread ids get a log line.
const FOREIGN_THREADS_LOGGED: usize = 8;

/// Which calls may touch the engine: only those on the home thread.
pub(crate) struct ThreadGate {
    home: u32,
    /// When the home thread last called.
    home_seen: u64,
    /// How many times the home thread moved (for the log).
    pub(crate) moves: u32,
    /// `(action, pressed at ms)` seen on other threads.
    queued: Vec<(usize, u64)>,
    foreign_seen: Vec<u32>,
}

/// What a call should do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admit {
    /// On the home thread: run these actions (queued ones first) and service pending work.
    Run(Vec<usize>),
    /// On another thread: don't touch the engine. `new_thread` is set the first time a thread id is
    /// seen (up to a limit), for the log.
    Defer { new_thread: bool },
}

impl ThreadGate {
    pub(crate) fn new(home: u32) -> Self {
        Self {
            home,
            home_seen: 0,
            moves: 0,
            queued: Vec::new(),
            foreign_seen: Vec::new(),
        }
    }

    /// `urgent`: this call has a key press to act on (Evail, 2026-12-15, a lag was felt
    /// on keys 1 to 7): it takes over at once instead of queueing the press for the home thread.
    pub(crate) fn admit(&mut self, thread: u32, now: u64, fired: Vec<usize>, urgent: bool) -> (Admit, usize) {
        let mut dropped = 0;
        if thread != self.home && (urgent || now.saturating_sub(self.home_seen) > HOME_STALE_MS) {
            // The game stopped running the handler on the home thread (it schedules the job on any
            // worker), or a press waits: this thread takes over, so presses don't wait.
            self.home = thread;
            self.moves += 1;
        }
        if thread == self.home {
            self.home_seen = now;
        }
        if thread != self.home {
            for i in fired {
                if !self.queued.iter().any(|&(q, _)| q == i) {
                    self.queued.push((i, now));
                }
            }
            let new_thread = !self.foreign_seen.contains(&thread) && self.foreign_seen.len() < FOREIGN_THREADS_LOGGED;
            if new_thread {
                self.foreign_seen.push(thread);
            }
            return (Admit::Defer { new_thread }, dropped);
        }
        let mut run = Vec::new();
        for (i, at) in self.queued.drain(..) {
            if now.saturating_sub(at) > QUEUED_PRESS_MAX_AGE_MS {
                dropped += 1;
            } else if !run.contains(&i) {
                run.push(i);
            }
        }
        for i in fired {
            if !run.contains(&i) {
                run.push(i);
            }
        }
        (Admit::Run(run), dropped)
    }
}

struct Runtime {
    m: Mod,
    handlers: crate::events::Handlers,
    watcher: crate::events::Watcher,
    hotkeys: Hotkeys,
    settings: Settings,
    gate: ThreadGate,
    state: RefCell<State>,
    /// Actions waiting for a model: `(action index, first attempt ms)`.
    retries: Vec<(usize, u64)>,
    /// The mod's start hooks, until the player is first in the game.
    on_start: Vec<crate::registry::StartFn>,
    /// The mod's unload hooks (hot reload, see [`unload`]).
    on_unload: Vec<crate::registry::StartFn>,
    menu: Option<MenuRuntime>,
    images: ImageRuntime,
    /// Evail: menu paths the host asked to run (a hotkey bound to a row), for the home thread.
    paths: Vec<String>,
}

enum Phase {
    Uninit,
    Running(Box<Runtime>),
    Off,
}

/// Only touched inside the hook, by one thread at a time: `BUSY` keeps out concurrent and
/// re-entrant calls (its acquire/release orders the accesses).
struct MainThread(UnsafeCell<Phase>);
unsafe impl Sync for MainThread {}

static PHASE: MainThread = MainThread(UnsafeCell::new(Phase::Uninit));
static BUSY: AtomicBool = AtomicBool::new(false);

/// The mod's exports. Reached only with `BUSY` held: from the mod's own calls (inside `dispatch`)
/// or from another mod's call ([`bus_call`] takes `BUSY`). An export runs with its closure taken
/// out, so a call back into it is refused instead of re-entering it.
struct ExportTable(UnsafeCell<Vec<Export>>);
unsafe impl Sync for ExportTable {}
static EXPORTS: ExportTable = ExportTable(UnsafeCell::new(Vec::new()));

/// Runs this mod's export `name` (the caller holds `BUSY`).
pub(crate) fn run_export(g: &Game<'_>, name: &str, args: &Args) -> Result<Args, ExportError> {
    // SAFETY: BUSY is held (see `EXPORTS`); no reference into the table is kept across the call.
    let run = unsafe {
        let t = &mut *EXPORTS.0.get();
        let e = t.iter_mut().find(|e| e.name == name).ok_or(ExportError::Missing)?;
        e.run.take().ok_or(ExportError::Running)?
    };
    let mut run = run;
    let from = g.state.borrow().profiler.actions.then(crate::profile::now_us);
    let r = run(g, args);
    if let Some(t) = from {
        let us = crate::profile::now_us().saturating_sub(t);
        g.state.borrow_mut().profiler.add(&alloc::format!("command:{name}"), us);
    }
    // SAFETY: as above.
    unsafe {
        if let Some(e) = (*EXPORTS.0.get()).iter_mut().find(|e| e.name == name) {
            e.run = Some(run);
        }
    }
    r.map_err(|e| ExportError::Failed(alloc::format!("{e}")))
}

/// This mod's exports, listed as the bus lists them (for a mod without a bus).
pub(crate) fn local_exports(module: &str) -> Vec<ExportInfo> {
    // SAFETY: BUSY is held by the caller (inside an action).
    unsafe { &*EXPORTS.0.get() }
        .iter()
        .map(|e| ExportInfo {
            module: module.into(),
            kind: e.kind,
            name: e.name.clone(),
            help: e.help.clone(),
            running: true,
        })
        .collect()
}

/// This mod's entry on the bus: another mod calls one of our exports (see `zrox_rt::bus::CallFn`).
unsafe extern "C" fn bus_call(_kind: u32, name: *const u8, name_len: usize, args: *const u8, args_len: usize, out: *mut u8, out_cap: usize, out_len: *mut usize) -> i32 {
    *out_len = 0;
    if BUSY.swap(true, Ordering::Acquire) {
        return bus::CALL_BUSY; // running on another thread now, or this is a call back into us
    }
    let code = (|| {
        let Phase::Running(rt) = &*PHASE.0.get() else { return (bus::CALL_NOT_RUNNING, Vec::new()) };
        let Ok(name) = core::str::from_utf8(core::slice::from_raw_parts(name, name_len)) else { return (bus::CALL_NO_EXPORT, Vec::new()) };
        let Some(args) = Args::decode(core::slice::from_raw_parts(args, args_len)) else { return (bus::CALL_BAD_ARGS, Vec::new()) };
        if rt.state.try_borrow_mut().is_err() {
            return (bus::CALL_BUSY, Vec::new());
        }
        let game = Game::new(&rt.state, sys::now_ms());
        match run_export(&game, name, &args) {
            Ok(r) => (bus::CALL_OK, r.encode()),
            Err(ExportError::Missing) => (bus::CALL_NO_EXPORT, Vec::new()),
            Err(ExportError::Running) => (bus::CALL_BUSY, Vec::new()),
            Err(ExportError::Failed(m)) => (bus::CALL_FAILED, m.into_bytes()),
        }
    })();
    BUSY.store(false, Ordering::Release);
    let (code, bytes) = code;
    if bytes.len() > out_cap {
        if code == bus::CALL_FAILED {
            let n = out_cap.min(bytes.len());
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), out, n);
            *out_len = n;
            return code;
        }
        return bus::CALL_TOO_LARGE;
    }
    core::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
    *out_len = bytes.len();
    code
}

/// Actions asked for by name from outside the mod ([`queue_action`]), run on the home thread.
static NAMED: sys::Mutex<Vec<String>> = sys::Mutex::new(Vec::new());
/// Set when [`NAMED`] may hold something, so the hook doesn't take the lock on every call.
static NAMED_ANY: AtomicBool = AtomicBool::new(false);

/// Queues one of the mod's actions by name; it runs on the next hook call on the home thread, as
/// if its hotkey had been pressed (its errors go to the mod's log). The exported
/// `zrox_queue_action` calls this. Returns 0 when queued, -1 for a name the mod didn't register,
/// -2 when the mod isn't running (not linked, or `zrox.enabled = false`), -3 before the mod's
/// first hook call (nothing set up yet: try again later), -4 for a name that isn't UTF-8.
pub fn queue_action(name: &[u8]) -> i32 {
    let Ok(name) = core::str::from_utf8(name) else { return -4 };
    if !link::is_linked() {
        return -3; // also: no imports yet, so not even the lock below can be taken
    }
    if !BUSY.swap(true, Ordering::Acquire) {
        // SAFETY: BUSY is held.
        let known = match unsafe { &*PHASE.0.get() } {
            Phase::Uninit => Err(-3),
            Phase::Off => Err(-2),
            Phase::Running(rt) => Ok(rt.m.actions.iter().any(|a| a.name == name)),
        };
        BUSY.store(false, Ordering::Release);
        match known {
            Err(code) => return code,
            Ok(false) => return -1,
            Ok(true) => {}
        }
    }
    // Called from inside the hook (BUSY was taken): queue it, the name is checked when it runs.
    NAMED.lock().push(name.into());
    NAMED_ANY.store(true, Ordering::Release);
    0
}

/// Set by [`request_unload`]: [`dispatch`] stops the mod once the current hook call is done.
static UNLOAD_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Stops the mod ([`unload`]) right after the hook call in progress: for a mod that unloads itself
/// from its own menu or an action (it runs inside the hook, so it can't wait for itself).
pub(crate) fn request_unload() {
    UNLOAD_REQUESTED.store(true, Ordering::Release);
}

/// How long [`unload`] waits for a hook call in progress on another thread.
const UNLOAD_WAIT_MS: u32 = 250;

/// Stops the mod for good, because a hot-reload host replaces it with a rebuilt copy (or its DLL
/// was removed): runs its unload hooks ([`Mod::on_unload`]), closes its menu, hides its images,
/// withdraws its exports, and from then on every hook call passes straight through. The exported
/// `zrox_unload` calls this. Returns 0 when the mod was running and is stopped now, 1 when it
/// wasn't running (never started, or `zrox.enabled = false`), -1 when a hook call on another thread
/// didn't finish in time (the host stops calling the mod anyway, so it never runs again).
pub fn unload() -> i32 {
    if !link::is_linked() {
        return 1;
    }
    let mut waited = 0;
    while BUSY.swap(true, Ordering::Acquire) {
        if waited >= UNLOAD_WAIT_MS {
            return -1;
        }
        sys::sleep_ms(1);
        waited += 1;
    }
    // SAFETY: BUSY is held.
    let phase = unsafe { &mut *PHASE.0.get() };
    let code = match core::mem::replace(phase, Phase::Off) {
        Phase::Running(mut rt) => {
            rt.unload(sys::now_ms());
            // Not dropped: the game may still hold what the runtime made (a movie's bytes, a scene),
            // and the image stays mapped anyway.
            core::mem::forget(rt);
            0
        }
        Phase::Uninit | Phase::Off => 1,
    };
    BUSY.store(false, Ordering::Release);
    code
}

/// What a hot-reload host ([`crate::hot`]) runs on every hook call, after the mod's own dispatch:
/// an `fn()` as `usize` (0: none).
static HOST_STEP: AtomicUsize = AtomicUsize::new(0);

/// Makes `f` run on every hook call of this mod, outside its dispatcher lock.
pub(crate) fn set_host_step(f: fn()) {
    HOST_STEP.store(f as usize, Ordering::Release);
}

/// Entry from the hook. `register` is the mod's registration function.
///
/// # Safety
/// `link` must be the mod's exported link block; call only from the hook entry.
pub unsafe fn dispatch(link: *const Link, register: fn(&mut Mod), name: &str, version: &str) {
    if BUSY.swap(true, Ordering::Acquire) {
        return; // another thread is inside, or re-entered from inside an action
    }
    let phase = &mut *PHASE.0.get();
    match phase {
        Phase::Uninit => {
            link::install(link);
            *phase = init(register, name, version);
        }
        Phase::Running(rt) => rt.step(sys::now_ms()),
        Phase::Off => {}
    }
    BUSY.store(false, Ordering::Release);
    if UNLOAD_REQUESTED.swap(false, Ordering::AcqRel) {
        let code = unload();
        crate::log!("unloaded from the menu ({code}); the game no longer runs this copy");
    }
    let host = HOST_STEP.load(Ordering::Acquire);
    if host != 0 {
        // SAFETY: only `set_host_step` stores here, an `fn()`.
        let f: fn() = core::mem::transmute(host);
        f();
    }
}

fn init(register: fn(&mut Mod), name: &str, version: &str) -> Phase {
    if !link::is_linked() {
        // A mod image that was never patched in: stay out of the way.
        return Phase::Off;
    }
    let mut problems: Vec<String> = Vec::new();
    let (mut cfg, p) = Config::parse(core::str::from_utf8(link::config_text()).unwrap_or(""));
    problems.extend(p.iter().map(|p| alloc::format!("embedded config {p}")));
    let dir = sys::exe_dir();
    let file = sys::read_file(&sys::WidePath::join(&[&dir], CONFIG_FILE), MAX_CONFIG_FILE);
    if let Some(text) = &file {
        let (c, p) = Config::parse(&String::from_utf8_lossy(text));
        problems.extend(p.iter().map(|p| alloc::format!("{CONFIG_FILE} {p}")));
        cfg.merge(c);
    }
    let (settings, bad) = Settings::from_config(&cfg);
    problems.extend(bad);
    // One of several mods: each logs to its own file, `mods\<name>.log`.
    let (index, count) = link::slot();
    let log_path = if count > 1 {
        sys::WidePath::join(&[&dir], &alloc::format!("mods\\{name}.log"))
    } else {
        sys::WidePath::join(&[&dir], LOG_FILE)
    };
    log::init(settings.log_file.then_some(&log_path));
    crate::log!(
        "Z-ROX {} running {name} {version} (mod {} of {count}); game timestamp {:#010x}",
        env!("CARGO_PKG_VERSION"),
        index + 1,
        link::game_timestamp()
    );
    crate::log!(
        "config: embedded {} bytes, {CONFIG_FILE} {}",
        link::config_text().len(),
        if file.is_some() { "read" } else { "not found" }
    );
    if !settings.enabled {
        crate::log!("zrox.enabled = false: not running any actions");
        return Phase::Off;
    }

    // Settings the mod saved (`mods\<package>\settings.toml`) win over the rest.
    let (saved, bad) = crate::storage::load_saved(name);
    problems.extend(bad);
    if !saved.is_empty() {
        crate::log!("config: {} saved setting(s) read from mods\\{name}\\{}", saved.len(), crate::storage::SETTINGS_FILE);
    }
    cfg.merge(saved.clone());
    let merged = cfg.clone();
    let mut m = Mod::new(cfg);
    m.info.name = name.into();
    m.info.version = version.into();
    register(&mut m);
    {
        let i = &m.info;
        let by = if i.author.is_empty() { String::new() } else { alloc::format!(" by {}", i.author) };
        let url = if i.url.is_empty() { String::new() } else { alloc::format!(" ({})", i.url) };
        crate::log!("mod: {} {}{by}{url}{}{}", i.name, i.version, if i.description.is_empty() { "" } else { ": " }, i.description);
    }
    problems.append(&mut m.problems);
    // zrox.toml is read by every mod: with others linked, `[keys]` lines for their actions are
    // not this mod's mistakes.
    let (hotkeys, bad) = m.bindings(count == 1);
    problems.extend(bad);
    for p in &problems {
        crate::log!("config: {p}");
    }
    for (i, a) in m.actions.iter().enumerate() {
        match hotkeys.binding(i) {
            Some(c) => crate::log!("action `{}` on {c}", a.name),
            None => crate::log!("action `{}` (unbound)", a.name),
        }
    }
    let home = sys::thread_id();
    crate::log!("running actions on thread {home} (the thread of the first cheat-input call)");
    let mut m = m;
    let menu = m.menu.take();
    let mut state = State::with_model_wait(settings.model_wait_ms);
    state.info = m.info.clone();
    state.storage = crate::storage::Storage::new(name, merged, saved);
    state.profiler.report_ms = settings.profile_ms;
    state.profiler.actions = settings.profile_actions;
    let on_start = core::mem::take(&mut m.on_start);
    let on_unload = core::mem::take(&mut m.on_unload);
    state.events.zones = core::mem::take(&mut m.zones);
    let handlers = core::mem::take(&mut m.handlers);
    let exports = core::mem::take(&mut m.exports);
    let listed: Vec<(u8, String, String)> = exports.iter().map(|e| (e.kind, e.name.clone(), e.help.clone())).collect();
    // SAFETY: BUSY is held (we are inside `dispatch`).
    unsafe { *EXPORTS.0.get() = exports };
    match bus::Bus::open() {
        Ok(mut b) => {
            match b.register(name, version, bus_call, sys::now_ms()) {
                Some((slot, generation)) => {
                    let list: Vec<(u8, &str, &str)> = listed.iter().map(|(k, n, h)| (*k, n.as_str(), h.as_str())).collect();
                    let n = b.set_exports(&list);
                    if n < list.len() {
                        crate::log!("bus: only {n} of {} exports fit", list.len());
                    }
                    let others = b.mods(sys::now_ms()).iter().filter(|(n, _, run)| *run && n != name).count();
                    crate::log!("bus: at {:#x}, mod slot {slot} (generation {generation}), {n} export(s); {others} other mod(s) running", b.address());
                    state.events.seen = b.next_seq();
                    state.events.bus = Some(b);
                }
                None => crate::log!("bus: every mod slot is taken; events and exports stay inside this mod"),
            }
        }
        Err(e) => crate::log!("bus: not available ({e:?}); events and exports stay inside this mod"),
    }
    Phase::Running(Box::new(Runtime {
        m,
        handlers,
        watcher: Default::default(),
        hotkeys,
        settings,
        gate: ThreadGate::new(home),
        state: RefCell::new(state),
        retries: Vec::new(),
        on_start,
        on_unload,
        menu: menu.map(|(index, handler)| MenuRuntime::new(index, handler)),
        images: ImageRuntime::default(),
        paths: Vec::new(),
    }))
}

impl Runtime {
    /// Stops the mod ([`unload`]): its unload hooks, then everything it shows on screen.
    fn unload(&mut self, now: u64) {
        crate::log!("unloading: a hot-reload host stops this copy of the mod");
        let game = Game::new(&self.state, now);
        for mut f in core::mem::take(&mut self.on_unload) {
            if let Err(e) = f(&game) {
                crate::log!("unload hook failed: {e}");
            }
        }
        if let Some(mr) = &mut self.menu {
            if mr.prompt.take().is_some() {
                self.state.borrow_mut().prompt_open = false;
            }
            mr.menu.close();
            mr.queued.clear();
            mr.render();
        }
        if let Some(p) = pad_share::page(now) {
            pad_share::set_open(p, false);
        }
        self.images.render(String::new());
        if let Some(b) = &self.state.borrow().events.bus {
            b.set_exports(&[]);
        }
        crate::log!("unloaded");
    }

    fn step(&mut self, now: u64) {
        if let Some(b) = &self.state.borrow().events.bus {
            b.beat(now);
        }
        // Reading the key table is safe on any thread; edges are tracked here, so it doesn't matter
        // how often the handler runs per keyboard update.
        let table = keys::read_game_keyboard();
        let mut fired = self.hotkeys.poll_at(&table, now);
        if NAMED_ANY.swap(false, Ordering::Acquire) {
            for name in core::mem::take(&mut *NAMED.lock()) {
                match self.m.actions.iter().position(|a| a.name == name) {
                    Some(i) if !fired.contains(&i) => fired.push(i),
                    Some(_) => {}
                    None => crate::log!("no action `{name}` to run"),
                }
            }
        }
        if let Some(mr) = &mut self.menu {
            // The controller: RB + D-pad left opens and closes the menu; while it is open the
            // D-pad, A, B, LB and RB drive it and are kept from the game (read first, then blocked).
            let open = mr.menu.is_open();
            let page = pad_share::page(now);
            // Evail: the host (larp) draws the menu and owns the keyboard and pads while it is
            // open; its presses and its hotkeys arrive through the shared page.
            let host = page.filter(|&p| pad_share::host_draws(p));
            if let Some(p) = host {
                // The host owns the menu key (vodka lets a player pick another than F4, 2026-12-18):
                // only its toggle opens the menu, not the key the game's keyboard table shows.
                fired.retain(|&i| i != mr.index);
                pad_share::set_open(p, open);
                for entry in pad_share::take_inputs(p) {
                    match entry >> 16 {
                        pad_share::INPUT_TOGGLE => {
                            if !fired.contains(&mr.index) {
                                fired.push(mr.index);
                            }
                        }
                        pad_share::INPUT_KEY if open => {
                            let vk = (entry & 0xFF) as u8;
                            if let Some(&key) = Key::ALL.iter().find(|k| k.vk() == vk) {
                                mr.queued.push((key, entry & 0x100 != 0));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(path) = pad_share::take_path(p) {
                    self.paths.push(path);
                }
                if open {
                    fired.retain(|&i| i == mr.index);
                }
            }
            let held = match page {
                Some(p) => pad_share::menu_buttons(p),
                None => pad_buttons(&table),
            };
            if let Some(p) = page {
                pad_share::set_open(p, open);
            }
            if host.is_none() {
            if held != 0 && held != mr.pad.prev {
                crate::log!("pad: menu buttons held {held:#04x} (menu {})", if open { "open" } else { "closed" });
            }
            let (toggle, pad_keys) = mr.pad.poll(held, now, open);
            if open {
                if page.is_none() {
                    for c in PAD_BLOCKED {
                        crate::controls::disable_with_related_raw(c);
                    }
                }
                if !mr.pad.blocking {
                    mr.pad.blocking = true;
                    let how = if page.is_some() { "the host holds them back" } else { "game controls disabled" };
                    crate::log!("pad: the D-pad, A, B, LB and RB drive the menu ({how})");
                }
                mr.queued.extend(pad_keys.into_iter().map(|k| (k, false)));
            } else {
                mr.pad.blocking = false;
            }
            if toggle {
                crate::log!("pad: RB + left: {} the menu", if open { "closing" } else { "opening" });
            }
            if toggle && !fired.contains(&mr.index) {
                fired.push(mr.index);
            }
            if mr.menu.is_open() {
                // The menu takes the keyboard: collect its presses (on any thread), and let only the
                // menu's own key through as a hotkey.
                let shift = table.is_down(Key::Shift);
                mr.queued.extend(mr.presses.poll(&table, now).into_iter().map(|k| (k, shift)));
                fired.retain(|&i| i == mr.index);
            }
            }
        }
        let thread = sys::thread_id();
        let moves = self.gate.moves;
        // A hotkey, a row the host asked to run, or a menu key waiting: act on this call.
        let urgent = !fired.is_empty() || !self.paths.is_empty() || self.menu.as_ref().is_some_and(|mr| !mr.queued.is_empty());
        let (admit, dropped) = self.gate.admit(thread, now, fired, urgent);
        if self.gate.moves != moves && self.gate.moves <= HOME_MOVES_LOGGED {
            crate::log!("actions now run on thread {thread} (the previous one stopped calling, or a press was waiting)");
        }
        if dropped > 0 {
            crate::log!("dropped {dropped} hotkey press(es) queued on another thread for over {QUEUED_PRESS_MAX_AGE_MS} ms");
        }
        let run = match admit {
            Admit::Defer { new_thread } => {
                if new_thread {
                    crate::log!("the cheat-input handler also ran on thread {thread}; presses seen there are queued for the home thread");
                }
                self.quick_moves();
                return;
            }
            Admit::Run(run) => run,
        };

        self.state.borrow_mut().service(now);
        if !self.on_start.is_empty() && zrox_rt::engine::local_ped() != 0 {
            let game = Game::new(&self.state, now);
            for mut f in core::mem::take(&mut self.on_start) {
                if let Err(e) = f(&game) {
                    crate::log!("start hook failed: {e}");
                }
            }
        }
        let timers_from = self.profiling().then(crate::profile::now_us);
        crate::schedule::run_due(&self.state, now);
        if !self.handlers.is_empty() {
            self.deliver(now);
        }
        if let Some(t) = timers_from {
            self.state.borrow_mut().profiler.add("timers", crate::profile::now_us().saturating_sub(t));
        }
        let retries = core::mem::take(&mut self.retries);
        for (i, since) in retries {
            self.run(i, since, now);
        }
        let menu_index = self.menu.as_ref().map(|mr| mr.index);
        for i in run {
            if Some(i) == menu_index {
                self.toggle_menu(now);
            } else if self.menu.as_ref().is_some_and(|mr| mr.menu.is_open()) {
                // A press queued before the menu opened.
            } else if !self.retries.iter().any(|&(r, _)| r == i) {
                self.run(i, now, now);
            }
        }
        for path in core::mem::take(&mut self.paths) {
            self.run_path(&path, now);
        }
        self.start_prompt(now);
        self.drive_menu(now);
        let spec = crate::textures::image_spec(&self.state.borrow());
        self.images.render(spec);
        let report = self.state.borrow_mut().profiler.due(now);
        if report {
            Game::new(&self.state, now).log_profile();
        }
    }

    /// Runs the event handlers: events from mods, then game events, then entity changes.
    fn deliver(&mut self, now: u64) {
        let profiling = self.profiling();
        let game = Game::new(&self.state, now);
        let Runtime { handlers, watcher, .. } = self;
        if !handlers.on.is_empty() {
            let (mut raw, lost) = {
                let mut s = game.state.borrow_mut();
                let local = core::mem::take(&mut s.events.local);
                let mut seen = s.events.seen;
                let (raw, lost) = match &s.events.bus {
                    Some(b) => b.read(&mut seen),
                    None => (Vec::new(), 0),
                };
                s.events.seen = seen;
                let mut all = local;
                all.extend(raw);
                (all, lost)
            };
            if lost > 0 {
                crate::log!("events: {lost} event(s) from other mods were overwritten before this mod read them");
            }
            for r in raw.drain(..) {
                let Some(args) = Args::decode(&r.payload) else { continue };
                let ev = ModEvent { name: r.name, sender: r.sender, args };
                for (name, f) in handlers.on.iter_mut().filter(|(n, _)| n == "*" || *n == ev.name) {
                    let from = profiling.then(crate::profile::now_us);
                    if let Err(e) = f(&game, &ev) {
                        crate::log!("event `{}` handler failed: {e}", ev.name);
                    }
                    if let Some(t) = from {
                        let label = alloc::format!("event:{name}");
                        game.state.borrow_mut().profiler.add(&label, crate::profile::now_us().saturating_sub(t));
                    }
                }
            }
        } else {
            // Nobody listens: just keep up with the bus.
            let mut s = game.state.borrow_mut();
            s.events.local.clear();
            if let Some(next) = s.events.bus.as_ref().map(|b| b.next_seq()) {
                s.events.seen = next;
            }
        }
        let (game_paused, entities_paused) = {
            let s = game.state.borrow();
            (s.events.game_paused, s.events.entities_paused)
        };
        if game_paused {
            watcher.reset_player();
        }
        if entities_paused {
            watcher.reset_entities();
        }
        if !handlers.game.is_empty() && !game_paused {
            let mut events: Vec<GameEvent<'_>> = Vec::new();
            watcher.poll(&game, now, &mut events);
            for ev in &events {
                for f in handlers.game.iter_mut() {
                    let from = profiling.then(crate::profile::now_us);
                    if let Err(e) = f(&game, ev) {
                        crate::log!("game event `{}` handler failed: {e}", ev.name());
                    }
                    if let Some(t) = from {
                        let label = alloc::format!("event:{}", ev.name());
                        game.state.borrow_mut().profiler.add(&label, crate::profile::now_us().saturating_sub(t));
                    }
                }
            }
        }
        if (!handlers.created.is_empty() || !handlers.removed.is_empty()) && !entities_paused {
            let mut kinds: Vec<crate::EntityKind> = handlers.created.iter().map(|(k, _)| *k).chain(handlers.removed.iter().map(|(k, _)| *k)).collect();
            kinds.dedup();
            kinds.sort_by_key(|k| *k as u8);
            kinds.dedup();
            let (created, removed) = watcher.scan(&game, now, &kinds);
            for e in &created {
                for (_, f) in handlers.created.iter_mut().filter(|(k, _)| *k == e.kind()) {
                    if let Err(err) = f(&game, e) {
                        crate::log!("entity created handler failed: {err}");
                    }
                }
            }
            for r in &removed {
                for (_, f) in handlers.removed.iter_mut().filter(|(k, _)| *k == r.kind) {
                    if let Err(err) = f(&game, r) {
                        crate::log!("entity removed handler failed: {err}");
                    }
                }
            }
        }
    }

    fn profiling(&self) -> bool {
        self.state.borrow().profiler.actions
    }

    /// Evail (2026-12-12, the first arrow down after F4 hung a little): the moves at
    /// the front of the queue (Up, Down, Page Up, Page Down) are applied on any thread, not only
    /// on the home thread. The game runs the handler on about eight threads in turn, so a press
    /// could wait for the home thread to come by again, up to [`HOME_STALE_MS`]. A move makes no
    /// engine call when the host draws the menu (it only changes the selected row, and the view
    /// goes to the shared page); [`BUSY`] keeps one thread at a time in here. Anything else
    /// (Enter, Esc, typing) still waits for the home thread, and the moves behind it with it.
    fn quick_moves(&mut self) {
        let Some(mr) = &mut self.menu else { return };
        if mr.prompt.is_some() || !mr.menu.is_open() || pad_share::found().filter(|&p| pad_share::host_draws(p)).is_none() {
            return;
        }
        let moves = mr
            .queued
            .iter()
            .take_while(|&&(key, shift)| matches!(Input::from_key(key, shift), Some(Input::Up | Input::Down | Input::PageUp | Input::PageDown)))
            .count();
        if moves == 0 {
            return;
        }
        let taken: Vec<(Key, bool)> = mr.queued.drain(..moves).collect();
        for (key, shift) in taken {
            if let Some(input) = Input::from_key(key, shift) {
                let _ = mr.menu.input(input);
            }
        }
        mr.render();
    }

    fn toggle_menu(&mut self, now: u64) {
        let Some(mr) = &mut self.menu else { return };
        if mr.menu.is_open() {
            mr.menu.close();
            return;
        }
        let game = Game::new(&self.state, now);
        if mr.failed {
            // The menu can't be drawn: don't let an invisible menu take the keyboard.
            crate::log!("menu: not opened, it can't be shown (see the earlier `menu:` line)");
            let _ = game.notify("Z-ROX: the menu can't be shown in this game build");
            return;
        }
        match mr.handler.open(&game) {
            Ok(page) => {
                mr.menu.open(page);
                mr.presses.sync(&keys::read_game_keyboard());
                mr.queued.clear();
            }
            Err(e) => crate::log!("menu: can't open: {e}"),
        }
    }

    /// Evail: runs the menu row a hotkey is bound to, as if the player had opened the menu and
    /// picked the rows of `path` (labels split by U+001F) one after another: submenus open on a
    /// menu of its own that is never shown, the last row is selected (a toggle flips).
    fn run_path(&mut self, path: &str, now: u64) {
        let labels: Vec<&str> = path.split(char::from(0x1f_u8)).filter(|l| !l.is_empty()).collect();
        let Some(mr) = &mut self.menu else { return };
        if labels.is_empty() || mr.menu.is_open() || mr.prompt.is_some() {
            return;
        }
        let game = Game::new(&self.state, now);
        let mut m = Menu::new();
        match mr.handler.open(&game) {
            Ok(page) => m.open(page),
            Err(e) => {
                crate::log!("hotkey {}: the menu can't open: {e}", labels.join(" > "));
                return;
            }
        }
        for (depth, label) in labels.iter().enumerate() {
            let Some(page) = m.page() else { return };
            let Some(row) = page.rows.iter().position(|r| r.label == *label) else {
                crate::log!("hotkey {}: no row `{label}` on the page `{}`", labels.join(" > "), page.title);
                return;
            };
            let before = m.depth();
            m.select(row);
            let Some(event) = m.input(Input::Select) else { return };
            if let Err(e) = mr.handler.event(&game, &mut m, event) {
                crate::log!("hotkey {}: {e}", labels.join(" > "));
                return;
            }
            if depth + 1 < labels.len() && m.depth() <= before {
                crate::log!("hotkey {}: `{label}` opened no page", labels.join(" > "));
                return;
            }
        }
        crate::log!("hotkey: ran {}", labels.join(" > "));
    }

    /// Shows a text prompt a mod asked for ([`Game::ask_text`]).
    fn start_prompt(&mut self, now: u64) {
        let Some(req) = self.state.borrow_mut().prompt_request.take() else { return };
        let mr = self.menu.get_or_insert_with(|| MenuRuntime::new(usize::MAX, Box::new(NoMenu)));
        let game = Game::new(&self.state, now);
        if mr.failed || mr.menu.is_open() {
            let why = if mr.failed { "the menu can't be shown" } else { "the mod's menu is open" };
            crate::log!("text prompt `{}`: not shown, {why}", req.title);
            if let Err(e) = (req.done)(&game, None) {
                crate::log!("text prompt: the answer's handler failed: {e}");
            }
            return;
        }
        let (p, page) = crate::prompt::Prompt::open(req);
        mr.menu.open(page);
        mr.presses.sync(&keys::read_game_keyboard());
        mr.queued.clear();
        mr.prompt = Some(p);
        self.state.borrow_mut().prompt_open = true;
    }

    /// Applies the menu's queued key presses and shows the result.
    fn drive_menu(&mut self, now: u64) {
        let Some(mr) = &mut self.menu else { return };
        let MenuRuntime { handler, menu, queued, prompt, .. } = mr;
        let mut answer: Option<Option<String>> = None;
        if core::mem::take(&mut self.state.borrow_mut().prompt_cancel) && prompt.is_some() {
            menu.close();
            answer = Some(None);
        }
        for (key, shift) in core::mem::take(queued) {
            let Some(input) = Input::from_key(key, shift) else { continue };
            match (menu.input(input), prompt.as_mut()) {
                (Some(event), Some(p)) => {
                    if let Some(a) = p.event(menu, event) {
                        answer = Some(a);
                    }
                }
                (None | Some(Event::Closed), None) => {}
                (Some(event), None) => {
                    let game = Game::new(&self.state, now);
                    if let Err(e) = handler.event(&game, menu, event) {
                        crate::log!("menu: {e}");
                    }
                }
                (None, Some(_)) => {}
            }
            if !menu.is_open() {
                break;
            }
        }
        if let Some(mut p) = prompt.take() {
            if answer.is_none() && menu.is_open() {
                *prompt = Some(p);
            } else {
                // Answered, or closed some other way (the menu key): cancelled.
                self.state.borrow_mut().prompt_open = false;
                let game = Game::new(&self.state, now);
                p.finish(&game, answer.flatten());
            }
        }
        mr.render();
    }

    /// Runs action `i`, first attempted at `since`.
    fn run(&mut self, i: usize, since: u64, now: u64) {
        let game = Game::new(&self.state, now);
        let a = &mut self.m.actions[i];
        let from = game.state.borrow().profiler.actions.then(crate::profile::now_us);
        let result = (a.run)(&game);
        if let Some(t) = from {
            let us = crate::profile::now_us().saturating_sub(t);
            game.state.borrow_mut().profiler.add(&alloc::format!("action:{}", a.name), us);
        }
        match result {
            Ok(()) => {
                if since != now {
                    crate::log!("action `{}` done after waiting {} ms", a.name, now - since);
                }
            }
            Err(Error::ModelStreaming) if now.saturating_sub(since) < self.settings.model_wait_ms => {
                if since == now {
                    crate::log!("action `{}`: waiting for a model to stream in", a.name);
                }
                self.retries.push((i, since));
            }
            Err(Error::ModelStreaming) => crate::log!("action `{}` failed: {}", a.name, Error::ModelNotLoaded),
            Err(e) => crate::log!("action `{}` failed: {e}", a.name),
        }
    }
}

/// The images a mod shows ([`Game::show_image`]): their own instance of the menu movie (its image
/// layer), created the first time an image is shown.
#[derive(Default)]
struct ImageRuntime {
    movie: Option<ui::Movie>,
    failed: bool,
    /// The image set the movie shows now.
    shown: String,
}

impl ImageRuntime {
    fn render(&mut self, spec: String) {
        if spec == self.shown || self.failed {
            return;
        }
        if self.movie.is_none() {
            let (slot, _) = link::slot();
            let name = alloc::format!("zrox_images_{slot}");
            // SAFETY: on the home thread, inside the hook. A scene id apart from the menus' ones.
            match unsafe { ui::Movie::create(MENU_MOVIE, &name, slot.wrapping_add(0x100)) } {
                Ok(m) => self.movie = Some(m),
                Err(e) => {
                    crate::log!("images: can't be shown: {e}");
                    self.failed = true;
                    return;
                }
            }
        }
        let Some(movie) = &mut self.movie else { return };
        if !movie.on_screen() {
            if !movie.ready() {
                return;
            }
            if let Err(e) = movie.show() {
                crate::log!("images: can't be shown: {e}");
                self.failed = true;
                return;
            }
        }
        match movie.invoke("root.zrox_images", &[ui::Arg::Str(&spec)]) {
            None => {}
            Some(ok) => {
                if !ok {
                    crate::log!("images: the movie didn't take the update");
                }
                self.shown = spec;
            }
        }
    }
}

/// A mod's menu while the game runs.
struct MenuRuntime {
    /// The index of the action that opens and closes it.
    index: usize,
    handler: Box<dyn MenuHandler>,
    menu: Menu,
    presses: KeyPresses,
    /// Presses seen while open, `(key, shift held)`, applied on the home thread.
    queued: Vec<(Key, bool)>,
    movie: Option<ui::Movie>,
    /// A text prompt on screen ([`Game::ask_text`]); it has the menu while it is open.
    prompt: Option<crate::prompt::Prompt>,
    /// The movie couldn't be created; the menu works but isn't shown.
    failed: bool,
    /// What the movie shows now (`None`: hidden).
    shown: Option<View>,
    /// The controller's menu buttons.
    pad: PadMenu,
}

const PAD_UP: u8 = 1;
const PAD_DOWN: u8 = 2;
const PAD_LEFT: u8 = 4;
const PAD_A: u8 = 8;
const PAD_B: u8 = 16;
const PAD_LB: u8 = 32;
const PAD_RB: u8 = 64;

use crate::controls::Control;

/// The controller buttons the menu reads, each by any of the controls the game names it with.
const PAD_CONTROLS: [(u8, [Control; 2]); 7] = [
    (PAD_UP, [Control::named("INPUT_FRONTEND_UP"), Control::named("INPUT_SCRIPT_PAD_UP")]),
    (PAD_DOWN, [Control::named("INPUT_FRONTEND_DOWN"), Control::named("INPUT_SCRIPT_PAD_DOWN")]),
    (PAD_LEFT, [Control::named("INPUT_FRONTEND_LEFT"), Control::named("INPUT_SCRIPT_PAD_LEFT")]),
    (PAD_A, [Control::named("INPUT_FRONTEND_ACCEPT"), Control::named("INPUT_SCRIPT_RDOWN")]),
    (PAD_B, [Control::named("INPUT_FRONTEND_CANCEL"), Control::named("INPUT_SCRIPT_RRIGHT")]),
    (PAD_LB, [Control::named("INPUT_FRONTEND_LB"), Control::named("INPUT_SCRIPT_LB")]),
    (PAD_RB, [Control::named("INPUT_FRONTEND_RB"), Control::named("INPUT_SCRIPT_RB")]),
];

/// Kept from the game while the menu is open (with every action on the same inputs): the D-pad,
/// A, B and the shoulder buttons. Sticks and triggers stay with the game.
const PAD_BLOCKED: [Control; 16] = [
    Control::named("INPUT_FRONTEND_UP"),
    Control::named("INPUT_FRONTEND_DOWN"),
    Control::named("INPUT_FRONTEND_LEFT"),
    Control::named("INPUT_FRONTEND_RIGHT"),
    Control::named("INPUT_FRONTEND_ACCEPT"),
    Control::named("INPUT_FRONTEND_CANCEL"),
    Control::named("INPUT_FRONTEND_LB"),
    Control::named("INPUT_FRONTEND_RB"),
    Control::named("INPUT_SCRIPT_PAD_UP"),
    Control::named("INPUT_SCRIPT_PAD_DOWN"),
    Control::named("INPUT_SCRIPT_PAD_LEFT"),
    Control::named("INPUT_SCRIPT_PAD_RIGHT"),
    Control::named("INPUT_SCRIPT_RDOWN"),
    Control::named("INPUT_SCRIPT_RRIGHT"),
    Control::named("INPUT_PHONE"),
    Control::named("INPUT_JUMP"),
];

/// The menu buttons held now. A button whose keyboard stand-in key is down is left out: with no
/// controller connected the keyboard is a pad too, and the menu already reads those keys.
fn pad_buttons(table: &impl KeyState) -> u8 {
    let mut held = 0;
    for (bit, controls) in PAD_CONTROLS {
        if controls.iter().any(|&c| crate::controls::held_raw(c)) {
            held |= bit;
        }
    }
    let typed = [
        (PAD_UP, table.is_down(Key::Up)),
        (PAD_DOWN, table.is_down(Key::Down)),
        (PAD_LEFT, table.is_down(Key::Left)),
        (PAD_A, table.is_down(Key::Enter)),
        (PAD_B, table.is_down(Key::Backspace) || table.is_down(Key::Escape)),
    ];
    for (bit, down) in typed {
        if down {
            held &= !bit;
        }
    }
    held
}

/// The page VIctory shares for the menu (Z-ROX builds of CGBJ): the host pads' buttons, read
/// before the game gets them, and a flag that makes the host hold the menu's buttons back from
/// the game while the menu is open.
mod pad_share {
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    const ADDRESS: usize = 0x5A52_4F58_0000;
    const MAGIC: u32 = 0x5A52_4F58;
    const BUTTONS: usize = 8;
    const MENU_OPEN: usize = 12;
    const HEARTBEAT: usize = 16;
    /// 0: not looked for yet, 1: present, else the time (ms, +2) of the last look that missed.
    static STATE: AtomicUsize = AtomicUsize::new(0);

    fn word(page: usize, offset: usize) -> &'static AtomicU32 {
        // SAFETY: `page` is the committed, read-write page checked in `page`, which the host
        // keeps for the life of the process.
        unsafe { &*((page + offset) as *const AtomicU32) }
    }

    /// The page, when the host made one (looked for again every 5 s while it isn't there).
    pub fn page(now: u64) -> Option<usize> {
        match STATE.load(Ordering::Relaxed) {
            1 => return Some(ADDRESS),
            0 => {}
            missed if (now as usize) < missed - 2 + 5000 => return None,
            _ => {}
        }
        let found = zrox_rt::sys::query(ADDRESS).is_some_and(|r| r.writable() && r.base == ADDRESS)
            && word(ADDRESS, 0).load(Ordering::Acquire) == MAGIC;
        if found {
            crate::log!("pad: the host shares the controller with the menu");
        }
        STATE.store(if found { 1 } else { now as usize + 2 }, Ordering::Relaxed);
        found.then_some(ADDRESS)
    }

    /// The menu buttons held on the host's pads (GameInput bits to the menu's).
    pub fn menu_buttons(page: usize) -> u8 {
        let b = word(page, BUTTONS).load(Ordering::Acquire);
        let map = [
            (0x40, super::PAD_UP),
            (0x80, super::PAD_DOWN),
            (0x100, super::PAD_LEFT),
            (0x4, super::PAD_A),
            (0x8, super::PAD_B),
            (0x400, super::PAD_LB),
            (0x800, super::PAD_RB),
        ];
        map.iter().filter(|(bit, _)| b & bit != 0).fold(0, |all, (_, m)| all | m)
    }

    /// Tells the host whether the menu is open, with a heartbeat so a gone menu ends the hold.
    /// The menu's look goes first, so a host that saw the heartbeat move knows it.
    pub fn set_open(page: usize, open: bool) {
        word(page, LAYOUT).store(super::LAYOUT.load(Ordering::Relaxed), Ordering::Release);
        let (hour, minute) = zrox_rt::engine::clock();
        word(page, CLOCK).store(if hour < 24 && minute < 60 { hour * 60 + minute + 1 } else { 0 }, Ordering::Release);
        word(page, MENU_LOOK).store(super::MENU_LOOK.load(Ordering::Relaxed), Ordering::Release);
        word(page, MENU_OPEN).store(open as u32, Ordering::Release);
        word(page, HEARTBEAT).fetch_add(1, Ordering::AcqRel);
    }

    // Evail (version 2 of the page, 64 KiB): the host draws the menu. It writes the menu's
    // input into a ring and a hotkey's menu path into a mailbox; the menu writes what it shows
    // as text under a sequence number (odd while it writes).
    const VERSION: usize = 4;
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
    const VIEW_MAX: usize = 65536 - VIEW_TEXT;
    /// Ring entries: the kind in the high half, a virtual-key code in the low byte, Shift in
    /// bit 8.
    pub const INPUT_KEY: u32 = 0;
    pub const INPUT_TOGGLE: u32 = 1;

    /// The page, if it was found already (no look).
    pub fn found() -> Option<usize> {
        (STATE.load(Ordering::Relaxed) == 1).then_some(ADDRESS)
    }

    /// Whether the host draws the menu (version 2 or later).
    pub fn host_draws(page: usize) -> bool {
        word(page, VERSION).load(Ordering::Acquire) >= 2
    }

    /// The ring's entries the host wrote since the last call.
    pub fn take_inputs(page: usize) -> alloc::vec::Vec<u32> {
        let head = word(page, RING_HEAD).load(Ordering::Acquire);
        let mut tail = word(page, RING_TAIL).load(Ordering::Acquire);
        let mut out = alloc::vec::Vec::new();
        if head.wrapping_sub(tail) > RING_LEN {
            tail = head.wrapping_sub(RING_LEN);
        }
        while tail != head {
            out.push(word(page, RING + 4 * (tail % RING_LEN) as usize).load(Ordering::Acquire));
            tail = tail.wrapping_add(1);
        }
        word(page, RING_TAIL).store(tail, Ordering::Release);
        out
    }

    /// A menu path the host asked to run, once.
    pub fn take_path(page: usize) -> Option<alloc::string::String> {
        let seq = word(page, PATH_SEQ).load(Ordering::Acquire);
        if seq == word(page, PATH_ACK).load(Ordering::Acquire) {
            return None;
        }
        let len = (word(page, PATH_LEN).load(Ordering::Acquire) as usize).min(PATH_MAX);
        // SAFETY: inside the committed page; the host wrote these bytes before the sequence.
        let bytes = unsafe { core::slice::from_raw_parts((page + PATH_TEXT) as *const u8, len) };
        let text = alloc::string::String::from_utf8_lossy(bytes).into_owned();
        word(page, PATH_ACK).store(seq, Ordering::Release);
        Some(text)
    }

    // Evail speedometer (2026-12-14): the vehicle's speed for the host to draw, in the free bytes
    // between the path text (512..1536) and the view (2048). SPEED_BEAT goes up by one each write
    // (the host hides a speed that stops changing), SPEED_SHOW is 1 in a vehicle with the
    // speedometer on, SPEED_CMS the speed in cm/s.
    const SPEED_BEAT: usize = 1600;
    const SPEED_SHOW: usize = 1604;
    const SPEED_CMS: usize = 1608;

    // 2026-12-14 (second version): what the vehicle is and does, for a gauge of its own kind.
    // SPEED_KIND the kind (crate::speedo::Kind), SPEED_TOP the vehicle's top speed (cm/s, 0 =
    // unknown), SPEED_HEIGHT above the ground and SPEED_ALT above the sea (cm, i32), SPEED_CLIMB
    // the vertical speed (cm/s, i32), SPEED_HEADING the compass bearing (hundredths of a degree),
    // SPEED_GEAR (i32: -1 reverse, 0 neutral, i32::MIN unknown), SPEED_RPM (the engine, whole rpm; u32::MAX
    // unknown; 2026-12-14 evening: was thousandths of the top, never written), SPEED_FLAGS (bit 0 engine on, 1 in the air, 2 in water), then the name's length
    // and up to SPEED_NAME_MAX bytes of UTF-8. All before SPEED_BEAT moves, so a host that saw the
    // beat move reads them whole (a torn read only shows for a tenth of a second).
    const SPEED_KIND: usize = 1612;
    const SPEED_TOP: usize = 1616;
    const SPEED_HEIGHT: usize = 1620;
    const SPEED_ALT: usize = 1624;
    const SPEED_CLIMB: usize = 1628;
    const SPEED_HEADING: usize = 1632;
    const SPEED_GEAR: usize = 1636;
    const SPEED_RPM: usize = 1640;
    const SPEED_FLAGS: usize = 1644;
    const SPEED_NAME_LEN: usize = 1648;
    const SPEED_NAME: usize = 1652;
    pub const SPEED_NAME_MAX: usize = 64;
    // 2026-12-14 (the key panel): the vehicle functions on (crate::speedo::Reading::functions bits).
    const SPEED_FUNCS: usize = 1716;
    // 2026-12-14 evening (gear and RPM found by test drives): the engine's redline in rpm (0 = unknown).
    const SPEED_REDLINE: usize = 1720;
    // 2026-12-15 (Evail Speedometer): how the host draws the menu (crate::speedo::menu_look).
    const MENU_LOOK: usize = 1724;
    // 2026-12-15 (Evail Speedometer's Position and Size rows): crate::speedo::layout.
    const LAYOUT: usize = 1728;
    // 2026-12-16 (the gauge in the map's day and night colours): the game's clock, the minutes
    // since midnight and one (0 = an older Evail that does not say).
    const CLOCK: usize = 1732;
    // 2026-12-18 (the styles' horizon): the vehicle's pitch and roll in hundredths of a degree
    // (i32; i32::MIN unknown, 0 from an older Evail).
    const ATT_PITCH: usize = 1736;
    const ATT_ROLL: usize = 1740;

    /// Publishes the vehicle's pitch and roll (hundredths of a degree) for the host.
    pub fn write_attitude(page: usize, pitch: i32, roll: i32) {
        word(page, ATT_PITCH).store(pitch as u32, Ordering::Relaxed);
        word(page, ATT_ROLL).store(roll as u32, Ordering::Relaxed);
    }

    // 2026-12-18 (the GPS route above the gauge, crate::speedo::directions): 1 while there is one,
    // its colour (0xRRGGBB), the metres left, the next turn in degrees (i32, left positive, 0 none)
    // and the metres to it.
    const NAV_SHOW: usize = 1744;
    const NAV_COLOR: usize = 1748;
    const NAV_LEFT: usize = 1752;
    const NAV_TURN: usize = 1756;
    const NAV_TURN_AT: usize = 1760;

    // 2026-12-22: the dashboard's meters (crate::speedo::meters), and, from the
    // host, the mods beside this one (1768 is free).
    const METERS: usize = 1764;
    const BESIDE: usize = 1772;
    const BESIDE_ARROWS: u32 = 2;
    // 2026-12-23 (crate::speedo::corner): from the host, the left edge of the corner it wants looked at
    // (ten-thousandths of the width, 0 not now); to it, the upper edge of what the game shows there
    // (ten-thousandths of the height, 0 nothing).
    const CORNER_ASK: usize = 1776;
    const CORNER_TOP: usize = 1780;

    /// The left edge the host asks from.
    pub fn corner_asked(page: usize) -> u32 {
        word(page, CORNER_ASK).load(Ordering::Relaxed)
    }

    /// Publishes the upper edge.
    pub fn write_corner(page: usize, top: u32) {
        word(page, CORNER_TOP).store(top, Ordering::Relaxed);
    }

    /// Publishes the meters ([`super::meters_word`]).
    pub fn write_meters(page: usize, meters: u32) {
        word(page, METERS).store(meters, Ordering::Relaxed);
    }

    /// Whether the host says that another mod lays arrows on the road.
    pub fn arrows_beside(page: usize) -> bool {
        word(page, BESIDE).load(Ordering::Relaxed) & BESIDE_ARROWS != 0
    }

    /// Publishes the route's strip: colour, metres left, turn, metres to it.
    pub fn write_directions(page: usize, d: Option<(u32, u32, i32, u32)>) {
        if let Some((color, left, turn, at)) = d {
            word(page, NAV_COLOR).store(color, Ordering::Relaxed);
            word(page, NAV_LEFT).store(left, Ordering::Relaxed);
            word(page, NAV_TURN).store(turn as u32, Ordering::Relaxed);
            word(page, NAV_TURN_AT).store(at, Ordering::Relaxed);
        }
        word(page, NAV_SHOW).store(u32::from(d.is_some()), Ordering::Release);
    }

    /// Publishes the speedometer's state for the host.
    pub fn write_speed(page: usize, show: bool, cms: u32) {
        word(page, SPEED_CMS).store(cms, Ordering::Release);
        word(page, SPEED_SHOW).store(show as u32, Ordering::Release);
        word(page, SPEED_BEAT).fetch_add(1, Ordering::AcqRel);
    }

    /// Publishes a whole reading (shown) for the host.
    #[allow(clippy::too_many_arguments)]
    pub fn write_reading(page: usize, cms: u32, kind: u32, top: u32, height: i32, alt: i32, climb: i32, heading: u32, gear: i32, rpm: u32, redline: u32, flags: u32, functions: u32, name: &[u8]) {
        let len = name.len().min(SPEED_NAME_MAX);
        let mut buf = [0u8; SPEED_NAME_MAX];
        buf[..len].copy_from_slice(&name[..len]);
        for (i, chunk) in buf.chunks_exact(4).enumerate() {
            word(page, SPEED_NAME + 4 * i).store(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]), Ordering::Relaxed);
        }
        word(page, SPEED_NAME_LEN).store(len as u32, Ordering::Relaxed);
        word(page, SPEED_KIND).store(kind, Ordering::Relaxed);
        word(page, SPEED_TOP).store(top, Ordering::Relaxed);
        word(page, SPEED_HEIGHT).store(height as u32, Ordering::Relaxed);
        word(page, SPEED_ALT).store(alt as u32, Ordering::Relaxed);
        word(page, SPEED_CLIMB).store(climb as u32, Ordering::Relaxed);
        word(page, SPEED_HEADING).store(heading, Ordering::Relaxed);
        word(page, SPEED_GEAR).store(gear as u32, Ordering::Relaxed);
        word(page, SPEED_RPM).store(rpm, Ordering::Relaxed);
        word(page, SPEED_REDLINE).store(redline, Ordering::Relaxed);
        word(page, SPEED_FLAGS).store(flags, Ordering::Relaxed);
        word(page, SPEED_FUNCS).store(functions, Ordering::Relaxed);
        word(page, SPEED_CMS).store(cms, Ordering::Release);
        word(page, SPEED_SHOW).store(1, Ordering::Release);
        word(page, SPEED_BEAT).fetch_add(1, Ordering::AcqRel);
    }

    /// Writes what the menu shows for the host to draw.
    pub fn write_view(page: usize, text: &[u8]) {
        let len = text.len().min(VIEW_MAX);
        let seq = word(page, VIEW_SEQ);
        let odd = seq.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        debug_assert!(odd % 2 == 1);
        // SAFETY: inside the committed page; the host reads it only under an even sequence.
        unsafe { core::ptr::copy_nonoverlapping(text.as_ptr(), (page + VIEW_TEXT) as *mut u8, len) };
        word(page, VIEW_LEN).store(len as u32, Ordering::Release);
        seq.fetch_add(1, Ordering::AcqRel);
    }
}

/// How the host draws the menu (crate::speedo::menu_look), written with each heartbeat.
pub(crate) static MENU_LOOK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Where and how big the host draws the gauge and its menu (crate::speedo::layout), written with
/// each heartbeat.
pub(crate) static LAYOUT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Evail speedometer (2026-12-14): `Some(m/s)` shows the speed in the host's corner, `None` hides
/// it. Does nothing until the host's page was found (or with a host that doesn't draw).
pub fn publish_speed(speed: Option<f32>) {
    let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) else {
        return;
    };
    let cms = speed.filter(|s| s.is_finite() && *s >= 0.0).map_or(0, |s| (s * 100.0).min(100_000.0) as u32);
    pad_share::write_speed(p, speed.is_some(), cms);
}

/// The vehicle's pitch and roll in degrees (crate::speedo::attitude), NaN unknown.
pub fn publish_attitude(pitch: f32, roll: f32) {
    let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) else {
        return;
    };
    let cdeg = |v: f32| if v.is_finite() { (v.clamp(-360.0, 360.0) * 100.0) as i32 } else { i32::MIN };
    pad_share::write_attitude(p, cdeg(pitch), cdeg(roll));
}

/// The dashboard's meters in one word: the petrol, the engine and the nitrous in whole percent and
/// one (0: none), a byte each from the lowest on, and bit 24 while the nitrous is on.
fn meters_word(m: crate::speedo::Meters) -> u32 {
    let byte = |v: Option<f32>| v.filter(|v| v.is_finite()).map_or(0, |v| (v.clamp(0.0, 1.0) * 100.0 + 0.5) as u32 + 1);
    byte(m.fuel) | byte(m.engine) << 8 | byte(m.nitrous) << 16 | u32::from(m.boosting) << 24
}

/// The dashboard's meters (crate::speedo::meters).
pub fn publish_meters(m: crate::speedo::Meters) {
    if let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) {
        pad_share::write_meters(p, meters_word(m));
    }
}

/// Whether another mod lays arrows on the road (crate::speedo::arrows_elsewhere).
pub fn arrows_elsewhere() -> bool {
    pad_share::found().is_some_and(pad_share::arrows_beside)
}

/// The left edge of the corner the host wants looked at (crate::speedo::corner_asked).
pub fn corner_asked() -> Option<f32> {
    let left = pad_share::found().filter(|&p| pad_share::host_draws(p)).map(pad_share::corner_asked)?;
    (1..10_000).contains(&left).then(|| left as f32 / 10_000.0)
}

/// What the game shows there (crate::speedo::corner).
pub fn publish_corner(top: Option<f32>) {
    if let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) {
        pad_share::write_corner(p, top.map_or(0, |t| (t.clamp(0.0, 1.0) * 10_000.0) as u32));
    }
}

/// The GPS route above the gauge (crate::speedo::directions).
pub fn publish_directions(d: Option<crate::speedo::Directions>) {
    let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) else {
        return;
    };
    let metres = |v: f32| if v.is_finite() { v.clamp(0.0, 1e6) as u32 } else { 0 };
    pad_share::write_directions(
        p,
        d.map(|d| (d.color & 0xFF_FFFF, metres(d.left), d.turn.map_or(0, |t| t.0), d.turn.map_or(0, |t| metres(t.1)))),
    );
}

/// Evail speedometer, second version (2026-12-14): a whole reading, or `None` to hide the gauge.
pub fn publish_reading(r: Option<&crate::speedo::Reading<'_>>) {
    let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) else {
        return;
    };
    let Some(r) = r else {
        pad_share::write_speed(p, false, 0);
        return;
    };
    let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
    let cm = |v: f32| (fin(v) * 100.0).clamp(-2.0e9, 2.0e9) as i32;
    let cms = (fin(r.speed).max(0.0) * 100.0).min(100_000.0) as u32;
    let top = (fin(r.top).max(0.0) * 100.0).min(100_000.0) as u32;
    let heading = (fin(r.heading).clamp(0.0, 359.99) * 100.0) as u32;
    let height = if r.height.is_finite() { cm(r.height) } else { i32::MIN };
    let rpm = if r.rpm.is_finite() && r.rpm >= 0.0 { r.rpm.min(50_000.0) as u32 } else { u32::MAX };
    let redline = if r.redline.is_finite() && r.redline > 0.0 { r.redline.min(50_000.0) as u32 } else { 0 };
    pad_share::write_reading(
        p, cms, r.kind as u32, top, height, cm(r.altitude), cm(r.climb), heading, r.gear, rpm, redline, r.flags, r.functions, r.name.as_bytes(),
    );
}

/// Edges and repeats of the controller's menu buttons.
#[derive(Default)]
struct PadMenu {
    prev: u8,
    repeat_at: u64,
    /// Whether the blocking was logged since the menu opened.
    blocking: bool,
}

impl PadMenu {
    /// Whether RB + D-pad left was just pressed (open or close), and the menu keys the buttons
    /// mean while the menu is open (holding up or down repeats).
    fn poll(&mut self, held: u8, now: u64, open: bool) -> (bool, Vec<Key>) {
        let down = held & !self.prev;
        self.prev = held;
        let toggle = held & PAD_RB != 0 && down & PAD_LEFT != 0;
        let mut keys = Vec::new();
        if !open || toggle {
            return (toggle, keys);
        }
        let vertical = PAD_UP | PAD_DOWN;
        if down & vertical != 0 {
            keys.push(if down & PAD_UP != 0 { Key::Up } else { Key::Down });
            self.repeat_at = now + 400;
        } else if held & vertical != 0 && now >= self.repeat_at {
            keys.push(if held & PAD_UP != 0 { Key::Up } else { Key::Down });
            self.repeat_at = now + 120;
        }
        if down & PAD_A != 0 {
            keys.push(Key::Enter);
        }
        if down & PAD_B != 0 {
            keys.push(Key::Escape);
        }
        if down & PAD_LB != 0 {
            keys.push(Key::PageUp);
        }
        if down & PAD_RB != 0 && held & PAD_LEFT == 0 {
            keys.push(Key::PageDown);
        }
        (toggle, keys)
    }
}

/// Evail: what the menu shows, as text for the host. One item a line, its fields split by tabs:
/// `O` open (1/0), `T` title, `S` search text (a page with a search field), `C` position and
/// count, `H` the highlighted row among the shown ones (-1: none), `D` its description, `Q` the
/// labels that led to this page (split by U+001F), and `R` kind (`a` action, `s` submenu, `t0`
/// / `t1` a toggle off / on), label and detail for each row shown.
fn view_text(view: Option<&View>, prefix: &[String]) -> String {
    let clean = |t: &str| -> String { t.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).collect() };
    let mut out = String::new();
    let Some(v) = view else {
        out.push_str("O\t0\n");
        return out;
    };
    let sep = String::from(char::from(0x1f_u8));
    out.push_str("O\t1\n");
    out.push_str(&alloc::format!("T\t{}\n", clean(&v.title)));
    if let Some(s) = &v.search {
        out.push_str(&alloc::format!("S\t{}\n", clean(s)));
    }
    out.push_str(&alloc::format!("C\t{}\t{}\n", v.position, v.count));
    out.push_str(&alloc::format!("H\t{}\n", v.highlighted.map_or(-1, |h| h as i64)));
    out.push_str(&alloc::format!("D\t{}\n", clean(&v.description)));
    let joined: Vec<String> = prefix.iter().map(|l| clean(l)).collect();
    out.push_str(&alloc::format!("Q\t{}\n", joined.join(sep.as_str())));
    for r in &v.rows {
        let kind = match r.kind {
            RowKind::Action => "a",
            RowKind::Submenu => "s",
            RowKind::Toggle(false) => "t0",
            RowKind::Toggle(true) => "t1",
        };
        out.push_str(&alloc::format!("R\t{kind}\t{}\t{}\n", clean(&r.label), clean(&r.detail)));
    }
    out
}

/// The menu of a mod that registered none, made when it first asks for text.
struct NoMenu;

impl MenuHandler for NoMenu {
    fn open(&mut self, _: &Game<'_>) -> crate::Result<crate::menu::Page> {
        Err(Error::NotFound)
    }
    fn event(&mut self, _: &Game<'_>, _: &mut Menu, _: Event) -> crate::Result<()> {
        Ok(())
    }
}

impl MenuRuntime {
    fn new(index: usize, handler: Box<dyn MenuHandler>) -> Self {
        Self {
            index,
            handler,
            menu: Menu::new(),
            presses: KeyPresses::new(),
            queued: Vec::new(),
            movie: None,
            prompt: None,
            failed: false,
            shown: None,
            pad: PadMenu::default(),
        }
    }

    /// Brings the movie up to date with the menu.
    fn render(&mut self) {
        let view = self.menu.view();
        if view == self.shown || self.failed {
            return;
        }
        if let Some(p) = pad_share::found().filter(|&p| pad_share::host_draws(p)) {
            pad_share::write_view(p, view_text(view.as_ref(), &self.menu.path_prefix()).as_bytes());
            if self.shown.is_none() && view.is_some() {
                crate::log!("menu: shown by the host");
            }
            self.shown = view;
            return;
        }
        if view.is_some() && self.movie.is_none() {
            // SAFETY: on the home thread, inside the hook.
            // Each linked mod has its own scene and movie name.
            let (slot, count) = link::slot();
            let name = if count > 1 { alloc::format!("zrox_menu_{slot}") } else { "zrox_menu".into() };
            match unsafe { ui::Movie::create(MENU_MOVIE, &name, slot) } {
                Ok(m) => {
                    crate::log!("menu: movie loaded");
                    self.movie = Some(m);
                }
                Err(e) => {
                    crate::log!("menu: can't be shown: {e}");
                    self.failed = true;
                    // An invisible menu would still take the keyboard: close it.
                    self.menu.close();
                    return;
                }
            }
        }
        let Some(movie) = &mut self.movie else { return };
        if view.is_some() && !movie.on_screen() {
            if !movie.ready() {
                return; // the game runs the movie's first frame first: try again next call
            }
            match movie.show() {
                Ok(()) => crate::log!("menu: on screen"),
                Err(e) => {
                    crate::log!("menu: can't be shown: {e}");
                    self.failed = true;
                    self.menu.close();
                    return;
                }
            }
        }
        let done = match &view {
            Some(v) => {
                let counter = alloc::format!("{}/{}", v.position, v.count);
                let rows = encode_rows(&v.rows);
                let highlighted = v.highlighted.map_or(-1, |h| h as i32);
                movie.invoke(
                    "root.zrox_set",
                    &[
                        ui::Arg::Str(&v.title),
                        v.search.as_deref().map_or(ui::Arg::Null, ui::Arg::Str),
                        ui::Arg::Str(&counter),
                        ui::Arg::Str(&rows),
                        ui::Arg::Int(highlighted),
                        ui::Arg::Str(&v.description),
                    ],
                )
            }
            None => movie.invoke("root.zrox_hide", &[]),
        };
        match done {
            // Not ready yet (the game runs the movie's first frame first): try again next call.
            None => {}
            Some(ok) => {
                if !ok {
                    crate::log!("menu: the movie didn't take the update");
                } else if self.shown.is_none() && view.is_some() {
                    crate::log!("menu: shown");
                }
                self.shown = view;
            }
        }
    }
}

/// The rows as the movie takes them: one per line, `kind \t label \t detail`.
fn encode_rows(rows: &[Row]) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut out = String::new();
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(match r.kind {
            RowKind::Action => "a",
            RowKind::Submenu => "s",
            RowKind::Toggle(false) => "0",
            RowKind::Toggle(true) => "1",
        });
        out.push('\t');
        out.push_str(&clean(&r.label));
        out.push('\t');
        out.push_str(&clean(&r.detail));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_thread_runs_presses_at_once() {
        let mut g = ThreadGate::new(7);
        assert_eq!(g.admit(7, 0, vec![1, 0], true), (Admit::Run(vec![1, 0]), 0));
        assert_eq!(g.admit(7, 1, vec![], false), (Admit::Run(vec![]), 0));
    }

    #[test]
    fn other_threads_queue_for_the_home_thread() {
        let mut g = ThreadGate::new(7);
        assert_eq!(g.admit(9, 10, vec![2], false), (Admit::Defer { new_thread: true }, 0));
        assert_eq!(
            g.admit(9, 20, vec![2, 3], false),
            (Admit::Defer { new_thread: false }, 0),
            "a repeat isn't queued twice"
        );
        assert_eq!(
            g.admit(7, 30, vec![3, 4], false),
            (Admit::Run(vec![2, 3, 4]), 0),
            "queued first, no duplicates"
        );
        assert_eq!(g.admit(7, 40, vec![], false), (Admit::Run(vec![]), 0), "the queue is emptied");
    }

    #[test]
    fn a_waiting_press_takes_over_at_once() {
        let mut g = ThreadGate::new(7);
        assert_eq!(g.admit(7, 0, vec![], false).0, Admit::Run(vec![]));
        assert_eq!(g.admit(9, 5, vec![2], true).0, Admit::Run(vec![2]), "no wait for thread 7");
        assert_eq!(g.moves, 1);
        assert!(matches!(g.admit(7, 10, vec![], false).0, Admit::Defer { .. }), "9 is home now");
    }

    #[test]
    fn a_quiet_home_thread_hands_over() {
        let mut g = ThreadGate::new(1);
        assert_eq!(g.admit(1, 100, vec![], false).0, Admit::Run(vec![]));
        assert_eq!(g.admit(2, 100 + HOME_STALE_MS / 2, vec![5], false).0, Admit::Defer { new_thread: true }, "home seen recently");
        assert_eq!(g.admit(3, 100 + HOME_STALE_MS + 1, vec![], false).0, Admit::Run(vec![5]), "takes over, runs the queue");
        assert_eq!(g.moves, 1);
        assert!(matches!(g.admit(1, 100 + HOME_STALE_MS + 2, vec![], false).0, Admit::Defer { .. }), "the old home is foreign now");
    }

    #[test]
    fn stale_queued_presses_are_dropped() {
        // Only when no thread at all calls for that long (e.g. while the game loads).
        let mut g = ThreadGate::new(1);
        g.admit(1, 0, vec![], false);
        g.admit(2, 0, vec![0], false);
        assert_eq!(g.admit(1, QUEUED_PRESS_MAX_AGE_MS + 1, vec![1], true), (Admit::Run(vec![1]), 1));
    }

    #[test]
    fn foreign_thread_logging_is_bounded() {
        let mut g = ThreadGate::new(0);
        let new: usize = (1..=20)
            .filter(|&t| g.admit(t, 0, vec![], false).0 == Admit::Defer { new_thread: true })
            .count();
        assert_eq!(new, FOREIGN_THREADS_LOGGED);
    }
}
