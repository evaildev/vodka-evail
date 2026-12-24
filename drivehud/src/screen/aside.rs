//! Lets the game's own choices show where the speedometer stands, as up to v1.3.3 (2026-12-16):
//! what the game shows in the lower right corner, for what one holds in the hand, a car or a race.
//!
//! The gauge is drawn right after vodka puts the game's picture into the swap chain's buffer and
//! before it draws the game's interface over it (`present.rs`), so what the game shows there is
//! over the gauge. Some twenty times a second the gauge's corner is copied twice, right after the
//! gauge is drawn and as it is presented: what differs is what the game drew there. Inside vodka
//! (up to v1.3.3) the gauge read the interface's own plane; a mod does not get that plane, but the
//! two copies tell the same.
//!
//! While something is drawn there the gauge stays where it is and fades toward its right side, out
//! of focus, as something one does not quite look at; a moment after it is gone the gauge is whole
//! again. Only what covers most of it (a car's card, a message on the phone) makes it go
//! altogether.
//!
//! In a race the lap, the place and the time stand there for minutes, and the speed is what one
//! wants to see: the gauge goes up and stands whole above them. They are told from the choices by
//! the place's solid plate, as wide as no keycap and taller than any line of text. A call's card lies
//! there for a minute or more, as wide as the gauge and wider but low: the gauge slides up above that
//! one too (2026-12-20), and does not fade for it.
//!
//! In a 4K picture the game draws its interface straight into it, before the gauge comes on, and the
//! two copies are always the same. Then the gauge stands so far up from its corner that the game's
//! choices and a call's card have the corner for themselves ([`RAISED`], 2026-12-22). Something higher
//! there (a message of some lines) the mod in the game tells, which asks the game's HUD itself: the
//! gauge goes up above that too, or altogether where it reaches too far ([`told`], 2026-12-23). For the
//! choices of what to say it goes up while their key is held ([`Held`], 2026-12-24).
//!
//! The same where no look is ever answered, whatever the picture's size: the port puts the picture
//! together in a way that DriveHUD does not know, and the gauge lies over all of it ([`DEAF`], 2026-12-24).
//!
//! What frame generation makes its pictures from is best without the gauge: it drags a faint copy of it
//! along with the road. While nothing of the game's is where the gauge stands ([`alone`]) it is drawn on
//! the finished pictures instead (`present.rs`, 2026-12-24).
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Between two looks at the plane.
const LOOK_EVERY: Duration = Duration::from_millis(45);
/// A look whose answer has not come by then was lost (its list did not run): asked anew.
const LOOK_LOST: Duration = Duration::from_secs(1);
/// So many looks in a row must find something, so that a marker passing by moves nothing.
const FOUND_LOOKS: u32 = 2;
/// The gauge is whole again when nothing was there for this long.
const BACK_AFTER: Duration = Duration::from_millis(600);
/// No step for this long: the gauge was hidden, and comes up anew.
const HIDDEN_FOR: Duration = Duration::from_millis(400);
/// Without an answer for this long the gauge shows whatever is there.
const UNHEARD: Duration = Duration::from_millis(1200);
/// And without one for this long the looks find nothing here ([`DEAF`]).
const DEAF_AFTER: Duration = Duration::from_secs(3);
/// Nothing was where the gauge stands for this long: it is [`alone`] there. Fewer texels than this in
/// a look are nothing.
const ALONE_AFTER: Duration = Duration::from_millis(1200);
const ALONE_BELOW: usize = 10;
/// An output this tall may have the game's interface in its picture already, where no look finds it.
const TALL: u32 = 2160;
/// So far up the gauge stands there, in parts of the output's height: above three choices, and above a
/// call's card.
const RAISED: f32 = 0.086;
/// And so far up while the player looks at the choices of what to say: above four of them.
const TALKS: f32 = 0.18;
/// What reaches further up than this over the gauge's place there covers it.
const COVERS: f32 = 0.2;
/// How long the fade takes, and the way back, in seconds.
const OUT_TAKES: f32 = 0.3;
const IN_TAKES: f32 = 0.45;

/// A texel of the interface counts from this alpha on (of 255): the soft edge of a shadow does not.
#[cfg(test)]
const SEEN_ALPHA: u32 = 64;
/// Every so many texels of a 3840 x 2160 picture are read, both ways (as many of a smaller one, by its
/// height: 2 at 1440p).
const STRIDE: usize = 3;
/// So many of those read must count (some 20 x 20 texels of a 3840 x 2160 plane).
const ENOUGH: usize = 40;

/// So much of the gauge's left third drawn over, and it goes altogether: from here on a little,
/// from there on whole.
const COVERED: [f32; 2] = [0.3, 0.6];

// A race's lap, place and time, in parts of the output's height (at 1440p: the place's plate is 205
// wide and 86 tall, the lap's 22 above it, a line of choices 36 tall and 34 from the next).
/// A row belongs to a plate if so much of it is drawn over without a gap (and its left end is not).
const PLATE_WIDE: f32 = 0.1;
/// So many such rows in a row make a plate.
const PLATE_TALL: f32 = 0.035;
/// A card across the whole gauge has the gauge above it up to this height over the gauge's bottom
/// line (a call's is 110 of 1440 lines); a taller one covers it (a car's card, the phone).
const CARD_LOW: f32 = 0.13;
/// A row of a card is drawn over from the left on, without a gap, for so much of the gauge's width (a
/// line of text has its gaps), and so many of those read in a row make one: a card that comes up from
/// below is one from the start.
const CARD_WIDE: f32 = 0.8;
const CARD_ROWS: usize = 4;
/// What is this close above the plate belongs to it.
const PLATE_NEAR: f32 = 0.02;
/// So many texels read make a row count as drawn on.
const ROW_SHOWS: u16 = 3;
/// Between what the game shows and the gauge above it.
const ABOVE: f32 = 12.0 / 1440.0;
/// A lift that differs by less is the same.
const SAME_LIFT: f32 = 0.004;
/// How long the way up or down takes, in seconds, and how long less must be wanted before the gauge
/// goes down (the lap blinks, a message comes between).
const LIFT_TAKES: f32 = 0.45;
const DOWN_AFTER: Duration = Duration::from_secs(2);
/// For so many looks the gauge does not fade for what it may be about to go above: a card takes a
/// moment to come up, and where its top ends is not known before.
const RISING_LOOKS: u32 = 8;
/// What the gauge stands above may be there still and not be seen: it is only seen where it differs
/// from what is behind it, and that was the gauge before it went up (2026-12-21: the idle camera's
/// black bar over a picture as black, a call's card as grey as the road behind it). The gauge goes
/// down only once the rows it lay in look otherwise, by so much (of 1, on the average).
const BAND_MOVED: f32 = 0.03;

/// How the gauge is faded for this present: `fade` toward its right side (0 not, 1 as far as it
/// goes), `all` how much of it goes (0 the right side, 1 the whole gauge), `lift` how far above its
/// place it stands, in parts of the output's height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Way {
    pub fade: f32,
    pub all: f32,
    pub lift: f32,
}

impl Way {
    /// Whether nothing of the gauge shows.
    pub fn gone(self) -> bool {
        self.fade >= 1.0 && self.all >= 1.0
    }
}

/// A row of what a look found: how many of its texels are drawn on, how many of those in the
/// gauge's left third, how many are drawn on at least faintly, whether a plate goes through it, or
/// a card across all of the gauge, and how light the row is as shown (the game's interface on it).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    shows: u16,
    left: u16,
    marks: u16,
    plate: bool,
    card: bool,
    shade: f32,
}

/// What a look found: the rows read, from the top; the gauge's own place is the lowest `home` of
/// them, what is above it the room to go up. `third` texels of a row are in the left third, and
/// `tall` rows are the output's height.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    rows: Vec<Row>,
    home: usize,
    third: usize,
    tall: f32,
}

impl Seen {
    /// What is drawn where the gauge stands when lifted by `lift`: how many texels, and the part of
    /// those in its left third.
    fn over(&self, lift: f32) -> (usize, f32) {
        let end = self.rows.len().saturating_sub((lift * self.tall).round() as usize).max(self.home);
        let rows = &self.rows[end - self.home..end];
        let left: usize = rows.iter().map(|r| usize::from(r.left)).sum();
        (rows.iter().map(|r| usize::from(r.shows)).sum(), left as f32 / (self.third * self.home).max(1) as f32)
    }

