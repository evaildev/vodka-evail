//! The speedometer's reading. As often as the game lets it: what the player sits in (its kind from
//! the vehicle roster, vehicle_kinds.rs, its name from the game, its top speed from
//! GET_VEHICLE_ESTIMATED_MAX_SPEED) and what it does (speed, gear and revs, height above the
//! ground, climb, heading, reversing), for the host to draw a gauge of that kind. On foot, in
//! cutscenes and (Hide in first person) in first person: hidden.
use alloc::string::String;
use alloc::vec::Vec;

use zrox::speedo::{self, Kind, Reading};
use zrox::{Flow, Game, ScriptHandle};

use crate::{natives, vehicle_kinds};

/// Helicopters by model name (the roster files them under aircraft, emergency or military).
const HELICOPTERS: [&str; 22] = [
    "buzzard", "maverick", "policemaverick", "supervolito", "swift", "volatus", "seasparrow", "valkyrie", "cargobob",
    "300h", "015a", "020", "akula", "annihilator", "savage", "hunter", "frogger", "havok", "sparrow", "skylift",
    "conada", "polmav",
];
/// Planes by model name (the rest of the aircraft are planes too; these are the military ones).
const PLANES: [&str; 6] = ["lazer", "titan", "volatol", "hydra", "besra", "jet"];
const JET_SKIS: [&str; 1] = ["seashark"];

/// The kind for a class of the game's list. The numbers are GTA V's (seen on 100 vehicles, 2026-12-23):
/// before, half of the game's vehicles had no kind and were drawn pale, as "CAR" (issue 13). `None` for
/// trains and the newer ones (29 has the G 63, a pickup and an old Rebel: the roster's kind, else off-road).
fn of_class(class: i32) -> Option<Kind> {
    Some(match class {
        0 => Kind::CityCar,
        // Sedans, coupes.
        1 | 3 => Kind::Car,
        2 => Kind::Suv,
        4 => Kind::MuscleCar,
        // Sports classics, sports cars, open wheels.
        5 | 6 | 22 => Kind::RaceCar,
        7 => Kind::SuperCar,
        8 => Kind::Motorcycle,
        9 => Kind::OffRoad,
        // Industrial, utility, vans, service, commercial.
        10 | 11 | 12 | 17 | 20 => Kind::Truck,
        13 => Kind::Bicycle,
        14 => Kind::Boat,
        15 => Kind::Helicopter,
        16 => Kind::Plane,
        18 => Kind::Emergency,
        19 => Kind::Military,
        _ => return None,
    })
}

/// What the timer keeps between readings.
#[derive(Default)]
pub struct State {
    kinds: Vec<(u64, usize)>,
    names: Vec<(u64, String)>,
    helicopters: Vec<u64>,
    planes: Vec<u64>,
    jet_skis: Vec<u64>,
    /// The vehicle model of the last reading, its kind, name and top speed.
    model: u64,
    /// Which vehicle that was (its slot among the game's): another of the same model may be tuned.
    vehicle: u32,
    kind: Option<Kind>,
    name: String,
    top: f32,
    /// How long a "plane" has hung in the air nearly still (then it is a helicopter).
    hovering_ms: u32,
    /// The lowest this model was above the ground (m): a big plane stands higher than a small one flies.
    lowest: Option<f32>,
    /// When the last reading was taken (ms; the timer runs as often as the game lets it).
    last_ms: u64,
    /// A cutscene played at the last reading.
    cutscene: bool,
    /// The gauge was hidden for first person at the last reading.
    first_person: bool,
    /// The highest redline read in this vehicle (rpm, 0 none yet): the dial is scaled to it, so the
    /// scale stays put while driving (issue 9).
    redline: f32,
    /// The meters' first reading in this vehicle was written to the log.
    metered: bool,
}

