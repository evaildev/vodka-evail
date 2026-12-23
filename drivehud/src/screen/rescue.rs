//! When the pictures do not reach DriveHUD (2026-12-23, issue 11): the port presents, but another
//! program in the process (an overlay, a recorder, another mod) took DXGI's `Present` over in a way
//! that leaves DriveHUD's hook out: it wrote its own jump over ours, or put back the bytes it had
//! read before DriveHUD came.
//!
//! [`tick`] watches for that. A swap chain that was made and brings no present for some seconds, or
//! presents that stop once `Present` begins with other bytes than it did, are the sign; a game that
//! only stands still (in the background, minimised) at worst gets one more hook that does nothing.
//! DriveHUD then takes other ways, one after the other, each only when the one before brought nothing:
//!
//! 1. the swap chains' own table of functions (`Present` and `Present1` in it), which every caller
//!    goes through, whatever stands in the functions themselves;
//! 2. the functions again: the jump written anew where the old bytes were put back, or a hook where
//!    the other program's jump leads.
//!
//! However many ways lead here, a picture is drawn on once (`present.rs`'s `DEPTH`), and a way that
//! comes round again goes straight to DXGI. What was found is in the log, with the other program's
//! file by name.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::DXGI_PRESENT_PARAMETERS;
use windows::core::HRESULT;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualProtect};

use super::present::{self, Present1Fn, PresentFn};

/// Between two looks, and how long no present may come before something is done.
const EVERY: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(2500);

/// The slots of `Present` and `Present1` in a swap chain's table.
const SLOTS: [usize; 2] = [8, 22];
const NAMES: [&str; 2] = ["Present", "Present1"];