    /// How far up the gauge has to go to stand above a race's lap, place and time, or above a call's
    /// card; 0 without them.
    fn above(&self) -> f32 {
        let plate = (PLATE_TALL * self.tall) as usize;
        let (mut run, mut card) = (0, 0);
        let Some(mut top) = (0..self.rows.len()).rev().find(|&i| {
            let r = self.rows[i];
            run = if r.plate || r.card { run + 1 } else { 0 };
            card = if r.card { card + 1 } else { 0 };
            run >= plate.max(1) || card >= CARD_ROWS
        }) else {
            return 0.0;
        };
        let near = (PLATE_NEAR * self.tall) as usize;
        let mut gap = 0;
        for i in (0..top).rev() {
            if self.rows[i].marks >= ROW_SHOWS {
                (top, gap) = (i, 0);
            } else {
                gap += 1;
                if gap > near {
                    break;
                }
            }
        }
        let high = (self.rows.len() - top) as f32 / self.tall;
        if high > CARD_LOW && self.rows[top..].iter().any(|r| r.card) {
            return 0.0;
        }
        let room = (self.rows.len() - self.home) as f32 / self.tall;
        (high + ABOVE).min(room)
    }

    /// How light the rows are that what the gauge stands `lift` above lies in, as shown.
    fn band(&self, lift: f32) -> Vec<f32> {
        let n = (((lift - ABOVE) * self.tall).round().max(0.0) as usize).min(self.rows.len());
        self.rows[self.rows.len() - n..].iter().map(|r| r.shade).collect()
    }

    /// Whether those rows look otherwise now than `kept`.
    fn band_moved(&self, lift: f32, kept: &[f32]) -> bool {
        let now = self.band(lift);
        now.len() != kept.len() || now.iter().zip(kept).map(|(a, b)| (a - b).abs()).sum::<f32>() / now.len().max(1) as f32 > BAND_MOVED
    }
}


fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the gauge is on its way: 0 whole, 1 faded.
#[derive(Debug)]
struct Motion {
    out: f32,
    /// Whether it is to be faded.
    away: bool,
    /// How much of it goes, and how much is to.
    all: f32,
    all_to: f32,
    /// Looks in a row that found something.
    found: u32,
    clear_since: Option<Instant>,
    /// How far up it stands: from where to where it goes, and how much of the way is done.
    lift: [f32; 2],
    lifted: f32,
    /// Looks in a row that wanted it further up, those of them that wanted it as far as the last,
    /// how far that was, and since when they want it further down.
    rising: u32,
    higher: u32,
    wanted: f32,
    lower_since: Option<Instant>,
    /// How the rows looked that what it stands above lay in, when it was last seen.
    band: Vec<f32>,
    /// It went up for a key that is held.
    for_key: bool,
    /// The last look's answer, or the last word of the mod's where no look finds anything.
    heard: Option<Instant>,
    /// The last look's answer.
    looked: Option<Instant>,
    /// Since when the looks find nothing where it stands.
    free_since: Option<Instant>,
    /// The looks cannot find the game's interface here: it stands up out of its way.
    blind: bool,
    /// The last step, and the first since the gauge shows.
    at: Option<Instant>,
    since: Option<Instant>,
}

impl Motion {
    const fn new() -> Motion {
        Motion {
            out: 1.0,
            away: true,
            all: 0.0,
            all_to: 0.0,
            found: 0,
            clear_since: None,
            lift: [0.0; 2],
            lifted: 1.0,
            rising: 0,
            higher: 0,
            wanted: 0.0,
            lower_since: None,
            band: Vec::new(),
            for_key: false,
            heard: None,
            looked: None,
            free_since: None,
            blind: false,
            at: None,
            since: None,
        }
    }

    /// How far up it stands now.
    fn lift_now(&self) -> f32 {
        self.lift[0] + (self.lift[1] - self.lift[0]) * smooth(self.lifted)
    }

    /// A look's answer about how far up it is to stand.
    fn hear_lift(&mut self, seen: &Seen, first: bool, now: Instant) {
        let want = seen.above();
        let to = self.lift[1];
        if first {
            (self.lift, self.lifted, self.band) = ([want; 2], 1.0, seen.band(want));
            return;
        }
        if want > to + SAME_LIFT {
            self.rising += 1;
            self.higher = if (want - self.wanted).abs() <= SAME_LIFT { self.higher + 1 } else { 1 };
        } else {
            (self.rising, self.higher) = (0, 0);
        }
        self.wanted = want;
        if want < to - SAME_LIFT {
            // Not seen is not gone: only rows that look otherwise now tell that it is.
            if self.band.is_empty() || seen.band_moved(to, &self.band) {
                self.lower_since.get_or_insert(now);
            } else {
                self.lower_since = None;
            }
        } else {
            self.lower_since = None;
            if to > 0.0 {
                self.band = seen.band(to);
            }
        }
        if self.higher >= FOUND_LOOKS || self.lower_since.is_some_and(|at| now.duration_since(at) >= DOWN_AFTER) {
            (self.lift, self.lifted, self.band) = ([self.lift_now(), want], 0.0, seen.band(want));
            (self.rising, self.higher, self.lower_since) = (0, 0, None);
        }
    }

    /// A look's answer: what the game draws over the gauge's place and above it.
    fn hear(&mut self, seen: &Seen, now: Instant) {
        let first = self.heard.is_none();
        (self.heard, self.looked) = (Some(now), Some(now));
        if self.blind {
            return;
        }
        self.hear_lift(seen, first, now);
        // Where it goes is what counts, not where it is on the way.
        let (texels, left) = seen.over(self.lift[1]);
        self.free_since = (self.rising == 0 && texels < ALONE_BELOW).then(|| self.free_since.unwrap_or(now));
        if (1..=RISING_LOOKS).contains(&self.rising) {
            return;
        }
        if texels >= ENOUGH {
            self.found += 1;
            self.clear_since = None;
            if self.found >= FOUND_LOOKS {
                self.away = true;
                self.all_to = smooth((left - COVERED[0]) / (COVERED[1] - COVERED[0]));
            }
            return;
        }
        self.found = 0;
        let since = *self.clear_since.get_or_insert(now);
        if first || now.duration_since(since) >= BACK_AFTER {
            self.away = false;
        }
    }

    /// Where the looks find nothing: up at once above what the mod says is there, down again only when
    /// that is gone for a while (the next message comes soon), or at once when a held key was let go.
    /// Nothing is drawn over the gauge there: it comes and goes as a whole.
    fn stand(&mut self, b: Blind, now: Instant) {
        self.heard = Some(now);
        self.away = b.covered;
        self.all_to = 1.0;
        let lower = b.lift < self.lift[1] - SAME_LIFT;
        if !lower {
            self.lower_since = None;
        }
        let waited = lower && now.saturating_duration_since(*self.lower_since.get_or_insert(now)) >= DOWN_AFTER;
        let down = lower && !b.covered && (waited || self.for_key);
        self.for_key = b.for_key;
        if b.lift > self.lift[1] + SAME_LIFT || down {
            (self.lift, self.lifted, self.lower_since) = ([self.lift_now(), b.lift], 0.0, None);
        }
    }

    /// The way at `now`, one step on from the last.
    /// `blind`: no look finds anything on this output, and where it stands then.
    fn step(&mut self, now: Instant, blind: Option<Blind>) -> Way {
        let passed = self.at.map(|at| now.saturating_duration_since(at));
        if passed.is_none_or(|p| p > HIDDEN_FOR) {
            // It was hidden: whole from the left on, once a look found its place clear.
            let lift = blind.map_or(0.0, |b| b.lift);
            let all = f32::from(u8::from(blind.is_some()));
            *self = Motion { at: Some(now), since: Some(now), lift: [lift; 2], all, all_to: all, blind: blind.is_some(), ..Motion::new() };
            return self.way();
        }
        if self.blind != blind.is_some() {
            // A look found something after all (or the output is another one): down, as after a race.
            (self.lift, self.lifted, self.blind) = ([self.lift_now(), blind.map_or(0.0, |b| b.lift)], 0.0, blind.is_some());
            self.lower_since = None;
        } else if let Some(b) = blind {
            self.stand(b, now);
        }
        let dt = passed.unwrap_or_default().as_secs_f32().min(0.05);
        self.at = Some(now);
        let last = self.heard.or(self.since).unwrap_or(now);
        let away = self.away && now.saturating_duration_since(last) < UNHEARD;
        if self.out <= 0.0 {
            self.all = self.all_to;
        } else if away {
            let by = dt / OUT_TAKES;
            self.all = if self.all_to > self.all { (self.all + by).min(self.all_to) } else { (self.all - by).max(self.all_to) };
        }
        self.lifted = (self.lifted + dt / LIFT_TAKES).min(1.0);
        self.out = if away { (self.out + dt / OUT_TAKES).min(1.0) } else { (self.out - dt / IN_TAKES).max(0.0) };
        self.way()
    }