impl State {
    fn learn(&mut self, g: &Game<'_>) {
        if self.kinds.is_empty() {
            self.kinds = vehicle_kinds::table();
            let keys = |names: &[&str]| names.iter().map(|n| vehicle_kinds::model_key(n)).collect::<Vec<u64>>();
            self.helicopters = keys(&HELICOPTERS);
            self.planes = keys(&PLANES);
            self.jet_skis = keys(&JET_SKIS);
        }
        if self.names.is_empty() {
            self.names = g
                .vehicle_models()
                .into_iter()
                .map(|m| (m.model.hash(), if m.name.is_empty() { m.label() } else { m.name }))
                .collect();
            self.names.sort_unstable_by_key(|e| e.0);
        }
    }

    /// The model's kind: by the class the game's own list gives it, else by the roster's.
    fn kind_of(&self, model: u64, class: Option<i32>) -> Kind {
        if self.jet_skis.contains(&model) {
            return Kind::JetSki;
        }
        if let Some(kind) = class.and_then(of_class) {
            return kind;
        }
        if self.helicopters.contains(&model) {
            return Kind::Helicopter;
        }
        if self.planes.contains(&model) {
            return Kind::Plane;
        }
        let cat = match self.kinds.binary_search_by_key(&model, |e| e.0) {
            Ok(i) => self.kinds[i].1,
            Err(_) => vehicle_kinds::NOT_SORTED,
        };
        match vehicle_kinds::CATEGORIES[cat] {
            "Super cars" => Kind::SuperCar,
            "Race cars" => Kind::RaceCar,
            "Muscle cars" => Kind::MuscleCar,
            "SUVs" => Kind::Suv,
            "Off-road" => Kind::OffRoad,
            "City cars" => Kind::CityCar,
            "Motorcycles" => Kind::Motorcycle,
            "Bicycles" => Kind::Bicycle,
            "Trucks, vans & utility" => Kind::Truck,
            "Emergency" => Kind::Emergency,
            "Military" => Kind::Military,
            "Boats" => Kind::Boat,
            "Aircraft" => Kind::Plane,
            // Pickups and the like, in the game's newest class.
            _ if class == Some(29) => Kind::OffRoad,
            _ => Kind::Car,
        }
    }

    /// Looks up what the vehicle is, when it is another than last time.
    fn identify(&mut self, g: &Game<'_>, model: u64, vehicle: u32, handle: ScriptHandle) {
        if self.kind.is_some() && model == self.model && vehicle == self.vehicle {
            return;
        }
        self.learn(g);
        if model != self.model {
            self.lowest = None;
        }
        self.model = model;
        self.vehicle = vehicle;
        self.kind = Some(self.kind_of(model, natives::vehicle_class(g, handle)));
        self.name = match self.names.binary_search_by_key(&model, |e| e.0) {
            Ok(i) => self.names[i].1.clone(),
            Err(_) => String::new(),
        };
        self.top = natives::vehicle_top_speed(g, handle).unwrap_or(0.0);
        self.hovering_ms = 0;
        self.redline = 0.0;
        self.metered = false;
        zrox::log!("speedometer: {:?} \"{}\" top {:.0} km/h", self.kind, self.name, self.top * 3.6);
    }

    /// What the dashboard's small meters show.
    fn meters(&mut self, g: &Game<'_>, v: &zrox::Vehicle<'_>, handle: ScriptHandle) -> speedo::Meters {
        let stores = v.stores().unwrap_or_default();
        let part = |s: Option<(f32, f32)>| s.map(|(capacity, level)| level / capacity);
        let engine = natives::engine_health(g, handle);
        if !self.metered {
            self.metered = true;
            zrox::log!("speedometer: petrol {:?}, engine {engine:?}, nitrous {:?}", stores.fuel, stores.nitrous);
        }
        speedo::Meters { fuel: part(stores.fuel), engine, nitrous: part(stores.nitrous), boosting: stores.boosting }
    }

