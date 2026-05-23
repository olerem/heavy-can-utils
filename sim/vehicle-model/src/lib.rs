#![no_std]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared vehicle *kinematics model* for the simulator daemons.
//!
//! This is the cross-CF coherence layer. Road speed is produced in exactly one
//! place, and everything that depends on vehicle motion reads it:
//!
//! - `ccvsd` broadcasts the road speed (CCVS1) and its brake/clutch discretes,
//! - `vdhrd` broadcasts the odometer - the time integral of that same speed,
//! - `etc2d` derives its gear from that same speed (via [`trans_model`]), and `eecd` derives engine
//!   rpm from it too, so tach, speedo, gear and odometer all move together.
//!
//! The motion is a scripted **drive profile** - an ordered list of segments that
//! plays out one working day: pull away into town, stop at the fuel station, run
//! out to a field on the highway (retarding down a hill), reverse to an
//! implement, creep through field work, then drive home. The whole profile
//! repeats. [`VehicleModel::state`] is a pure function of elapsed time
//! (deterministic, `no_std`), so separate processes on different CFs compute the
//! same speed and distance from the same wall-clock elapsed and stay coherent
//! without any shared memory. The odometer accumulates across repeats (one
//! profile pass = one "day"), so total distance is monotonic even though the
//! speed profile loops. Swapping the scripted profile for real telemetry keeps
//! every consumer coherent for free.

use core::time::Duration;

/// Top speed of the highway leg, km/h - the European HGV limit a TGX holds in
/// 12th gear.
pub const TOP_SPEED_KMH: f64 = 87.0;
/// Odometer reading at start-up, km (seeded from the real MAN cluster capture).
pub const ODOMETER_START_KM: f64 = 79_619.0;

/// Parked lead-in at the start of the profile, seconds. The cold-start scenario
/// keeps the vehicle clock inside this window until the truck is ready to launch
/// (air built), so the truck stays put through key-on/preheat/crank/air-build.
pub const LAUNCH_PARK_S: f64 = 3.0;

/// What a drive-profile segment represents. The coarse [`MotionPhase`] the
/// consumers switch on is derived from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegKind {
    /// Standstill, parking brake set.
    Park,
    /// Speeding up (ramp from the previous speed to `end_kmh`).
    Accel,
    /// Holding `end_kmh`.
    Cruise,
    /// Slowing down (ramp to `end_kmh`).
    Brake,
    /// Backing up at `end_kmh` (magnitude; direction is rearward).
    Reverse,
    /// Stationary/creeping field work at `end_kmh`.
    Work,
}

/// One leg of the drive profile: what it is, the speed it ends at (km/h), and how
/// long it lasts (seconds). Ramp legs (`Accel`/`Brake`) interpolate linearly from
/// the previous leg's end speed; the others hold `end_kmh`.
#[derive(Debug, Clone, Copy)]
struct Segment {
    kind: SegKind,
    end_kmh: f64,
    secs: f64,
}

const fn seg(kind: SegKind, end_kmh: f64, secs: f64) -> Segment {
    Segment {
        kind,
        end_kmh,
        secs,
    }
}

/// The scripted working-day drive profile. One pass is one "day"; it repeats.
/// Durations are compressed so the whole day plays in a few minutes.
const DAY: [Segment; 17] = [
    // Morning: parked while the cold-start scenario brings the truck to life.
    seg(SegKind::Park, 0.0, LAUNCH_PARK_S),
    // Into town and over to the fuel station.
    seg(SegKind::Accel, 45.0, 12.0),
    seg(SegKind::Cruise, 45.0, 10.0),
    seg(SegKind::Brake, 0.0, 6.0),
    // Refuel stop (engine off; the scenario overlays the fuel fill here).
    seg(SegKind::Park, 0.0, 14.0),
    // Highway out to the field: climb every gear to top speed, then cruise.
    seg(SegKind::Accel, TOP_SPEED_KMH, 30.0),
    seg(SegKind::Cruise, TOP_SPEED_KMH, 16.0),
    // Down a long grade on the retarder, then a lower cruise.
    seg(SegKind::Brake, 55.0, 8.0),
    seg(SegKind::Cruise, 55.0, 6.0),
    // Arrive at the field and stop.
    seg(SegKind::Brake, 0.0, 8.0),
    // Reverse to line up the implement, then stop to hitch/engage.
    seg(SegKind::Reverse, 8.0, 8.0),
    seg(SegKind::Park, 0.0, 3.0),
    // Field work: creep with the PTO and hitch engaged.
    seg(SegKind::Work, 6.0, 30.0),
    // Finish: stop to raise the hitch and disengage.
    seg(SegKind::Park, 0.0, 4.0),
    // Drive home.
    seg(SegKind::Accel, 80.0, 24.0),
    seg(SegKind::Cruise, 80.0, 10.0),
    seg(SegKind::Brake, 0.0, 12.0),
];

/// The full drive-cycle ("day") period, seconds.
pub const CYCLE_S: f64 = day_seconds();

