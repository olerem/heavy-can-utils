#![no_std]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared *working-day scenario timeline* for the simulator daemons.
//!
//! The plant models ([`engine_model`](../engine_model),
//! [`brake_model`](../brake_model), [`vehicle_model`](../vehicle_model), ...) are
//! pure functions of a *local* elapsed time - "how long has this subsystem been
//! running". This crate is the one place that decides *when* each subsystem
//! starts and overlays the parts of the day the plant models cannot express on
//! their own - the fuel fill at the station, the field-work state, a diagnostic
//! event - so a cold truck comes to life in the right order and then lives out a
//! coherent day:
//!
//! ```text
//! Off --key on--> Preheat --> Cranking --> (idle) Building air --> Driving ...
//!  0s     1s         5s          7s                    15s
//! ```
//!
//! Once driving, the motion follows [`vehicle_model`]'s repeating day profile
//! (town -> fuel station -> highway -> field -> home). This crate reads that same
//! profile clock to place its overlays on the matching legs: the engine is off
//! and the tank fills during the station stop, the PTO/hitch/work-light come up
//! during the field visit, and a diagnostic trouble code trips mid-field.
//!
//! [`at`] maps absolute elapsed time to per-subsystem local clocks, a phase, and
//! those overlays. Each daemon feeds the matching local clock to its model, so:
//!
//! - the **engine** is *off* (rpm 0, no starter) until the preheat wait ends, then cranks for
//!   [`CRANK_S`] and idles;
//! - the **air** reservoirs only start charging once the engine idles;
//! - the **vehicle** stays parked until [`T_LAUNCH`], when the truck pulls away;
//! - the **fuel** starts low, drains as the truck runs, and is refilled at the station;
//! - the **PTO/hitch/work light** come up during the field visit;
//! - a **diagnostic fault** trips during field work.
//!
//! Because it is a pure function of elapsed time, every daemon on every CF
//! computes the same timeline independently and stays in lock-step, no shared
//! memory - the same trick the plant models use.

use core::time::Duration;

use vehicle_model::{
    CYCLE_S, FIELD_VISIT_END_S, FIELD_VISIT_START_S, FIELD_WORK_END_S, FIELD_WORK_START_S,
    REFUEL_END_S, REFUEL_START_S, day_local_s,
};

/// Seconds from power-up to the key reaching the Run position.
pub const KEY_ON_S: f64 = 1.0;
/// Diesel preheat / wait-to-start duration after key-on, seconds.
pub const PREHEAT_S: f64 = 4.0;
/// Cranking duration before the engine idles, seconds.
pub const CRANK_S: f64 = 2.0;
/// Time spent idling to build air before the truck can move, seconds.
pub const AIR_BUILD_S: f64 = 8.0;
/// Parked lead-in of the vehicle drive cycle, seconds. Equals
/// [`vehicle_model::LAUNCH_PARK_S`] so the vehicle exits its park phase exactly
/// at [`T_LAUNCH`].
pub const LAUNCH_PARK_S: f64 = vehicle_model::LAUNCH_PARK_S;

/// Absolute time the starter engages, seconds.
pub const T_CRANK: f64 = KEY_ON_S + PREHEAT_S;
/// Absolute time the engine reaches idle, seconds.
pub const T_IDLE: f64 = T_CRANK + CRANK_S;
/// Absolute time the truck pulls away, seconds.
pub const T_LAUNCH: f64 = T_IDLE + AIR_BUILD_S;
/// Absolute time the vehicle model's clock starts (so its park phase ends at
/// [`T_LAUNCH`]).
pub const T_VEHICLE_START: f64 = T_LAUNCH - LAUNCH_PARK_S;

// --- Fuel: a low start, a compressed burn while running, and a refill at the
// station, tuned so one day consumes exactly one fill (the tank returns to the
// low start level at the end of each day, closing the loop). ---
/// Fuel level at the start of the day, percent (low: the warning is lit).
pub const FUEL_START_PCT: f64 = 13.0;
/// Compressed fuel burn while the engine runs, percent per second.
pub const FUEL_BURN_PCT_PER_S: f64 = 0.35;
/// Seconds the engine is off at the fuel station (no burn during the fill).
const REFUEL_DURATION_S: f64 = REFUEL_END_S - REFUEL_START_S;
/// Total running seconds per day (the whole profile minus the refuel stop).
const RUNNING_PER_DAY_S: f64 = CYCLE_S - REFUEL_DURATION_S;
/// The fill amount that exactly replaces one day's burn, percent.
pub const FUEL_FILL_PCT: f64 = FUEL_BURN_PCT_PER_S * RUNNING_PER_DAY_S;

/// The coarse phase of the start-up scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Key off, everything dark.
    Off,
    /// Key on, diesel preheat / wait-to-start.
    Preheat,
    /// Starter engaged.
    Cranking,
    /// Engine idling while the compressor builds air.
    BuildingAir,
    /// Air up, in gear, living out the working day.
    Driving,
}