    /// Where the player is, how they face and how fast they go, in a vehicle that uses the roads.
    pub fn on_the_road(&mut self, g: &Game<'_>) -> Option<crate::route::Drive> {
        let me = g.player().ok()?;
        let v = me.vehicle().ok()??;
        self.identify(g, v.model().ok()?.hash(), v.slot(), v.handle().ok()?);
        if matches!(self.kind, Some(Kind::Boat | Kind::JetSki | Kind::Helicopter | Kind::Plane)) {
            return None;
        }
        let me = v.position().ok()?;
        // The camera that follows the player, unless it is somewhere else for a moment.
        let camera = g.gameplay_camera().position;
        let eye = if camera.is_finite() && camera.distance(me) < 30.0 { camera } else { me };
        Some(crate::route::Drive { me, facing: v.heading().ok()?, speed: v.velocity().ok()?.length(), eye })
    }
}

/// What [`step`] shows.
pub struct Show {
    pub on: bool,
    /// The vehicle's keys above the gauge.
    pub keys: bool,
    pub mph: bool,
    /// The style has lamps for the vehicle's functions.
    pub lamps: bool,
    /// The style has meters for the petrol, the engine and the nitrous.
    pub meters: bool,
    /// Not in first person, where the car has a dashboard of its own.
    pub hide_in_first_person: bool,
}