    fn way(&self) -> Way {
        Way { fade: smooth(self.out), all: self.all, lift: self.lift_now() }
    }

    /// Whether it shows for so long without the answer of a single look that none will come.
    fn deaf(&self, now: Instant) -> bool {
        self.since.is_some_and(|since| now.saturating_duration_since(self.looked.map_or(since, |l| l.max(since))) >= DEAF_AFTER)
    }

    /// Whether it stands whole and still with nothing of the game's there.
    fn alone(&self, now: Instant) -> bool {
        let lately = self.looked.is_some_and(|l| now.saturating_duration_since(l) < UNHEARD);
        lately && self.out <= 0.0 && self.lifted >= 1.0 && self.free_since.is_some_and(|f| now.saturating_duration_since(f) >= ALONE_AFTER)
    }
}


static MOTION: Mutex<Motion> = Mutex::new(Motion::new());

/// A look has found something the game drew: they work here.
static SEES: AtomicBool = AtomicBool::new(false);

/// No look is answered here, whatever the output's size: until one is.
static DEAF: AtomicBool = AtomicBool::new(false);

/// Whether the looks cannot find the game's interface on an output `tall` texels high: a 4K one, for as
/// long as none has, or any where none is answered.
fn blind(tall: u32) -> bool {
    blind_where(tall, SEES.load(Ordering::Relaxed), DEAF.load(Ordering::Relaxed))
}

fn blind_where(tall: u32, sees: bool, deaf: bool) -> bool {
    deaf || tall >= TALL && !sees
}

/// Whether nothing the game draws is lost when the gauge is drawn over the finished picture of an output
/// `tall` texels high, and not under the game's interface: none is there, or it is in the picture already.
pub(super) fn alone(now: Instant, tall: u32) -> bool {
    blind(tall) || MOTION.lock().unwrap_or_else(|e| e.into_inner()).alone(now)
}

/// As if no look were ever answered here (or as if they were), for the tests.
#[cfg(test)]
pub(super) fn set_deaf(deaf: bool) {
    DEAF.store(deaf, Ordering::Relaxed);
}

/// Where the gauge stands while no look finds anything, and whether what is there covers it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Blind {
    lift: f32,
    covered: bool,
    /// So far up only while a key is held.
    for_key: bool,
}

/// What the player holds that has the game show something in the gauge's corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Held {
    #[default]
    Nothing,
    /// The choices of what to say to somebody.
    Talk,
    /// The vehicle's card, which covers the gauge.
    Card,
}

static HELD: AtomicU8 = AtomicU8::new(0);

/// What is held now; whether the gauge makes way for it by itself, where no look finds anything.
pub fn held(what: Held) -> bool {
    HELD.store(what as u8, Ordering::Relaxed);
    MOTION.lock().unwrap_or_else(|e| e.into_inner()).blind
}

/// Where it stands for something whose upper edge is at `top`, its own bottom line at `bottom` (both in
/// parts of the output's height, from its top), and for what is `held`; nothing is there without them.
fn blind_stand(top: Option<f32>, bottom: f32, held: Held) -> Blind {
    let high = top.map_or(0.0, |t| bottom - t);
    if high > COVERS || held == Held::Card {
        return Blind { lift: RAISED, covered: true, for_key: false };
    }
    let lift = if high > 0.0 { (high + ABOVE).max(RAISED) } else { RAISED };
    if held == Held::Talk && lift < TALKS {
        return Blind { lift: TALKS, covered: false, for_key: true };
    }
    Blind { lift, covered: false, for_key: false }
}

/// The upper edge of what the game shows in the gauge's corner, as the mod in the game says it (a
/// `f32`'s bits; 0 nothing).
static TOLD: AtomicU32 = AtomicU32::new(0);

/// Where the log last said that it stands.
static STANDS: Mutex<Blind> = Mutex::new(Blind { lift: RAISED, covered: false, for_key: false });

/// What the mod in the game says of the corner.
pub fn told(top: Option<f32>) {
    TOLD.store(top.unwrap_or(0.0).to_bits(), Ordering::Relaxed);
}

/// Whether the looks find nothing on an output `tall` texels high, and the mod is to be asked.
pub fn asks(tall: u32) -> bool {
    blind(tall)
}

/// How the gauge is faded in this present on an output `tall` texels high, its bottom line at `bottom`
/// (in parts of the height), the looks' answers heard first.
pub fn step(now: Instant, tall: u32, bottom: f32) -> Way {
    let blind = blind(tall);
    let told = Some(f32::from_bits(TOLD.load(Ordering::Relaxed))).filter(|&t| t > 0.0);
    let held = match HELD.load(Ordering::Relaxed) {
        1 => Held::Talk,
        2 => Held::Card,
        _ => Held::Nothing,
    };
    let stand = blind.then(|| blind_stand(told, bottom, held));
    let mut motion = MOTION.lock().unwrap_or_else(|e| e.into_inner());
    let was = motion.blind;
    let way = motion.step(now, stand);
    if motion.deaf(now) && !DEAF.swap(true, Ordering::Relaxed) {
        crate::log!("screen: no look at the corner is answered: the speedometer lies over all the game shows here, and stands above its choices");
    }
    if let Some(b) = stand {
        // Told when it changes, not each time it comes back from being hidden.
        let at = Blind { lift: motion.lift[1], ..b };
        let mut said = STANDS.lock().unwrap_or_else(|e| e.into_inner());
        if at != *said {
            let what = if at.covered {
                "is covered by what the game shows there"
            } else if at.lift > said.lift {
                "goes above what the game shows there"
            } else {
                "is in its place again"
            };
            crate::log!("screen: the speedometer {what} ({:.3} of the height)", at.lift);
            *said = at;
        }
    }
    if blind && !was && !DEAF.load(Ordering::Relaxed) {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            crate::log!("screen: a 4K picture has the game's interface in it already: the speedometer stands above the game's choices");
        }
    }
    way
}

/// A look's answer.
fn heard(seen: &Seen, now: Instant) {
    if !SEES.load(Ordering::Relaxed) && seen.over(0.0).0 >= ENOUGH {
        SEES.store(true, Ordering::Relaxed);
    }
    if DEAF.swap(false, Ordering::Relaxed) {
        crate::log!("screen: the looks at the corner are answered again");
    }
    let mut motion = MOTION.lock().unwrap_or_else(|e| e.into_inner());
    let (was, stood) = (motion.away, motion.lift[1]);
    motion.hear(seen, now);
    if motion.lift[1] != stood {
        crate::log!("screen: the speedometer goes {} ({:.3} of the height)", if motion.lift[1] > stood { "above what the game shows there" } else { "back down" }, motion.lift[1]);
    }
    if motion.away != was {
        let (texels, left) = seen.over(motion.lift[1]);
        crate::log!(
            "screen: the speedometer {} ({texels} texels read there, {:.2} of its left third)",
            if motion.away { "fades for what the game shows there" } else { "is whole again" },
            left
        );
    }
}

/// Whether the gauge fades by itself now (looks are answered).
pub fn watching(now: Instant) -> bool {
    let motion = MOTION.lock().unwrap_or_else(|e| e.into_inner());
    !motion.blind && motion.heard.is_some_and(|at| now.saturating_duration_since(at) < UNHEARD)
}