impl Phase {
    /// A short label for logging.
    pub fn label(self) -> &'static str {
        match self {
            Phase::Off => "off",
            Phase::Preheat => "preheat",
            Phase::Cranking => "cranking",
            Phase::BuildingAir => "building-air",
            Phase::Driving => "driving",
        }
    }
}

/// A diagnostic-trouble-code event overlaid on the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// No active fault.
    None,
    /// One active amber-warning fault (MIL solid).
    Amber,
}

/// Stationary field-work state (PTO, hitch, work light), driven by the field leg
/// of the vehicle profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkState {
    /// Rear PTO engaged.
    pub pto_engaged: bool,
    /// Rear PTO output shaft speed, r/min.
    pub pto_speed_rpm: f64,
    /// Rear hitch position, percent: 100 = fully raised (transport), 0 = lowered.
    pub hitch_pct: f64,
    /// Rear work light on.
    pub work_light: bool,
}

impl WorkState {
    /// The default off-field state: hitch raised for transport, PTO off, no work
    /// light.
    const fn transport() -> Self {
        Self {
            pto_engaged: false,
            pto_speed_rpm: 0.0,
            hitch_pct: 100.0,
            work_light: false,
        }
    }
}

/// The scenario state at one instant: the phase, the tell-tale flags, the
/// per-subsystem local clocks each daemon feeds to its plant model, and the
/// day-overlay outputs (fuel, work, fault).
#[derive(Debug, Clone, Copy)]
pub struct DayState {
    /// Coarse scenario phase.
    pub phase: Phase,
    /// Key switch in Run: false before start-up and while stopped at the station.
    pub key_on: bool,
    /// Diesel preheat / wait-to-start lamp lit.
    pub preheat_lamp: bool,
    /// Engine local clock, or `None` while the engine is off (before cranking).
    /// Stays monotonic across the brief station stop so coolant/hours are
    /// continuous.
    pub engine_local: Option<Duration>,
    /// Brake/air local clock (static at leaked-down pressure before idle).
    pub air_local: Duration,
    /// Vehicle local clock (parked before launch, then the repeating day profile).
    pub vehicle_local: Duration,
    /// Fuel level, percent (low start, drains while running, refilled at the
    /// station).
    pub fuel_pct: f64,
    /// Field-work state (PTO, hitch, work light).
    pub work: WorkState,
    /// Active diagnostic fault.
    pub fault: Fault,
}

/// The scenario state at `elapsed` since power-up - a pure function of time.
pub fn at(elapsed: Duration) -> DayState {
    let t = elapsed.as_secs_f64();

    let vehicle_local = secs((t - T_VEHICLE_START).max(0.0));
    let d = day_local_s(vehicle_local); // seconds into the current day profile
    let at_station = (REFUEL_START_S..REFUEL_END_S).contains(&d);

    let key_on = t >= KEY_ON_S && !at_station;
    let preheat_lamp = (KEY_ON_S..T_CRANK).contains(&t);

    let engine_local = if t >= T_CRANK {
        Some(secs(t - T_CRANK))
    } else {
        None
    };
    let air_local = secs((t - T_IDLE).max(0.0));

    let phase = if t < KEY_ON_S {
        Phase::Off
    } else if preheat_lamp {
        Phase::Preheat
    } else if t < T_IDLE {
        Phase::Cranking
    } else if t < T_LAUNCH {
        Phase::BuildingAir
    } else {
        Phase::Driving
    };

    DayState {
        phase,
        key_on,
        preheat_lamp,
        engine_local,
        air_local,
        vehicle_local,
        fuel_pct: fuel_pct(d),
        work: work_state(d),
        fault: fault(d),
    }
}

/// Fuel level (percent) at `d` seconds into the day profile.
fn fuel_pct(d: f64) -> f64 {
    // Running seconds so far, pausing during the station stop.
    let running = if d <= REFUEL_START_S {
        d
    } else if d < REFUEL_END_S {
        REFUEL_START_S
    } else {
        d - REFUEL_DURATION_S
    };
    // Fill: zero before the stop, ramps in across it, full after.
    let fill = if d <= REFUEL_START_S {
        0.0
    } else if d < REFUEL_END_S {
        FUEL_FILL_PCT * (d - REFUEL_START_S) / REFUEL_DURATION_S
    } else {
        FUEL_FILL_PCT
    };
    (FUEL_START_PCT - FUEL_BURN_PCT_PER_S * running + fill).clamp(0.0, 100.0)
}