/// One reading: the gauge for the vehicle the player is in, or hidden.
pub fn step(g: &Game<'_>, s: &mut State, show: &Show) -> zrox::Result<Flow> {
    let Show { on, keys, mph, lamps, meters, hide_in_first_person } = *show;
    let now = g.now_ms();
    let dt = if s.last_ms == 0 { 100 } else { now.saturating_sub(s.last_ms).min(1000) as u32 };
    s.last_ms = now;
    let cutscene = g.cutscene_showing();
    if cutscene != s.cutscene {
        s.cutscene = cutscene;
        zrox::log!("speedometer: {}", if cutscene { "a cutscene plays, hidden" } else { "the cutscene is over" });
    }
    // Not on a black screen (into the game, back on the road), nor over the game's full map.
    let me = if on && !cutscene && !natives::faded_out(g) && !g.full_map_shown() { g.player().ok() } else { None };
    let vehicle = me.as_ref().and_then(|me| me.vehicle().ok().flatten());
    let first_person = hide_in_first_person && vehicle.is_some() && natives::first_person(g);
    if first_person != s.first_person {
        s.first_person = first_person;
        zrox::log!("speedometer: {}", if first_person { "first person, hidden" } else { "no longer hidden for first person" });
    }
    let vehicle = vehicle.filter(|_| !first_person);
    let Some(v) = vehicle else {
        speedo::show(None);
        s.hovering_ms = 0;
        return Ok(Flow::Continue);
    };
    let model = v.model()?.hash();
    let handle = v.handle()?;
    s.identify(g, model, v.slot(), handle);
    let mut kind = s.kind.unwrap_or(Kind::Car);
    let velocity = v.velocity()?;
    let speed = velocity.length();
    let flying = matches!(kind, Kind::Helicopter | Kind::Plane);
    let height = if flying { natives::height_above_ground(g, handle).unwrap_or(f32::NAN) } else { f32::NAN };
    if height.is_finite() {
        s.lowest = Some(s.lowest.map_or(height, |l| l.min(height)));
    }
    // A plane can't hang still in the air: one that does is a helicopter the name list missed.
    // (In the air is well above where it was lowest: a big plane's middle is over 4 m up on the ground.)
    if kind == Kind::Plane && height > 4.0 && s.lowest.is_some_and(|l| height > l + 3.0) && speed < 6.0 {
        s.hovering_ms += dt;
        if s.hovering_ms >= 1500 {
            kind = Kind::Helicopter;
            s.kind = Some(kind);
            s.helicopters.push(model);
            zrox::log!("speedometer: \"{}\" hovers, so it is a helicopter", s.name);
        }
    } else {
        s.hovering_ms = 0;
    }
    let forward = v.basis()?[1];
    let mut flags = 0;
    if v.is_engine_on().unwrap_or(false) {
        flags |= speedo::ENGINE_ON;
    }
    if height > 2.0 {
        flags |= speedo::IN_AIR;
    }
    if keys {
        flags |= speedo::KEY_HINTS;
    }
    if mph {
        flags |= speedo::MPH;
    }
    if velocity.dot(forward) < -0.5 {
        flags |= speedo::REVERSING;
    }
    // Heading in radians, 0 north and counter-clockwise; the compass turns the other way.
    let mut heading = 360.0 - v.heading()?.to_degrees();
    while heading < 0.0 {
        heading += 360.0;
    }
    while heading >= 360.0 {
        heading -= 360.0;
    }
    let drivetrain = v.drivetrain();
    // The scale must not move while driving (issue 9): the highest redline read in this vehicle.
    let redline = drivetrain.map_or(0.0, |(_, _, redline)| redline);
    if redline > s.redline {
        s.redline = redline;
        let shift = v.shift_rpm().unwrap_or(f32::NAN);
        zrox::log!("speedometer: redline {:.0} rpm (the gearbox shifts at {:.0} now)", redline, shift);
    }
    let motor = !flying && !matches!(kind, Kind::Bicycle | Kind::Boat | Kind::JetSki);
    speedo::meters(if meters && motor { s.meters(g, &v, handle) } else { speedo::Meters::default() });
    let r = Reading {
        speed,
        kind,
        top: s.top,
        height,
        altitude: v.position()?.z,
        climb: velocity.z,
        heading,
        // The game's gear 0 is reverse (the gauge's -1); bicycles, boats and aircraft have none, and with
        // a single one, as in most electric cars, there is no number to show (issue 13): D.
        gear: match drivetrain {
            Some((0, _, _)) => -1,
            Some((gear, _, _)) if v.forward_gears() != Some(1) => gear,
            _ => i32::MIN,
        },
        rpm: drivetrain.map_or(-1.0, |(_, rpm, _)| rpm),
        redline: if drivetrain.is_some() { s.redline } else { 0.0 },
        flags,
        // The key panel shows them, and the styles' lamps.
        functions: if keys || lamps { crate::functions::state(g, &v) } else { 0 },
        name: &s.name,
    };
    // The horizon of the dashboard and the head-up display.
    let turned = if flying { v.rotation().ok() } else { None };
    speedo::attitude(turned.map_or(f32::NAN, |t| t.pitch.to_degrees()), turned.map_or(f32::NAN, |t| t.roll.to_degrees()));
    speedo::show(Some(&r));
    Ok(Flow::Continue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vehicle_kinds::model_key;

    /// Issue 13: the game's class decides, the roster only where it gives none.
    #[test]
    fn kinds() {
        let keys = |names: &[&str]| names.iter().map(|n| model_key(n)).collect::<Vec<u64>>();
        let s = State { kinds: vehicle_kinds::table(), helicopters: keys(&HELICOPTERS), planes: keys(&PLANES), jet_skis: keys(&JET_SKIS), ..State::default() };
        let unknown = model_key("a model no list has");
        for (class, kind) in [(0, Kind::CityCar), (1, Kind::Car), (6, Kind::RaceCar), (7, Kind::SuperCar), (8, Kind::Motorcycle), (18, Kind::Emergency), (29, Kind::OffRoad), (21, Kind::Car)] {
            assert_eq!(s.kind_of(unknown, Some(class)), kind, "class {class}");
        }
        assert_eq!(s.kind_of(model_key("dubsta"), Some(29)), Kind::Suv);
        assert_eq!(s.kind_of(model_key("seashark"), Some(14)), Kind::JetSki);
        // A build without the command: as before.
        assert_eq!(s.kind_of(model_key("dubsta"), None), Kind::Suv);
        assert_eq!(s.kind_of(model_key("buzzard"), None), Kind::Helicopter);
        assert_eq!(s.kind_of(unknown, None), Kind::Car);
    }
}