/// What a look found: one byte a texel, `width` x `height`, [`DRAWN`] where the game drew, [`FAINT`]
/// where it drew only a little; read every `stride`th texel both ways, and `shades` how light each
/// row read is as shown. Its lowest `home` texels are the gauge's own place, and the output is
/// `tall` texels high.
fn seen_mask(mask: &[u8], [width, height]: [u32; 2], stride: usize, [home, tall]: [u32; 2], shades: &[f32]) -> Seen {
    let w = width as usize;
    let across = w.div_ceil(stride);
    let third = (w / 3).div_ceil(stride);
    let tall = tall as f32 / stride as f32;
    let wide = ((PLATE_WIDE * tall) as usize).max(1);
    let rows: Vec<Row> = mask
        .chunks_exact(w.max(1))
        .take(height as usize)
        .step_by(stride)
        .enumerate()
        .map(|(n, row)| {
            let mut r = Row { shows: 0, left: 0, marks: 0, plate: false, card: false, shade: shades.get(n).copied().unwrap_or(0.0) };
            // A plate is drawn solid; a card may be see-through, and as dark as what is behind it in
            // places (2026-12-21: a call's card is 28 % of the picture behind it, blurred, and 72 %
            // of a grey): it is told by what is drawn on it at least faintly.
            // Told so only from the piece's left edge on (a call's card and the idle camera's bar come
            // from further left), so that a race's time, its digits' shadows between them, stays none.
            let (mut run, mut longest, mut at_left) = (0usize, 0usize, false);
            let (mut faint, mut from_edge) = (0usize, 0usize);
            for (i, &m) in row.iter().step_by(stride).enumerate() {
                if m == 0 {
                    (run, faint) = (0, 0);
                    continue;
                }
                faint += 1;
                if faint == i + 1 {
                    from_edge = faint;
                }
                r.marks += 1;
                if m < DRAWN {
                    run = 0;
                    continue;
                }
                run += 1;
                longest = longest.max(run);
                r.shows += 1;
                r.left += u16::from(i < third);
                at_left |= i < across / 10;
            }
            r.plate = longest >= wide && !at_left;
            r.card = (at_left && longest as f32 >= CARD_WIDE * across as f32) || from_edge as f32 >= CARD_WIDE * across as f32;
            r
        })
        .collect();
    let home = (home as usize).div_ceil(stride).min(rows.len());
    Seen { rows, home, third, tall }
}

/// The stride for an output `tall` texels high: as [`STRIDE`] on a 2160-line one.
fn stride_for(tall: u32) -> usize {
    ((STRIDE as f32 * tall as f32 / 2160.0).round() as usize).max(1)
}

/// How far apart two texels' colours are, 0 to 1 (as shown: gamma or PQ as stored; half floats by
/// their square root).
fn apart(format: DXGI_FORMAT, a: &[u8], b: &[u8]) -> f32 {
    match format {
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let (x, y) = (u32::from_le_bytes([a[0], a[1], a[2], a[3]]), u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            (0..3).map(|i| ((x >> (10 * i)) & 1023).abs_diff((y >> (10 * i)) & 1023)).max().unwrap_or(0) as f32 / 1023.0
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => (0..3)
            .map(|i| {
                let h = |p: &[u8]| half(u16::from_le_bytes([p[2 * i], p[2 * i + 1]])).max(0.0).sqrt();
                (h(a) - h(b)).abs()
            })
            .fold(0.0, f32::max),
        _ => (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0) as f32 / 255.0,
    }
}

fn half(h: u16) -> f32 {
    let exp = i32::from((h >> 10) & 0x1F);
    let man = f32::from(h & 0x3FF);
    let v = if exp == 0 { man / 1024.0 * 2f32.powi(-14) } else if exp == 31 { 0.0 } else { (1.0 + man / 1024.0) * 2f32.powi(exp - 15) };
    if h & 0x8000 != 0 { -v } else { v }
}

/// A texel counts as drawn on by the game when its colour moved this far (of 1): what was an alpha
/// of 64 of 255 on the plane is about this much on the glass by day.
const MOVED: f32 = 0.125;
/// And as drawn on a little from this far on (the two copies are of one picture: nothing else
/// moves a texel at all).
const MOVED_FAINT: f32 = 0.03;
/// What a look's mask holds for a texel: drawn on, a little, or not.
const DRAWN: u8 = 2;
const FAINT: u8 = 1;

/// A texel's mark in a look's mask, by how far its colour moved.
fn mark(moved: f32) -> u8 {
    if moved >= MOVED {
        DRAWN
    } else if moved >= MOVED_FAINT {
        FAINT
    } else {
        0
    }
}

/// How light a texel is, 0 to 1, as shown (as [`apart`] reads it).
fn light(format: DXGI_FORMAT, p: &[u8]) -> f32 {
    match format {
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let x = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            (0..3).map(|i| (x >> (10 * i)) & 1023).sum::<u32>() as f32 / (3.0 * 1023.0)
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => (0..3).map(|i| half(u16::from_le_bytes([p[2 * i], p[2 * i + 1]])).max(0.0).sqrt().min(1.0)).sum::<f32>() / 3.0,
        _ => (0..3).map(|i| u32::from(p[i])).sum::<u32>() as f32 / (3.0 * 255.0),
    }
}

fn texel_bytes(format: DXGI_FORMAT) -> usize {
    if format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 }
}

// ---- The two copies ------------------------------------------------------------------------

/// The corner copied right after the gauge (`a`) and as vodka hands the buffer on to be presented,
/// the game's interface on it (`b`); behind `b`'s rows a word the list writes once both are done.
struct Look {
    a: ID3D12Resource,
    b: ID3D12Resource,
    /// The piece: left, top, width, height in the output; its lowest `home` lines the gauge's own
    /// place; the output's height; the buffers' format and row pitch.
    rect: [u32; 4],
    home: u32,
    tall: u32,
    format: DXGI_FORMAT,
    pitch: u32,
    state: State,
    /// The number of the last look asked, written behind `b`'s rows when it is done.
    asked: u32,
    /// Since when, and the looks answered, and the texels found in them (for the log).
    at: Instant,
    answered: u32,
    found: usize,
    said: Instant,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    /// The first copy is in vodka's list for the buffer at this address.
    First(usize),
    /// Both copies are in vodka's list.
    Sent,
}

// SAFETY: D3D12 resources are free-threaded; used under the lock.
unsafe impl Send for Look {}

static LOOK: Mutex<Option<Look>> = Mutex::new(None);
/// The buffers of looks that were lost, which a list that has not run yet may still write to.
static LOST: Mutex<super::gpu::Kept<Look>> = Mutex::new(super::gpu::Kept::new());

/// How long a lost look's buffers are kept at the least.
const LOST_KEPT: Duration = Duration::from_secs(10);
/// Room behind the rows of `b` for the word written when the look is done.
const MARK: u64 = 256;

fn readback(host: &super::Host, size: u64) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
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
    let mut made = None;
    // SAFETY: plain creation.
    unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made) }.ok()?;
    made
}

fn copy(list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, to: &ID3D12Resource, [x, y, w, h]: [u32; 4], format: DXGI_FORMAT, pitch: u32) {
    let dst = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: borrowed pointers the locations never release.
        pResource: unsafe { std::mem::transmute_copy(to) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: w, Height: h, Depth: 1, RowPitch: pitch } },
        },
    };
    let src = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(back) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    // SAFETY: an open list; the piece lies in the buffer and fits ours.
    unsafe { list.CopyTextureRegion(&dst, 0, 0, 0, &src, Some(&D3D12_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 })) };
}

fn raw(r: &ID3D12Resource) -> usize {
    windows::core::Interface::as_raw(r) as usize
}

