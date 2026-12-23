//! What the game's own HUD shows in the speedometer's corner, asked of its movies (2026-12-23).
//!
//! On an output of 2160 lines and more the port shows the game's picture with its interface in it
//! already, and the host cannot tell the two apart. A message on the phone, or a race's place, then lay
//! half under the speedometer. The HUD's movies know what they draw where: ActionScript's
//! `hitTestPoint` tells for a point. It takes some 70 us in the game's thread, so one point is asked
//! about ten times a second, on the line the speedometer's bottom stands on there, only while the host
//! asks; more of them only while something is met. (A line of choices is too thin and too short to be
//! met for sure.)

use zrox::{Game, GameMovie, MovieArg, MovieValue};

/// Between two readings.
const EVERY_MS: u64 = 100;
/// Two points next to each other, in parts of the width: a message, a call's card and a race's place are
/// wide enough for both. (The HUD has empty fields right of them that are always hit.)
const ACROSS: [f32; 2] = [0.915, 0.93];
/// The line asked about, in parts of the height: just under where the raised speedometer's bottom is.
const LINE: f32 = 0.882;
/// From there up in steps of so much, as far as this, over gaps of one step.
const STEP: f32 = 0.01;
const HIGHEST: f32 = 0.66;
/// What is met is measured at so many readings in a row (it slides in), then at every so many.
const MEASURED: u32 = 5;
const AGAIN: u32 = 10;

#[derive(Default)]
pub struct State {
    next: u64,
    /// The HUD's movies met, and the size of their stage.
    stages: alloc::vec::Vec<(usize, [f32; 2])>,
    told: Option<f32>,
    /// Readings in a row that met something.
    met: u32,
}

/// The upper edge of what is met on [`LINE`] (0 the output's top, 1 its bottom); `known` if it is not to
/// be measured.
fn top(hit: &mut impl FnMut(f32, f32) -> bool, known: Option<f32>) -> Option<f32> {
    if !ACROSS.iter().all(|&x| hit(x, LINE)) {
        return None;
    }
    if known.is_some() {
        return known;
    }
    let (mut top, mut gap) = (LINE, 0);
    for i in 1..=((LINE - HIGHEST) / STEP) as usize {
        let y = LINE - STEP * i as f32;
        if ACROSS.iter().any(|&x| hit(x, y)) {
            (top, gap) = (y, 0);
        } else {
            gap += 1;
            if gap > 1 {
                break;
            }
        }
    }
    // It ends somewhere in the step above.
    Some(top - STEP)
}

fn number(v: zrox::Result<MovieValue>) -> f32 {
    match v {
        Ok(MovieValue::Num(n)) => n as f32,
        Ok(MovieValue::Int(n)) => n as f32,
        Ok(MovieValue::UInt(n)) => n as f32,
        _ => 0.0,
    }
}

fn stage(g: &Game<'_>, s: &mut State, m: &GameMovie) -> [f32; 2] {
    if let Some((_, size)) = s.stages.iter().find(|(c, _)| *c == m.component) {
        return *size;
    }
    let size = ["root.stage.stageWidth", "root.stage.stageHeight"].map(|p| number(g.game_movie_get(m, p)));
    if size[0] > 0.0 && size[1] > 0.0 {
        s.stages.push((m.component, size));
    }
    size
}

/// One reading, when it is time for one.
pub fn step(g: &Game<'_>, s: &mut State) {
    let now = g.now_ms();
    if now < s.next {
        return;
    }
    s.next = now + EVERY_MS;
    let measured = s.met < MEASURED || s.met % AGAIN == 0;
    let known = s.told.filter(|_| !measured);
    let found = zrox::speedo::corner_asked().filter(|left| *left < ACROSS[0]).and_then(|_| {
        let mut highest: Option<f32> = None;
        for m in g.game_movies().iter().filter(|m| m.name == "hud") {
            let [w, h] = stage(g, s, m);
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let mut hit = |x: f32, y: f32| {
                let at = [MovieArg::Num((x * w).into()), MovieArg::Num((y * h).into()), MovieArg::Bool(true)];
                matches!(g.game_movie_call(m, "root.hitTestPoint", &at, None), Ok(MovieValue::Bool(true)))
            };
            if let Some(y) = top(&mut hit, known) {
                highest = Some(highest.map_or(y, |t| t.min(y)));
            }
        }
        highest
    });
    if found.is_some() != s.told.is_some() {
        match found {
            Some(y) => zrox::log!("speedometer: the game shows something in its corner, from {:.3} of the height down", y),
            None => zrox::log!("speedometer: its corner is free again"),
        }
    }
    s.met = if found.is_some() { s.met + 1 } else { 0 };
    s.told = found;
    zrox::speedo::corner(found);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(boxes: &[[f32; 4]]) -> (Option<f32>, usize) {
        let mut asked = 0;
        let y = top(&mut |x, y| {
            asked += 1;
            boxes.iter().any(|b| x >= b[0] && y >= b[1] && x < b[2] && y < b[3])
        }, None);
        (y, asked)
    }

    #[test]
    fn a_message_is_found_with_its_upper_edge() {
        // Messages of two, three and four lines, as in the game at 4K.
        for upper in [0.872, 0.845, 0.818] {
            let (y, asked) = found(&[[0.86, upper, 0.985, 0.974]]);
            let y = y.expect("found");
            assert!(y <= upper && upper - y <= STEP + 0.001, "{upper}: {y}");
            assert!(asked <= 20, "{asked}");
        }
        // A race's lap stands a little above its place.
        assert!(found(&[[0.905, 0.80, 0.985, 0.90], [0.905, 0.775, 0.985, 0.79]]).0.is_some_and(|y| y <= 0.775));
        // Known already: only whether it is there still.
        let mut asked = 0;
        assert_eq!(top(&mut |_, _| { asked += 1; true }, Some(0.85)), Some(0.85));
        assert_eq!(asked, 2);
        // A car's card.
        assert!(found(&[[0.70, 0.69, 0.985, 0.974]]).0.is_some_and(|y| (y - 0.69).abs() <= STEP + 0.001));
    }

    #[test]
    fn an_empty_corner_takes_one_question() {
        // The HUD's empty fields, hit all the time in the game, and a message of one line, which is
        // lower than the speedometer stands.
        for boxes in [&[][..], &[[0.94, 0.84, 0.98, 0.88], [0.91, 0.96, 0.92, 0.98]], &[[0.86, 0.90, 0.985, 0.974]]] {
            assert_eq!(found(boxes), (None, 1));
        }
    }
}