const fn day_seconds() -> f64 {
    seg_start(DAY.len())
}

/// Day-local start time (seconds into the profile) of segment `idx`.
const fn seg_start(idx: usize) -> f64 {
    let mut total = 0.0;
    let mut i = 0;
    while i < idx {
        total += DAY[i].secs;
        i += 1;
    }
    total
}

// Day-local windows the scenario overlays engine/fuel/work/fault onto. These are
// the boundary times of the semantically-named segments above (indices into
// `DAY`), so retuning a duration moves the overlay with it.
/// The refuel stop (engine off, tank fills): segment 4.
pub const REFUEL_START_S: f64 = seg_start(4);
pub const REFUEL_END_S: f64 = seg_start(5);
/// The downhill grade taken on the retarder (not the service brake): segment 7.
pub const DOWNHILL_START_S: f64 = seg_start(7);
pub const DOWNHILL_END_S: f64 = seg_start(8);
/// The whole field visit (reverse -> setup -> work -> finish): segments 10..14.
pub const FIELD_VISIT_START_S: f64 = seg_start(10);
pub const FIELD_VISIT_END_S: f64 = seg_start(14);
/// The field-work creep itself (PTO loaded, hitch down): segment 12.
pub const FIELD_WORK_START_S: f64 = seg_start(12);
pub const FIELD_WORK_END_S: f64 = seg_start(13);

/// Day-local time (seconds into the current profile pass) for a vehicle clock.
pub fn day_local_s(vehicle_local: Duration) -> f64 {
    vehicle_local.as_secs_f64() % CYCLE_S
}

/// Coarse motion phase of the drive profile. Consumers switch on this for the
/// CCVS1 brake/clutch discretes, the engine torque view, and the cab lamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPhase {
    /// Standstill, parking brake set.
    Parked,
    /// Accelerating from a lower speed.
    Accelerating,
    /// Holding a steady speed.
    Cruising,
    /// Slowing down.
    Braking,
    /// Backing up.
    Reversing,
    /// Stationary/creeping field work.
    Working,
}

impl MotionPhase {
    /// A short label for logging.
    pub fn label(self) -> &'static str {
        match self {
            MotionPhase::Parked => "parked",
            MotionPhase::Accelerating => "accelerating",
            MotionPhase::Cruising => "cruising",
            MotionPhase::Braking => "braking",
            MotionPhase::Reversing => "reversing",
            MotionPhase::Working => "field-work",
        }
    }

    fn from_kind(kind: SegKind) -> Self {
        match kind {
            SegKind::Park => MotionPhase::Parked,
            SegKind::Accel => MotionPhase::Accelerating,
            SegKind::Cruise => MotionPhase::Cruising,
            SegKind::Brake => MotionPhase::Braking,
            SegKind::Reverse => MotionPhase::Reversing,
            SegKind::Work => MotionPhase::Working,
        }
    }
}

/// One coherent snapshot of vehicle motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleState {
    /// Road speed magnitude, km/h (always >= 0; direction is in `reversing`).
    pub road_speed_kmh: f64,
    /// True while backing up (the speed above is the rearward magnitude).
    pub reversing: bool,
    /// Total vehicle distance (odometer), km - the time integral of the speed,
    /// accumulated across profile repeats so it never goes backwards.
    pub total_distance_km: f64,
    /// Coarse motion phase.
    pub phase: MotionPhase,
}

/// A scripted vehicle running the day drive profile on repeat, with the odometer
/// accumulating the distance actually travelled.
#[derive(Debug, Clone, Copy)]
pub struct VehicleModel {
    odometer_start_km: f64,
}

impl Default for VehicleModel {
    fn default() -> Self {
        Self {
            odometer_start_km: ODOMETER_START_KM,
        }
    }
}

impl VehicleModel {
    /// A model with the default drive profile.
    pub fn new() -> Self {
        Self::default()
    }

    /// The vehicle state at `elapsed` since start - a pure function of time.
    pub fn state(&self, elapsed: Duration) -> VehicleState {
        let t = elapsed.as_secs_f64();
        let completed = (t / CYCLE_S) as i64; // floor for t >= 0
        let ct = t - completed as f64 * CYCLE_S;

        let (road_speed_kmh, reversing, phase) = speed_at(ct);
        let total_distance_km = self.odometer_start_km
            + completed as f64 * distance_per_cycle()
            + distance_within_cycle(ct);

        VehicleState {
            road_speed_kmh,
            reversing,
            total_distance_km,
            phase,
        }
    }
}