/// Right after the gauge was drawn under the interface into `back` (a copy destination, left so):
/// the first copy of the corner, when a look is due. `rect` is where the gauge stands (unlifted)
/// and `room` the lines above it it may go up into. Whether a copy was made.
pub(super) fn first(host: &super::Host, list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, format: DXGI_FORMAT, out: [u32; 2], [x, y, w, h]: [u32; 4], room: u32) -> bool {
    if ![DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT].contains(&format) {
        return false;
    }
    let now = Instant::now();
    let room = room.min(y);
    let rect = [x, y - room, w.min(out[0].saturating_sub(x)), (h + room).min(out[1].saturating_sub(y - room))];
    if rect[2] == 0 || rect[3] == 0 {
        return false;
    }
    let mut slot = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = slot.as_ref() {
        let passed = now.saturating_duration_since(l.at);
        if (l.state != State::Idle && passed < LOOK_LOST) || (l.state == State::Idle && passed < LOOK_EVERY) {
            return false;
        }
    }
    let pitch = (rect[2] * texel_bytes(format) as u32).next_multiple_of(256);
    // Another piece, or the last look was lost (its list did not run): new buffers.
    if slot.as_ref().is_none_or(|l| l.rect != rect || l.format != format || l.tall != out[1] || l.state != State::Idle) {
        let size = u64::from(pitch) * u64::from(rect[3]);
        let (Some(a), Some(b)) = (readback(host, size), readback(host, size + MARK)) else { return false };
        let (said, answered, found) = slot.as_ref().map_or((now, 0, 0), |l| (l.said, l.answered, l.found));
        if let Some(l) = slot.take().filter(|l| l.state != State::Idle) {
            LOST.lock().unwrap_or_else(|e| e.into_inner()).keep(now, l, LOST_KEPT, 4);
        }
        *slot = Some(Look { a, b, rect, home: h, tall: out[1], format, pitch, state: State::Idle, asked: 0, at: now, answered, found, said });
    }
    let Some(l) = slot.as_mut() else { return false };
    // SAFETY: an open list; the buffer is a copy destination here.
    unsafe {
        list.ResourceBarrier(&[super::gpu::transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        copy(list, back, &l.a, l.rect, format, l.pitch);
        list.ResourceBarrier(&[super::gpu::transition(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST)]);
    }
    l.state = State::First(raw(back));
    l.at = now;
    true
}

/// The second copy, in vodka's list as it hands `back` on to be presented (`before`: the state the
/// buffer is in there, left so), and the word that says both are done.
pub(super) fn second(list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, before: D3D12_RESOURCE_STATES) {
    let mut slot = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(l) = slot.as_mut().filter(|l| l.state == State::First(raw(back))) else { return };
    let Ok(list2) = windows::core::Interface::cast::<ID3D12GraphicsCommandList2>(list) else {
        l.state = State::Idle;
        return;
    };
    l.asked = l.asked.wrapping_add(1).max(1);
    // SAFETY: an open list; the buffer is in `before` here, and put back in it.
    unsafe {
        if before != D3D12_RESOURCE_STATE_COPY_SOURCE {
            list.ResourceBarrier(&[super::gpu::transition(back, before, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        }
        copy(list, back, &l.b, l.rect, l.format, l.pitch);
        if before != D3D12_RESOURCE_STATE_COPY_SOURCE {
            list.ResourceBarrier(&[super::gpu::transition(back, D3D12_RESOURCE_STATE_COPY_SOURCE, before)]);
        }
        let word = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: l.b.GetGPUVirtualAddress() + u64::from(l.pitch) * u64::from(l.rect[3]), Value: l.asked };
        list2.WriteBufferImmediate(1, &word, Some(&D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT));
    }
    l.state = State::Sent;
}

/// At a present: the answer of a look sent, heard once vodka's list has run.
pub(super) fn answer() {
    let mut slot = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(l) = slot.as_mut() else { return };
    if l.state != State::Sent {
        return;
    }
    let size = l.pitch as usize * l.rect[3] as usize;
    let mut pb = std::ptr::null_mut();
    // SAFETY: a readback buffer, mapped to read; its word read alone first.
    if unsafe { l.b.Map(0, None, Some(&mut pb)) }.is_err() || pb.is_null() {
        return;
    }
    // SAFETY: the buffer holds `size + MARK` bytes.
    let done = unsafe { (pb as *const u8).add(size).cast::<u32>().read_volatile() } == l.asked;
    if !done {
        // SAFETY: as mapped above; nothing written.
        unsafe { l.b.Unmap(0, Some(&D3D12_RANGE::default())) };
        return;
    }
    l.state = State::Idle;
    let now = Instant::now();
    let mut pa = std::ptr::null_mut();
    // SAFETY: as above: the card is done with both (the word comes after the copies).
    if unsafe { l.a.Map(0, None, Some(&mut pa)) }.is_err() || pa.is_null() {
        unsafe { l.b.Unmap(0, Some(&D3D12_RANGE::default())) };
        return;
    }
    // SAFETY: the buffers hold `size` bytes.
    let (a, b) = unsafe { (std::slice::from_raw_parts(pa as *const u8, size), std::slice::from_raw_parts(pb as *const u8, size)) };
    let [_, _, w, h] = l.rect;
    let tb = texel_bytes(l.format);
    // Only the texels read are looked at (every `stride`th both ways), on the thread that presents;
    // and how light each row read is as shown, the game's interface on it.
    let stride = stride_for(l.tall);
    let mut mask = vec![0u8; w as usize * h as usize];
    let mut shades = Vec::with_capacity((h as usize).div_ceil(stride));
    for row in (0..h as usize).step_by(stride) {
        let (ra, rb) = (&a[row * l.pitch as usize..], &b[row * l.pitch as usize..]);
        let (mut sum, mut n) = (0.0, 0);
        for col in (0..w as usize).step_by(stride) {
            let at = col * tb;
            mask[row * w as usize + col] = mark(apart(l.format, &ra[at..at + tb], &rb[at..at + tb]));
            sum += light(l.format, &rb[at..at + tb]);
            n += 1;
        }
        shades.push(sum / n.max(1) as f32);
    }
    // SAFETY: as mapped above; nothing written.
    unsafe {
        l.a.Unmap(0, Some(&D3D12_RANGE::default()));
        l.b.Unmap(0, Some(&D3D12_RANGE::default()));
    }
    let seen = seen_mask(&mask, [w, h], stride, [l.home, l.tall], &shades);
    l.answered += 1;
    l.found += seen.over(0.0).0;
    if now.saturating_duration_since(l.said) >= Duration::from_secs(20) {
        crate::log!("screen: {} looks at the corner in 20 s, {} texels found in them", l.answered, l.found);
        (l.said, l.answered, l.found) = (now, 0, 0);
    }
    drop(slot);
    heard(&seen, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The old plane look's reading, for the old tests: the alpha of every texel of a plane piece
    /// (4 bytes a texel), turned into what the two copies would find.
    fn seen(bytes: &[u8], [width, height]: [u32; 2], pitch: usize, format: DXGI_FORMAT, [home, tall]: [u32; 2]) -> Seen {
        let ten_bit = format == DXGI_FORMAT_R10G10B10A2_UNORM;
        let mut mask = vec![0u8; width as usize * height as usize];
        // What is drawn as light as its alpha, over a black picture.
        let mut shades = Vec::new();
        for (r, row) in bytes.chunks_exact(pitch).take(height as usize).enumerate() {
            let mut sum = 0.0;
            for (c, texel) in row[..width as usize * 4].chunks_exact(4).enumerate() {
                let alpha = if ten_bit { u32::from(texel[3] >> 6) * 85 } else { u32::from(texel[3]) };
                mask[r * width as usize + c] = if alpha >= SEEN_ALPHA { DRAWN } else { 0 };
                sum += alpha as f32 / 255.0;
            }
            if r % STRIDE == 0 {
                shades.push(sum / width.max(1) as f32);
            }
        }
        seen_mask(&mask, [width, height], STRIDE, [home, tall], &shades)
    }

    /// The piece of a `plane` wide and high in texels that lies over `[x, y, w, h]` of an output
    /// `out` wide and high: left, top, right, bottom.
    fn piece(plane: [u32; 2], out: [u32; 2], [x, y, w, h]: [u32; 4]) -> Option<[u32; 4]> {
        let to = |v: u32, i: usize, up: bool| {
            let of = u64::from(v) * u64::from(plane[i]);
            let by = u64::from(out[i].max(1));
            ((if up { of.div_ceil(by) } else { of / by }) as u32).min(plane[i])
        };
        let r = [to(x, 0, false), to(y, 1, false), to(x + w, 0, true), to(y + h, 1, true)];
        (r[2] > r[0] && r[3] > r[1]).then_some(r)
    }

    #[test]
    fn the_two_copies_find_what_was_drawn_between_them() {
        // A 1440p corner of 300 x 640: the copies differ where a white box was drawn over the glass.
        let (w, h) = (300u32, 640u32);
        let pitch = (w * 4).next_multiple_of(256) as usize;
        let a = vec![120u8; pitch * h as usize];
        let mut b = a.clone();
        for row in 400..440 {
            for col in 60..240 {
                b[row * pitch + col * 4..][..3].fill(255);
            }
        }
        let tb = 4;
        let mut mask = vec![0u8; (w * h) as usize];
        for row in 0..h as usize {
            for col in 0..w as usize {
                let at = row * pitch + col * tb;
                mask[row * w as usize + col] = mark(apart(DXGI_FORMAT_R8G8B8A8_UNORM, &a[at..at + 4], &b[at..at + 4]));
            }
        }
        let seen = seen_mask(&mask, [w, h], stride_for(1440), [340, 1440], &[]);
        assert_eq!(stride_for(1440), 2);
        assert_eq!(stride_for(2160), 3);
        let (texels, _) = seen.over(0.0);
        assert_eq!(texels, 90 * 20, "every second texel of the box, both ways");
        // The same colours in all formats: nothing.
        assert_eq!(apart(DXGI_FORMAT_R10G10B10A2_UNORM, &[1, 2, 3, 4], &[1, 2, 3, 4]), 0.0);
        assert_eq!(apart(DXGI_FORMAT_R16G16B16A16_FLOAT, &[0; 8], &[0; 8]), 0.0);
        // Half floats: 1.0 against 0.25 is 0.5 apart by their square roots.
        let one = 0x3C00u16.to_le_bytes();
        let quarter = 0x3400u16.to_le_bytes();
        let f = |c: [u8; 2]| [c[0], c[1], c[0], c[1], c[0], c[1], 0, 0];
        assert!((apart(DXGI_FORMAT_R16G16B16A16_FLOAT, &f(one), &f(quarter)) - 0.5).abs() < 1e-3);
    }


    const FRAME: Duration = Duration::from_millis(10);

    // The corner of a 2560 x 1440 picture on the title's 4K plane: the gauge with its key panel, and
    // the room above it.
    const GAUGE: [u32; 4] = [2217, 1063, 300, 340];
    const ROOM: u32 = 300;

    #[test]
    fn it_stands_above_the_choices_where_no_look_finds_them() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut m = Motion::new();
        let stands = |blind: bool| blind.then(|| blind_stand(None, 0.974, Held::Nothing));
        let run = |m: &mut Motion, from: u64, to: u64, blind: bool| {
            let mut way = Way::default();
            for n in (from..to).step_by(16) {
                way = m.step(ms(n), stands(blind));
                if n % 48 == 0 {
                    m.hear(&nothing(), ms(n));
                }
            }
            way
        };
        let up = Way { fade: WHOLE, all: 1.0, lift: RAISED };
        assert_eq!(m.step(ms(0), stands(true)).lift, RAISED, "up there from the start");
        assert_eq!(run(&mut m, 16, 1000, true), up);
        assert_eq!(run(&mut m, 1000, 9000, true), up, "and it stays");
        // Three choices and a call's card (at 1440p) have the corner for themselves.
        assert!(bottom(RAISED) <= 1403.0 - 36.0 - 2.0 * 34.0 && bottom(RAISED) <= 1403.0 - 110.0);
        // A look finds something after all: down to its corner, on its way there and not at once.
        let on_its_way = run(&mut m, 9000, 9100, false).lift;
        assert!(on_its_way > 0.0 && on_its_way < RAISED, "{on_its_way}");
        assert_eq!(run(&mut m, 9100, 10_500, false).lift, 0.0);
        // Only a 4K picture has the interface in it, for as long as no look says otherwise; and any
        // where no look is answered.
        assert!(!blind_where(1440, false, false) && !blind_where(1600, false, false) && !blind_where(2160, true, false));
        assert!(blind_where(2160, false, false) && blind_where(1440, false, true) && blind_where(1080, true, true));
    }

    /// Issue 16: where the port puts the picture together otherwise no look comes, and the gauge lay over
    /// the game's messages.
    #[test]
    fn it_is_deaf_when_no_look_is_ever_answered() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        let steps = |m: &mut Motion, now: &mut Instant, ms: u64| {
            for _ in 0..ms / 10 {
                *now += FRAME;
                m.step(*now, None);
            }
            m.deaf(*now)
        };
        assert!(!steps(&mut m, &mut now, 2900), "one may still come");
        assert!(steps(&mut m, &mut now, 200));
        m.hear(&nothing(), now);
        assert!(!steps(&mut m, &mut now, 2900), "one came");
        // Hidden for longer than that: the wait begins anew.
        now += Duration::from_secs(20);
        assert!(!m.deaf(m.at.unwrap_or(now)));
        m.step(now, None);
        assert!(!m.deaf(now) && !steps(&mut m, &mut now, 2900));
        // The mod's word on the corner is no look.
        for _ in 0..400 {
            now += FRAME;
            m.step(now, Some(blind_stand(None, 0.974, Held::Nothing)));
        }
        assert!(m.deaf(now));
    }

    #[test]
    fn it_is_alone_only_when_it_stands_still_with_nothing_there() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        assert!(!m.alone(now));
        run(&mut m, &mut now, 900, &nothing());
        assert!(!m.alone(now), "whole, but something may come yet");
        run(&mut m, &mut now, 900, &nothing());
        assert!(m.alone(now));
        // The first look that finds something ends it, before the gauge does anything.
        now += FRAME;
        m.hear(&choices(), now);
        assert!(!m.alone(now) && m.step(now, None).fade == WHOLE);
        run(&mut m, &mut now, 900, &choices());
        assert!(!m.alone(now));
        run(&mut m, &mut now, 3000, &nothing());
        assert!(m.alone(now));
        // A race: not on the way up, but above it.
        let race = race_with(&[]);
        run(&mut m, &mut now, 300, &race);
        assert!(!m.alone(now));
        run(&mut m, &mut now, 3000, &race);
        assert!(m.alone(now) && m.way().lift > 0.1);
        // No answer for a while: who knows.
        for _ in 0..150 {
            now += FRAME;
            m.step(now, None);
        }
        assert!(!m.alone(now));
    }

    #[test]
    fn it_goes_above_a_message_the_mod_tells_of() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut m = Motion::new();
        let run = |m: &mut Motion, from: u64, to: u64, top: Option<f32>| {
            let mut way = Way::default();
            for n in (from..to).step_by(16) {
                way = m.step(ms(n), Some(blind_stand(top, 0.974, Held::Nothing)));
                if n % 48 == 0 {
                    m.hear(&nothing(), ms(n));
                }
            }
            way
        };
        assert_eq!(run(&mut m, 0, 1000, None).lift, RAISED);
        // A message of two lines (its upper edge as seen in the game): above it, whole all the way.
        let way = run(&mut m, 1000, 1100, Some(0.865));
        assert!(way.lift > RAISED && way.fade == 0.0, "{way:?}");
        let way = run(&mut m, 1100, 2000, Some(0.865));
        assert!((way.lift - (0.974 - 0.865 + ABOVE)).abs() < 1e-4 && way.fade == 0.0, "{way:?}");
        // It goes, and the next comes soon: the gauge stays. Then it goes for good.
        assert_eq!(run(&mut m, 2000, 3500, None).lift, way.lift);
        assert_eq!(run(&mut m, 3500, 4000, Some(0.865)).lift, way.lift);
        assert_eq!(run(&mut m, 4000, 7000, None), Way { fade: 0.0, all: 1.0, lift: RAISED });
        // A line of choices is lower than the gauge stands anyway; a car's card covers it.
        assert_eq!(blind_stand(Some(0.96), 0.974, Held::Nothing), Blind { lift: RAISED, covered: false, for_key: false });
        assert!(run(&mut m, 7000, 8000, Some(0.70)).gone());
        assert_eq!(run(&mut m, 8000, 9000, None).fade, 0.0);
    }

    /// Issue 14: it went altogether while the choices of what to say were looked at, and came back half faded.
    #[test]
    fn it_goes_above_the_choices_of_what_to_say_and_never_half_faded() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut m = Motion::new();
        let run = |m: &mut Motion, from: u64, to: u64, held: Held| {
            let mut ways = Vec::new();
            for n in (from..to).step_by(16) {
                ways.push(m.step(ms(n), Some(blind_stand(None, 0.974, held))));
            }
            ways
        };
        assert!(run(&mut m, 0, 1000, Held::Nothing).iter().all(|w| w.all == 1.0 && w.lift == RAISED), "it comes as a whole");
        let up = run(&mut m, 1000, 2000, Held::Talk);
        assert!(up.iter().all(|w| w.fade == 0.0), "it shows all the time");
        assert_eq!(up.last().map(|w| w.lift), Some(TALKS));
        // Four choices (at 1440p: 36 tall, 34 between them) have the room below it.
        assert!(bottom(TALKS) <= 1403.0 - 4.0 * 36.0 - 3.0 * 34.0);
        let down = run(&mut m, 2000, 2600, Held::Nothing);
        assert!(down.iter().all(|w| w.fade == 0.0) && down.last().is_some_and(|w| w.lift == RAISED), "down again when it is let go");
        // The vehicle's card covers it: it goes and comes as a whole, on the spot.
        let away = run(&mut m, 2600, 3200, Held::Card);
        assert!(away.last().is_some_and(|w| w.gone()));
        let back = run(&mut m, 3200, 4000, Held::Nothing);
        assert!(away.iter().chain(&back).all(|w| w.all == 1.0 && w.lift == RAISED));
        assert_eq!(back.last().map(|w| w.fade), Some(0.0));
        // Nothing of it for a while (out of the car): it comes as a whole then too.
        assert!(run(&mut m, 9000, 9400, Held::Nothing).iter().all(|w| w.all == 1.0));
    }

    /// What a look finds when the game draws `boxes` (left, top, right, bottom, at 1440p).
    fn look(boxes: &[[u32; 4]]) -> Seen {
        let [x, y, w, h] = GAUGE;
        let [left, top, right, bottom] = piece([3840, 2160], [2560, 1440], [x, y - ROOM, w, h + ROOM]).expect("on the plane");
        let (width, height) = (right - left, bottom - top);
        let pitch = (width as usize * 4).next_multiple_of(256);
        let mut bytes = vec![0u8; pitch * height as usize];
        let to = |v: u32, from: u32, most: u32| ((v * 3 / 2).saturating_sub(from)).min(most) as usize;
        for &[l, t, r, b] in boxes {
            for row in to(t, top, height)..to(b, top, height) {
                for col in to(l, left, width)..to(r, left, width) {
                    bytes[row * pitch + col * 4 + 3] = 200;
                }
            }
        }
        seen(&bytes, [width, height], pitch, DXGI_FORMAT_R8G8B8A8_UNORM, [h * 3 / 2, 2160])
    }

    fn nothing() -> Seen {
        look(&[])
    }

    /// Three rows of choices: a line of text (as if its letters' outlines touched) and a keycap.
    fn choices() -> Seen {
        look(&[
            [2290, 1230, 2455, 1258], [2470, 1226, 2506, 1262], [2290, 1300, 2455, 1328], [2470, 1296, 2506, 1332],
            [2290, 1369, 2455, 1397], [2470, 1365, 2506, 1401],
        ])
    }

    /// A car's card.
    fn card() -> Seen {
        look(&[[2100, 900, 2518, 1403]])
    }

    /// A call's card, measured in a picture of one (2026-12-20), its top at `top` (1293 once it is up).
    fn call(top: u32) -> Seen {
        look(&[[1990, top, 2514, 1399]])
    }

    /// A race, measured in a picture of one (2026-12-16): the lap and its plate, the place's plate,
    /// the time's digits.
    fn race_with(more: &[[u32; 4]]) -> Seen {
        let mut boxes = vec![[2314, 1158, 2374, 1196], [2404, 1149, 2519, 1203], [2314, 1225, 2519, 1311]];
        boxes.extend((0..9).map(|i| [2243 + 29 * i, 1338, 2243 + 29 * i + 25, 1395]));
        boxes.extend(more);
        look(&boxes)
    }

    /// Steps `m` for `ms` with a look answered every fifth frame; the way at the end.
    fn run(m: &mut Motion, now: &mut Instant, ms: u64, found: &Seen) -> Way {
        let mut way = m.way();
        for i in 0..ms / 10 {
            *now += FRAME;
            if i % 5 == 0 {
                m.hear(found, *now);
            }
            way = m.step(*now, None);
        }
        way
    }

    const WHOLE: f32 = 0.0;
    const FADED: f32 = 1.0;

    #[test]
    fn the_gauge_fades_for_choices_and_comes_back() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        assert_eq!(m.step(now, None).fade, FADED, "its left side first");
        assert_eq!(run(&mut m, &mut now, 600, &nothing()).fade, WHOLE);
        let way = run(&mut m, &mut now, 500, &choices());
        assert_eq!(way, Way { fade: FADED, all: 0.0, lift: 0.0 }, "faded while the choices show");
        assert!(!way.gone(), "and still there");
        assert_eq!(run(&mut m, &mut now, 400, &nothing()).fade, FADED, "still faded right after");
        assert_eq!(run(&mut m, &mut now, 900, &nothing()).fade, WHOLE, "and whole again");
    }

    #[test]
    fn it_goes_altogether_under_a_card() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        run(&mut m, &mut now, 600, &nothing());
        assert!(run(&mut m, &mut now, 900, &card()).gone());
        // The card gives way to choices: the left side comes up again.
        assert_eq!(run(&mut m, &mut now, 900, &choices()), Way { fade: FADED, all: 0.0, lift: 0.0 });
        assert_eq!(run(&mut m, &mut now, 1500, &nothing()).fade, WHOLE);
    }

    #[test]
    fn one_look_at_a_passing_marker_fades_nothing() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        run(&mut m, &mut now, 600, &nothing());
        now += FRAME;
        m.hear(&choices(), now);
        assert_eq!(m.step(now, None).fade, WHOLE);
        assert_eq!(run(&mut m, &mut now, 300, &nothing()).fade, WHOLE);
    }

    #[test]
    fn it_comes_up_faded_while_choices_show() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        assert_eq!(run(&mut m, &mut now, 2000, &choices()), Way { fade: FADED, all: 0.0, lift: 0.0 });
        // Hidden a while (out of the car), it comes up anew.
        now += Duration::from_secs(3);
        assert_eq!(m.step(now, None).fade, FADED);
        assert_eq!(run(&mut m, &mut now, 700, &nothing()).fade, WHOLE);
    }

    #[test]
    fn without_answers_it_shows() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        for _ in 0..300 {
            now += FRAME;
            m.step(now, None);
        }
        assert_eq!(m.way().fade, WHOLE);
    }

    #[test]
    fn only_what_is_drawn_counts() {
        let (w, h, pitch) = (90u32, 60u32, 512usize);
        let mut bytes = vec![0u8; pitch * h as usize];
        let found = |bytes: &[u8], format| seen(bytes, [w, h], pitch, format, [h, 2160]).over(0.0);
        assert_eq!(found(&bytes, DXGI_FORMAT_R8G8B8A8_UNORM), (0, 0.0));
        // Bytes past a row's texels are not the plane's.
        for row in bytes.chunks_exact_mut(pitch) {
            row[w as usize * 4..].fill(255);
        }
        assert_eq!(found(&bytes, DXGI_FORMAT_R8G8B8A8_UNORM), (0, 0.0));
        for row in bytes.chunks_exact_mut(pitch).skip(6).take(30) {
            for texel in row[..60 * 4].chunks_exact_mut(4) {
                texel[3] = 200;
            }
        }
        assert_eq!(found(&bytes, DXGI_FORMAT_R8G8B8A8_UNORM), (10 * 20, 0.5));
        assert!(found(&bytes, DXGI_FORMAT_R10G10B10A2_UNORM).0 >= ENOUGH);
    }

    /// The gauge's bottom line when lifted by `lift`, at 1440p.
    fn bottom(lift: f32) -> f32 {
        (GAUGE[1] + GAUGE[3]) as f32 - lift * 1440.0
    }

    #[test]
    fn a_race_lifts_the_gauge_and_choices_do_not() {
        for (what, seen) in [("nothing", nothing()), ("choices", choices()), ("a card", card())] {
            assert_eq!(seen.above(), 0.0, "{what}");
        }
        let race = race_with(&[]);
        let at = bottom(race.above());
        assert!((1133.0..=1141.0).contains(&at), "just above the lap (1149): {at}");
        assert_eq!(race.over(race.above()).0, 0, "nothing over it there");
        // Choices well above the race's lines are no part of them.
        let more = race_with(&[[2290, 1070, 2455, 1098], [2470, 1066, 2506, 1102]]);
        assert_eq!(more.above(), race.above());
        assert!(more.over(more.above()).0 >= ENOUGH, "and it fades for them up there");
    }

    #[test]
    fn it_stands_whole_above_a_race_and_comes_down_after() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        assert_eq!(run(&mut m, &mut now, 900, &nothing()), Way::default());
        let race = race_with(&[]);
        let up = race.above();
        let mut most = 0.0f32;
        for _ in 0..8 {
            most = most.max(run(&mut m, &mut now, 100, &race).fade);
        }
        assert_eq!(most, WHOLE, "it does not fade on its way");
        assert_eq!(run(&mut m, &mut now, 500, &race), Way { fade: WHOLE, all: 0.0, lift: up });
        // The race's lines gone for a second: it stays up there.
        assert_eq!(run(&mut m, &mut now, 1000, &nothing()).lift, up);
        assert_eq!(run(&mut m, &mut now, 300, &race).lift, up);
        assert_eq!(run(&mut m, &mut now, 3000, &nothing()), Way::default(), "down again after the race");
    }

    #[test]
    fn a_call_lifts_the_gauge_just_above_its_card() {
        let seen = call(1293);
        let at = bottom(seen.above());
        assert!((1277.0..=1285.0).contains(&at), "just above the card (1293): {at}");
        assert_eq!(seen.over(seen.above()).0, 0, "nothing over it there");
        // As wide, but up over most of the gauge: that one covers it.
        assert_eq!(call(1180).above(), 0.0);
        // A long line of text is no card, with its gaps between the words.
        let words = look(&[[2150, 1369, 2240, 1397], [2248, 1369, 2330, 1397], [2338, 1369, 2455, 1397], [2470, 1365, 2506, 1401]]);
        assert_eq!(words.above(), 0.0);
        assert!(words.over(0.0).0 >= ENOUGH);
    }

    #[test]
    fn it_slides_up_for_a_call_without_fading_and_down_after() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        assert_eq!(run(&mut m, &mut now, 900, &nothing()), Way::default());
        // The card comes up over a quarter of a second, then stands for a while.
        let mut most = 0.0f32;
        for top in [1380, 1350, 1325, 1305, 1296] {
            most = most.max(run(&mut m, &mut now, 50, &call(top)).fade);
        }
        let card = call(1293);
        for _ in 0..8 {
            most = most.max(run(&mut m, &mut now, 100, &card).fade);
        }
        assert_eq!(most, WHOLE, "it does not fade on its way");
        let way = run(&mut m, &mut now, 3000, &card);
        assert!((way.lift - card.above()).abs() <= SAME_LIFT, "{way:?}");
        assert_eq!((way.fade, way.all), (WHOLE, 0.0));
        assert_eq!(run(&mut m, &mut now, 3500, &nothing()), Way::default(), "down again after the call");
    }

    #[test]
    fn a_card_that_grows_over_the_gauge_still_covers_it() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        run(&mut m, &mut now, 900, &nothing());
        for top in [1380, 1300, 1220, 1140, 1060, 980] {
            run(&mut m, &mut now, 50, &call(top));
        }
        let way = run(&mut m, &mut now, 900, &card());
        assert!(way.gone() && way.lift == 0.0, "{way:?}");
    }

    #[test]
    fn it_comes_up_above_a_race_at_once() {
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        let race = race_with(&[]);
        assert_eq!(run(&mut m, &mut now, 60, &race).lift, race.above(), "no way to go: it was hidden");
        assert_eq!(run(&mut m, &mut now, 900, &race).fade, WHOLE);
    }

    /// The corner at 1440p as the copies read it (300 x 640, the gauge's 340 lines at the bottom):
    /// `marks` rows of it (from, to) marked so across all of it, and each row as light as `shade`
    /// says.
    fn rows_of(marks: &[(usize, usize, u8)], shade: impl Fn(usize) -> f32) -> Seen {
        let (w, h) = (300usize, 640usize);
        let mut mask = vec![0u8; w * h];
        for &(from, to, m) in marks {
            mask[from * w..to * w].fill(m);
        }
        let shades: Vec<f32> = (0..h).step_by(2).map(shade).collect();
        seen_mask(&mask, [w as u32, h as u32], stride_for(1440), [340, 1440], &shades)
    }

    #[test]
    fn a_see_through_card_is_told_by_what_is_drawn_on_it_faintly() {
        // A call's card at 1297 to 1400 (rows 534 to 637 of the corner), as measured 2026-12-21:
        // its upper part over the light pavement drawn, its lower part over the shade only faintly.
        let card = rows_of(&[(534, 580, DRAWN), (580, 637, FAINT)], |_| 0.4);
        let at = bottom(card.above());
        assert!((1277.0..=1285.0).contains(&at), "just above the card (1293): {at}");
        // As grey as the road behind it all over: still a card.
        let grey = rows_of(&[(534, 637, FAINT)], |_| 0.4);
        assert!((grey.above() - card.above()).abs() <= SAME_LIFT, "{} {}", grey.above(), card.above());
        // Drawn only faintly is no reason to fade.
        assert_eq!(grey.over(0.0).0, 0);
        // A faint line from the left with its gaps is no card.
        let mut mask = vec![0u8; 300 * 640];
        for row in 600..630 {
            for col in (0..300).filter(|c| c % 40 < 30) {
                mask[row * 300 + col] = FAINT;
            }
        }
        assert_eq!(seen_mask(&mask, [300, 640], 2, [340, 1440], &[]).above(), 0.0);
    }

    #[test]
    fn a_race_stays_a_race_with_its_digits_shadows_faintly_between_them() {
        // The race of `race_with`, on the corner (300 x 640 from 2217, 763), and the time's row
        // faintly drawn on from its first digit to its last.
        let (w, h) = (300usize, 640usize);
        let mut mask = vec![0u8; w * h];
        let mut put = |[l, t, r, b]: [usize; 4], m: u8| {
            for row in t..b {
                mask[row * w + l..row * w + r.min(w)].fill(m);
            }
        };
        put([26, 575, 284, 632], FAINT);
        for [l, t, r, b] in [[97, 395, 157, 433], [187, 386, 300, 440], [97, 462, 300, 548]] {
            put([l, t, r, b], DRAWN);
        }
        for i in 0..9 {
            put([26 + 29 * i, 575, 51 + 29 * i, 632], DRAWN);
        }
        let seen = seen_mask(&mask, [w as u32, h as u32], 2, [340, 1440], &[]);
        let race = race_with(&[]);
        assert!(race.above() > 0.1);
        assert!((seen.above() - race.above()).abs() <= SAME_LIFT, "{} {}", seen.above(), race.above());
    }

    #[test]
    fn it_stays_above_what_it_no_longer_sees_until_the_picture_there_changes() {
        // The idle camera's black bars, over a picture black there too: the bar is seen while the
        // gauge is under it, and not once the gauge stands above it.
        let scene = |_| 0.5;
        let barred = |r: usize| if r >= 597 { 0.0 } else { 0.5 };
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        assert_eq!(run(&mut m, &mut now, 900, &rows_of(&[], scene)), Way::default());
        let over_gauge = rows_of(&[(597, 640, DRAWN)], barred);
        let way = run(&mut m, &mut now, 1500, &over_gauge);
        assert!((way.lift - over_gauge.above()).abs() <= SAME_LIFT && way.lift > 0.03, "{way:?}");
        let unseen = rows_of(&[], barred);
        let way = run(&mut m, &mut now, 10_000, &unseen);
        assert!((way.lift - over_gauge.above()).abs() <= SAME_LIFT, "it stays up while the bar may be there: {way:?}");
        assert_eq!((way.fade, way.all), (WHOLE, 0.0));
        // The bars go, and the picture shows there: down.
        assert_eq!(run(&mut m, &mut now, 3500, &rows_of(&[], scene)), Way::default());
    }

    #[test]
    fn it_goes_down_when_a_card_goes_even_where_it_is_not_seen() {
        // A call's card seen whole, then gone over a lighter picture: the rows it lay in are lighter.
        let card = rows_of(&[(534, 637, DRAWN)], |r| if r >= 534 { 0.35 } else { 0.6 });
        let (mut m, mut now) = (Motion::new(), Instant::now());
        m.step(now, None);
        run(&mut m, &mut now, 900, &rows_of(&[], |_| 0.6));
        assert!(run(&mut m, &mut now, 1500, &card).lift > 0.07);
        assert_eq!(run(&mut m, &mut now, 3500, &rows_of(&[], |_| 0.6)), Way::default());
    }
}