/// `Present` and `Present1` as DXGI has them, and their first bytes once hooked.
static FUNCTIONS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static HOOKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The tables seen (the probe's, then the port's swap chains'), and what was in their slots before
/// DriveHUD's own functions.
static TABLES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static BEFORE: [[AtomicUsize; 2]; 4] = [const { [const { AtomicUsize::new(0) }; 2] }; 4];
/// What was where another program's jump led.
static LED: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// The first eight bytes of a function.
fn bytes(at: usize) -> u64 {
    // SAFETY: only for functions of loaded modules, which are longer.
    unsafe { (at as *const u64).read_unaligned() }
}

/// Notes DXGI's functions, right after they were hooked.
pub fn hooked(present: usize, present1: usize) {
    for (i, at) in [present, present1].into_iter().enumerate() {
        FUNCTIONS[i].store(at, Ordering::Release);
        HOOKED[i].store(bytes(at), Ordering::Release);
    }
}

/// The port's last swap chain. It may be gone by the time it is looked at again.
static LAST: AtomicUsize = AtomicUsize::new(0);
/// So many functions a swap chain's table has.
const TABLE_LONG: usize = 40;

/// Notes the table of a live swap chain, the port's (`made`) or the probe's.
///
/// # Safety
/// `chain` is a live swap chain.
pub unsafe fn table_of(chain: *mut c_void, made: bool) {
    if made {
        LAST.store(chain as usize, Ordering::Release);
    }
    // SAFETY: as the caller says.
    let table = unsafe { *(chain as *const usize) };
    // Only one that stays: in a module (a table of an object's own goes when the object does).
    if table != 0 && present::module_of(table).is_some() {
        note(table);
    }
}

fn note(table: usize) {
    for t in &TABLES {
        match t.compare_exchange(0, table, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(there) if there == table => return,
            Err(_) => {}
        }
    }
}

/// Where the jump that `code` (at `at`) begins with leads.
fn jump(at: usize, code: &[u8; 14], read: impl Fn(usize) -> Option<usize>) -> Option<usize> {
    let near = |n: usize| i32::from_le_bytes([code[n], code[n + 1], code[n + 2], code[n + 3]]) as isize;
    match code {
        [0xE9, ..] => Some(at.wrapping_add(5).wrapping_add_signed(near(1))),
        [0xEB, d, ..] => Some(at.wrapping_add(2).wrapping_add_signed(*d as i8 as isize)),
        [0xFF, 0x25, ..] => read(at.wrapping_add(6).wrapping_add_signed(near(2))),
        [0x48, 0xFF, 0x25, ..] => read(at.wrapping_add(7).wrapping_add_signed(near(3))),
        // mov rax, x; jmp rax
        [0x48, 0xB8, ..] if code[10] == 0xFF && code[11] == 0xE0 => Some(usize::from_le_bytes(code[2..10].try_into().unwrap_or_default())),
        _ => None,
    }
}

/// Whether `n` bytes at `at` can be read.
fn readable(at: usize, n: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    // SAFETY: a query about an address; the answer is ours.
    unsafe {
        let mut m: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        VirtualQuery(at as *const c_void, &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) != 0
            && m.State == MEM_COMMIT
            && m.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
            && at + n <= m.BaseAddress as usize + m.RegionSize
    }
}

/// Whether the page `at` lies in holds code.
fn executable(at: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: a query about an address; the answer is ours.
    unsafe {
        let mut m: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        VirtualQuery(at as *const c_void, &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) != 0 && m.Protect & 0xF0 != 0
    }
}

/// The places the jumps from `at` on lead to, itself first.
fn way(mut at: usize) -> Vec<usize> {
    let mut all = vec![at];
    while all.len() < 8 && readable(at, 14) {
        // SAFETY: readable, as asked just now.
        let code = unsafe { &*(at as *const [u8; 14]) };
        // SAFETY: as above.
        let Some(next) = jump(at, code, |p| readable(p, 8).then(|| unsafe { (p as *const usize).read_unaligned() })) else { break };
        if all.contains(&next) {
            break;
        }
        all.push(next);
        at = next;
    }
    all
}

/// A way in words: the files the places lie in, by name.
fn in_words(way: &[usize]) -> String {
    let mut said: Vec<String> = Vec::new();
    for &at in way {
        let name = present::module_of(at).and_then(present::name_of).unwrap_or_else(|| "a small piece of code".into());
        if said.last() != Some(&name) {
            said.push(name);
        }
    }
    said.join(" > ")
}

thread_local! {
    /// This thread is in the table's `Present` (bit 0), `Present1` (bit 1).
    static INSIDE: Cell<u32> = const { Cell::new(0) };
}

/// A thread's way through one of the table's functions; none if it is in it already.
struct Way(u32);
impl Way {
    fn into(i: usize) -> Option<Way> {
        INSIDE.with(|w| (w.get() & 1 << i == 0).then(|| { w.set(w.get() | 1 << i); Way(1 << i) }))
    }
}
impl Drop for Way {
    fn drop(&mut self) {
        INSIDE.with(|w| w.set(w.get() & !self.0));
    }
}

unsafe extern "system" fn table_present(this: *mut c_void, interval: u32, flags: u32) -> HRESULT {
    let _depth = present::arrived(this, flags);
    let way = Way::into(0);
    // SAFETY: what was in the slot, or DXGI's own, with what this was given.
    unsafe { std::mem::transmute::<usize, PresentFn>(below(this, 0, way.is_some()))(this, interval, flags) }
}

unsafe extern "system" fn table_present1(this: *mut c_void, interval: u32, flags: u32, params: *const DXGI_PRESENT_PARAMETERS) -> HRESULT {
    let _depth = present::arrived(this, flags);
    let way = Way::into(1);
    // SAFETY: as above.
    unsafe { std::mem::transmute::<usize, Present1Fn>(below(this, 1, way.is_some()))(this, interval, flags, params) }
}

/// What a table's function hands on to: what was in the slot before; come round a second time (a
/// program that put itself in the slot after DriveHUD, and DriveHUD on top of it again), DXGI's own.
fn below(this: *mut c_void, i: usize, first: bool) -> usize {
    if first {
        // SAFETY: a live swap chain's first word is its table.
        let table = unsafe { *(this as *const usize) };
        // An object with a copy of a table has DriveHUD's function by that copy: the first one's.
        let n = TABLES.iter().position(|t| t.load(Ordering::Acquire) == table).unwrap_or(0);
        for before in [&BEFORE[n], &BEFORE[0], &BEFORE[1]] {
            let at = before[i].load(Ordering::Acquire);
            if at != 0 {
                return at;
            }
        }
    }
    present::beneath(i)
}

unsafe extern "system" fn led_present(this: *mut c_void, interval: u32, flags: u32) -> HRESULT {
    let _depth = present::arrived(this, flags);
    // SAFETY: the other program's function, with what it was given.
    unsafe { std::mem::transmute::<usize, PresentFn>(LED[0].load(Ordering::Acquire))(this, interval, flags) }
}

unsafe extern "system" fn led_present1(this: *mut c_void, interval: u32, flags: u32, params: *const DXGI_PRESENT_PARAMETERS) -> HRESULT {
    let _depth = present::arrived(this, flags);
    // SAFETY: as above.
    unsafe { std::mem::transmute::<usize, Present1Fn>(LED[1].load(Ordering::Acquire))(this, interval, flags, params) }
}

/// The table the port's last swap chain has now, if a program gave it one of its own (a copy with some
/// functions changed) since it was made.
fn given() -> Option<usize> {
    let word = size_of::<usize>();
    let chain = LAST.load(Ordering::Acquire);
    if chain == 0 || !readable(chain, word) {
        return None;
    }
    // SAFETY: readable, as asked just now.
    let table = unsafe { *(chain as *const usize) };
    if table % word != 0 || !readable(table, TABLE_LONG * word) {
        return None;
    }
    // The swap chain may be gone and something else be there: it is one only if most of its functions
    // are those of a table known.
    let same = |known: usize| {
        // SAFETY: both readable for so long: a swap chain's table in a module, and the one asked about.
        (0..TABLE_LONG).filter(|i| unsafe { *(known as *const usize).add(*i) == *(table as *const usize).add(*i) }).count()
    };
    TABLES.iter().map(|t| t.load(Ordering::Acquire)).any(|t| t != 0 && t != table && same(t) * 4 >= TABLE_LONG * 3).then_some(table)
}

/// The first way: DriveHUD's functions in the tables. How many slots it took.
fn take_tables() -> usize {
    let own = [table_present as *const () as usize, table_present1 as *const () as usize];
    let mut took = 0;
    if let Some(table) = given() {
        crate::log!("screen: a program gave the swap chain a table of its own");
        note(table);
    }
    for (n, table) in TABLES.iter().enumerate() {
        let table = table.load(Ordering::Acquire);
        if table == 0 {
            continue;
        }
        for i in 0..2 {
            let at = table + SLOTS[i] * size_of::<usize>();
            if !readable(at, size_of::<usize>()) {
                continue;
            }
            // SAFETY: a slot of a table in a loaded module, readable; written whole, at once.
            unsafe {
                let slot = &*(at as *const AtomicUsize);
                let was = slot.load(Ordering::Acquire);
                if was == own[i] {
                    continue;
                }
                let mut old = 0;
                let allow = if executable(at) { PAGE_EXECUTE_READWRITE } else { PAGE_READWRITE };
                if VirtualProtect(at as *const c_void, size_of::<usize>(), allow, &mut old) == 0 {
                    continue;
                }
                BEFORE[n][i].store(was, Ordering::Release);
                let swapped = slot.compare_exchange(was, own[i], Ordering::AcqRel, Ordering::Acquire).is_ok();
                VirtualProtect(at as *const c_void, size_of::<usize>(), old, &mut old);
                took += usize::from(swapped);
            }
        }
    }
    took
}

/// The second way: into the functions again. What was done, in words.
fn take_functions() -> String {
    let own = present::module_of(take_functions as *const () as usize);
    let led = [led_present as *mut c_void, led_present1 as *mut c_void];
    let mut said = Vec::new();
    for i in 0..2 {
        let at = FUNCTIONS[i].load(Ordering::Acquire);
        if at == 0 || bytes(at) == HOOKED[i].load(Ordering::Acquire) {
            continue;
        }
        let way = way(at);
        let end = way[way.len() - 1];
        if way.len() == 1 {
            // No jump at all: the bytes from before DriveHUD are back.
            // SAFETY: hooked by us before.
            match unsafe { crate::hooks::write_again(at as *mut c_void) } {
                Ok(()) => said.push(format!("{} hooked anew", NAMES[i])),
                Err(e) => said.push(format!("{} not hooked anew ({e})", NAMES[i])),
            }
        } else if present::module_of(end) != own && LED[i].load(Ordering::Acquire) == 0 {
            // SAFETY: the function another program's jump leads to: it has the signature of the one
            // it stands in for.
            match unsafe { crate::hooks::hook(end as *mut c_void, led[i], &LED[i]) } {
                Ok(()) => said.push(format!("{} hooked in {}", NAMES[i], in_words(&[end]))),
                Err(e) => said.push(format!("{} not hooked in {} ({e})", NAMES[i], in_words(&[end]))),
            }
        }
    }
    if said.is_empty() { "nothing to do in the functions".into() } else { said.join(", ") }
}

/// What the watching knows.
#[derive(Default)]
struct Watch {
    looked: Option<Instant>,
    calls: usize,
    chains: usize,
    /// How many had come when the last swap chain was made.
    before: usize,
    /// When the last present was seen coming, or the last swap chain being made.
    since: Option<Instant>,
    /// The ways taken since then.
    taken: u32,
    /// The first bytes last told of.
    told: [u64; 2],
}

/// What a look asks for.
#[derive(Debug, PartialEq)]
enum Next {
    Nothing,
    /// Presents come again after a way was taken.
    Back,
    Tables,
    Functions,
    GiveUp,
}

impl Watch {
    /// `calls` presents came so far, `chains` swap chains were made, and `changed`: `Present`
    /// begins otherwise than DriveHUD left it.
    fn look(&mut self, now: Instant, calls: usize, chains: usize, changed: bool) -> Next {
        if calls != self.calls {
            self.calls = calls;
            self.since = Some(now);
            return if std::mem::take(&mut self.taken) > 0 { Next::Back } else { Next::Nothing };
        }
        if chains != self.chains {
            self.chains = chains;
            self.before = calls;
            self.since = Some(now);
            self.taken = 0;
            return Next::Nothing;
        }
        if self.since.is_none() && changed {
            self.since = Some(now);
        }
        // No swap chain yet.
        let Some(since) = self.since else { return Next::Nothing };
        // Presents that came until a moment ago, and `Present` as it was: the game stands still.
        let still = calls > self.before && !changed && self.taken == 0;
        if still || now.duration_since(since) < QUIET * (self.taken + 1) {
            return Next::Nothing;
        }
        self.taken += 1;
        match self.taken {
            1 => Next::Tables,
            2 => Next::Functions,
            3 => Next::GiveUp,
            _ => Next::Nothing,
        }
    }
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// One look, from DriveHUD's own thread; does something only twice a second.
pub fn tick(now: Instant) {
    let mut watch = WATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let w = watch.get_or_insert_with(Watch::default);
    if w.looked.is_some_and(|at| now.duration_since(at) < EVERY) || FUNCTIONS[0].load(Ordering::Acquire) == 0 {
        return;
    }
    w.looked = Some(now);
    let mut changed = false;
    for i in 0..2 {
        let at = FUNCTIONS[i].load(Ordering::Acquire);
        let is = bytes(at);
        if is == HOOKED[i].load(Ordering::Acquire) {
            continue;
        }
        changed = true;
        // One that writes itself in and out at every present is told of once.
        if w.told[i] == 0 {
            w.told[i] = is;
            let way = way(at);
            crate::log!("screen: another program changed {}: it goes {}", NAMES[i], if way.len() == 1 { "nowhere else now".into() } else { in_words(&way) });
        }
    }
    match w.look(now, present::calls(), present::made_count(), changed) {
        Next::Nothing => {}
        Next::Back => crate::log!("screen: the pictures come to DriveHUD again"),
        Next::Tables => {
            crate::log!("screen: no picture comes to DriveHUD: taking the swap chain's own table ({} places)", take_tables());
            crate::beside::say_foreign();
        }
        Next::Functions => crate::log!("screen: still no picture: {}", take_functions()),
        Next::GiveUp => {
            for i in 0..2 {
                crate::log!("screen: {}: {}", NAMES[i], in_words(&way(FUNCTIONS[i].load(Ordering::Acquire))));
            }
            crate::log!("screen: no picture comes to DriveHUD whatever it does (or the game stands still): nothing is drawn");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_are_followed() {
        let code = |b: &[u8]| {
            let mut c = [0xCCu8; 14];
            c[..b.len()].copy_from_slice(b);
            c
        };
        let none = |_: usize| None;
        assert_eq!(jump(0x1000, &code(&[0xE9, 0xFB, 0x0F, 0, 0]), none), Some(0x2000));
        assert_eq!(jump(0x1000, &code(&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF]), none), Some(0x1000));
        assert_eq!(jump(0x1000, &code(&[0xEB, 0xF9]), none), Some(0xFFB), "into the padding above");
        assert_eq!(jump(0x1000, &code(&[0xFF, 0x25, 0, 0, 0, 0]), |p| (p == 0x1006).then_some(0x7777)), Some(0x7777));
        assert_eq!(jump(0x1000, &code(&[0x48, 0xFF, 0x25, 1, 0, 0, 0]), |p| (p == 0x1008).then_some(0x7777)), Some(0x7777));
        assert_eq!(jump(0, &code(&[0x48, 0xB8, 0x34, 0x12, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0]), none), Some(0x1234));
        assert_eq!(jump(0x1000, &code(&[0x48, 0x89, 0x5C, 0x24, 0x10]), none), None, "a function's own start");
    }

    #[test]
    fn nothing_is_done_while_pictures_come() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut w = Watch::default();
        assert_eq!(w.look(at(0), 0, 0, false), Next::Nothing);
        assert_eq!(w.look(at(60_000), 0, 0, false), Next::Nothing, "no swap chain yet");
        assert_eq!(w.look(at(61_000), 0, 1, false), Next::Nothing);
        for i in 0..20 {
            assert_eq!(w.look(at(61_500 + 500 * i), 10 + i as usize, 1, true), Next::Nothing, "another program on top that hands on");
        }
        assert_eq!(w.look(at(200_000), 29, 1, false), Next::Nothing, "minimised: they stopped, and nobody touched Present");
    }

    #[test]
    fn one_way_after_the_other() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut w = Watch::default();
        assert_eq!(w.look(at(0), 0, 1, false), Next::Nothing);
        assert_eq!(w.look(at(2_000), 0, 1, false), Next::Nothing);
        assert_eq!(w.look(at(2_600), 0, 1, false), Next::Tables);
        assert_eq!(w.look(at(3_100), 0, 1, false), Next::Nothing);
        assert_eq!(w.look(at(5_100), 0, 1, false), Next::Functions);
        assert_eq!(w.look(at(7_600), 0, 1, false), Next::GiveUp);
        for i in 0..50 {
            assert_eq!(w.look(at(8_000 + 5_000 * i), 0, 1, false), Next::Nothing);
        }
        // A new swap chain begins anew.
        assert_eq!(w.look(at(400_000), 0, 2, false), Next::Nothing);
        assert_eq!(w.look(at(402_600), 0, 2, false), Next::Tables);
        assert_eq!(w.look(at(403_000), 5, 2, false), Next::Back);
        assert_eq!(w.look(at(403_500), 9, 2, false), Next::Nothing);
    }

    #[test]
    fn taken_away_in_the_middle_of_the_game() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut w = Watch::default();
        w.look(at(0), 0, 1, false);
        w.look(at(500), 100, 1, false);
        assert_eq!(w.look(at(1_000), 100, 1, true), Next::Nothing);
        assert_eq!(w.look(at(3_100), 100, 1, true), Next::Tables);
    }
}