/// Speed magnitude (km/h), reversing flag and phase at `ct` seconds into the
/// current profile pass.
fn speed_at(ct: f64) -> (f64, bool, MotionPhase) {
    let mut start = 0.0; // speed at the boundary before the current segment
    let mut t0 = 0.0;
    for s in DAY.iter() {
        let t1 = t0 + s.secs;
        if ct <= t1 {
            let speed = match s.kind {
                SegKind::Accel | SegKind::Brake => {
                    let frac = if s.secs > 0.0 {
                        (ct - t0) / s.secs
                    } else {
                        1.0
                    };
                    start + (s.end_kmh - start) * frac
                }
                _ => s.end_kmh, // Park/Cruise/Reverse/Work hold their speed
            };
            return (
                speed.max(0.0),
                s.kind == SegKind::Reverse,
                MotionPhase::from_kind(s.kind),
            );
        }
        t0 = t1;
        start = s.end_kmh;
    }
    // Past the end (only at exactly CYCLE_S); hold the last state.
    let last = DAY[DAY.len() - 1];
    (
        last.end_kmh.max(0.0),
        false,
        MotionPhase::from_kind(last.kind),
    )
}

/// Distance (km) covered by one segment: the area under its speed over time,
/// with speed in km/h and duration in seconds, hence the `/3600`.
fn segment_distance(start_kmh: f64, s: &Segment) -> f64 {
    let avg = match s.kind {
        SegKind::Accel | SegKind::Brake => (start_kmh + s.end_kmh) / 2.0,
        _ => s.end_kmh,
    };
    avg * s.secs / 3600.0
}

/// Distance covered in one whole profile pass, km.
fn distance_per_cycle() -> f64 {
    let mut total = 0.0;
    let mut start = 0.0;
    for s in DAY.iter() {
        total += segment_distance(start, s);
        start = s.end_kmh;
    }
    total
}

/// Distance covered from the start of the current pass up to `ct`, km.
fn distance_within_cycle(ct: f64) -> f64 {
    let mut total = 0.0;
    let mut start = 0.0;
    let mut t0 = 0.0;
    for s in DAY.iter() {
        let t1 = t0 + s.secs;
        if ct <= t1 {
            let frac = if s.secs > 0.0 {
                (ct - t0) / s.secs
            } else {
                1.0
            };
            let end_kmh = match s.kind {
                SegKind::Accel | SegKind::Brake => start + (s.end_kmh - start) * frac,
                _ => s.end_kmh,
            };
            let partial = Segment {
                kind: s.kind,
                end_kmh,
                secs: ct - t0,
            };
            total += segment_distance(start, &partial);
            return total;
        }
        total += segment_distance(start, s);
        t0 = t1;
        start = s.end_kmh;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: f64) -> VehicleState {
        VehicleModel::new().state(Duration::from_secs_f64(t))
    }

    #[test]
    fn starts_parked_then_pulls_away() {
        let p = at(1.0);
        assert_eq!(p.phase, MotionPhase::Parked);
        assert_eq!(p.road_speed_kmh, 0.0);
        let a = at(LAUNCH_PARK_S + 6.0);
        assert_eq!(a.phase, MotionPhase::Accelerating);
        assert!(a.road_speed_kmh > 0.0);
    }

    #[test]
    fn reaches_top_speed_on_the_highway_leg() {
        let cruise_start = LAUNCH_PARK_S + 12.0 + 10.0 + 6.0 + 14.0 + 30.0 + 1.0;
        let c = at(cruise_start);
        assert_eq!(c.phase, MotionPhase::Cruising);
        assert!(
            (c.road_speed_kmh - TOP_SPEED_KMH).abs() < 1.0,
            "speed={}",
            c.road_speed_kmh
        );
    }

    #[test]
    fn reverses_and_works_the_field() {
        let to_reverse =
            LAUNCH_PARK_S + 12.0 + 10.0 + 6.0 + 14.0 + 30.0 + 16.0 + 8.0 + 6.0 + 8.0 + 1.0;
        let r = at(to_reverse);
        assert_eq!(r.phase, MotionPhase::Reversing);
        assert!(r.reversing && r.road_speed_kmh > 0.0);

        let to_work = to_reverse + 7.0 + 3.0 + 5.0;
        let w = at(to_work);
        assert_eq!(w.phase, MotionPhase::Working);
        assert!(w.road_speed_kmh > 0.0 && w.road_speed_kmh < 15.0);
    }

    #[test]
    fn odometer_starts_at_the_seed_and_only_grows() {
        let t0 = at(0.0).total_distance_km;
        assert!((t0 - ODOMETER_START_KM).abs() < 1e-9, "t0={t0}");
        assert!((at(2.0).total_distance_km - ODOMETER_START_KM).abs() < 1e-9);
        let one = at(CYCLE_S).total_distance_km;
        assert!(
            (one - ODOMETER_START_KM - distance_per_cycle()).abs() < 1e-6,
            "one={one}"
        );
    }

    #[test]
    fn distance_is_monotonic_across_days() {
        let mut last = 0.0;
        let mut t = 0.0;
        while t < 2.5 * CYCLE_S {
            let d = at(t).total_distance_km;
            assert!(
                d >= last - 1e-9,
                "distance went backwards at t={t}: {d} < {last}"
            );
            last = d;
            t += 0.5;
        }
    }
}