/// Field-work state at `d` seconds into the day profile.
fn work_state(d: f64) -> WorkState {
    if !(FIELD_VISIT_START_S..FIELD_VISIT_END_S).contains(&d) {
        return WorkState::transport();
    }
    // hitch: lower (100 -> 0) over reverse+setup, down during work, raise afterward.
    let hitch_pct = if d < FIELD_WORK_START_S {
        100.0 * (1.0 - (d - FIELD_VISIT_START_S) / (FIELD_WORK_START_S - FIELD_VISIT_START_S))
    } else if d < FIELD_WORK_END_S {
        0.0
    } else {
        100.0 * (d - FIELD_WORK_END_S) / (FIELD_VISIT_END_S - FIELD_WORK_END_S)
    };
    // pto: spool up over setup, hold 540 during work, spool down afterward.
    let pto_speed_rpm = if d < FIELD_WORK_START_S {
        540.0 * (d - FIELD_VISIT_START_S) / (FIELD_WORK_START_S - FIELD_VISIT_START_S)
    } else if d < FIELD_WORK_END_S {
        540.0
    } else {
        540.0 * (1.0 - (d - FIELD_WORK_END_S) / (FIELD_VISIT_END_S - FIELD_WORK_END_S))
    };
    WorkState {
        pto_engaged: true,
        pto_speed_rpm: pto_speed_rpm.clamp(0.0, 540.0),
        hitch_pct: hitch_pct.clamp(0.0, 100.0),
        work_light: true,
    }
}

/// Diagnostic fault at `d` seconds into the day profile: an amber code trips over
/// the middle stretch of the field work, then clears.
fn fault(d: f64) -> Fault {
    let span = FIELD_WORK_END_S - FIELD_WORK_START_S;
    let start = FIELD_WORK_START_S + span * 0.3;
    let end = FIELD_WORK_START_S + span * 0.7;
    if (start..end).contains(&d) {
        Fault::Amber
    } else {
        Fault::None
    }
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day_time(d: f64) -> Duration {
        // Absolute elapsed that lands `d` seconds into the first day profile.
        secs(T_VEHICLE_START + d)
    }

    #[test]
    fn engine_is_off_until_cranking() {
        assert!(at(secs(0.5)).engine_local.is_none());
        assert!(at(secs(3.0)).engine_local.is_none());
        assert!(at(secs(T_CRANK + 0.5)).engine_local.is_some());
    }

    #[test]
    fn phases_advance_in_order() {
        assert_eq!(at(secs(0.5)).phase, Phase::Off);
        assert_eq!(at(secs(2.0)).phase, Phase::Preheat);
        assert_eq!(at(secs(6.0)).phase, Phase::Cranking);
        assert_eq!(at(secs(10.0)).phase, Phase::BuildingAir);
        assert_eq!(at(secs(T_LAUNCH + 1.0)).phase, Phase::Driving);
    }

    #[test]
    fn fuel_starts_low_fills_at_the_station_and_closes_the_loop() {
        // Low at dawn.
        assert!((at(secs(0.0)).fuel_pct - FUEL_START_PCT).abs() < 1e-9);
        // Near-empty just before the station.
        let before = at(day_time(REFUEL_START_S - 0.1)).fuel_pct;
        assert!(before < FUEL_START_PCT, "before={before}");
        // Filled by the end of the stop.
        let after = at(day_time(REFUEL_END_S + 0.1)).fuel_pct;
        assert!(after > before + 30.0, "after={after} before={before}");
        // Back to the low start level at the end of the day (loop closes).
        let end = at(day_time(CYCLE_S - 0.01)).fuel_pct;
        assert!((end - FUEL_START_PCT).abs() < 1.0, "end={end}");
    }

    #[test]
    fn key_is_off_at_the_fuel_station() {
        let mid_refuel = day_time((REFUEL_START_S + REFUEL_END_S) / 2.0);
        assert!(!at(mid_refuel).key_on, "key should be off while refuelling");
        // But on again once rolling out.
        assert!(at(day_time(REFUEL_END_S + 2.0)).key_on);
    }

    #[test]
    fn field_work_raises_pto_hitch_and_light() {
        let transport = at(day_time(REFUEL_END_S + 2.0)).work;
        assert!(!transport.work_light && !transport.pto_engaged);
        assert_eq!(transport.hitch_pct, 100.0);

        let mid_work = at(day_time((FIELD_WORK_START_S + FIELD_WORK_END_S) / 2.0)).work;
        assert!(mid_work.work_light && mid_work.pto_engaged);
        assert!((mid_work.pto_speed_rpm - 540.0).abs() < 1.0);
        assert!(
            mid_work.hitch_pct < 1.0,
            "hitch should be lowered: {}",
            mid_work.hitch_pct
        );
    }

    #[test]
    fn a_fault_trips_during_field_work_then_clears() {
        let mid = at(day_time((FIELD_WORK_START_S + FIELD_WORK_END_S) / 2.0)).fault;
        assert_eq!(mid, Fault::Amber);
        // Healthy the rest of the day.
        assert_eq!(at(day_time(REFUEL_END_S + 2.0)).fault, Fault::None);
    }
}
