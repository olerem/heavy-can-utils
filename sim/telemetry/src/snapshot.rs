// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! The provider-neutral telemetry snapshot the daemons consume.
//!
//! [`TelemetrySnapshot`] is *our* vocabulary - km/h, percent, cluster lamp
//! states - not any one game's wire format. Every backend (the scripted day, an
//! SCS game feed, a future UDP source or a real sensor) maps onto this one
//! struct, so a daemon reads the same shape no matter where the numbers come
//! from. That is what lets provider selection be a runtime choice rather than a
//! build- or binary-time one: swap the backend, the snapshot and every consumer
//! stay put.

use core::time::Duration;

use vehicle_model::{MotionPhase, VehicleModel};

use crate::scs::ScsRaw;

/// Which backend produced a snapshot (for logging and diagnostics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The scripted working-day timeline (also the live fallback).
    Scripted,
    /// A live SCS game feed (ETS2 / ATS).
    Scs,
}

impl Source {
    /// A short label for logging.
    pub fn label(self) -> &'static str {
        match self {
            Source::Scripted => "scripted",
            Source::Scs => "scs",
        }
    }
}

/// Fuel level at or below which the low-fuel tell-tale lights, percent. Matches
/// the scripted cluster threshold so live and scripted agree on the warning.
pub const FUEL_LOW_PCT: f32 = 15.0;

/// Pounds per square inch in one bar - the SCS air pressure is in psi, the
/// cluster (AIR1) wants bar.
const PSI_PER_BAR: f32 = 14.503_774;

/// One coherent instant of vehicle state, in cluster terms. Fields with no
/// source in a given backend take a safe inert default (e.g. a road game has no
/// PTO, so [`pto_engaged`](Self::pto_engaged) is false).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TelemetrySnapshot {
    /// Backend that produced this snapshot.
    pub source: Source,

    // --- Motion ---
    /// Road speed magnitude, km/h.
    pub speed_kmh: f32,
    /// Backing up.
    pub reversing: bool,
    /// Odometer, km.
    pub odometer_km: f64,
    /// Coarse motion phase (drives the CCVS1 brake/clutch discretes).
    pub phase: MotionPhase,
    /// Displayed gear: negative reverse (-1 = R1), 0 neutral, positive forward.
    /// From a live feed this is the game's actual gear; `i8::MIN` marks "not
    /// provided" (scripted mode, where etc2d derives its own gear from speed).
    pub gear: i8,

    // --- Engine ---
    /// Engine speed, r/min.
    pub engine_rpm: f32,
    /// Engine running.
    pub engine_on: bool,
    /// Key in run / electrics live.
    pub key_on: bool,

    // --- Fuel ---
    /// Fuel level, percent.
    pub fuel_pct: f32,
    /// Low-fuel warning lit.
    pub fuel_low: bool,

    // --- Brakes / air ---
    /// Parking brake set.
    pub parking_brake: bool,
    /// Service brake applied (stop lamp).
    pub service_brake: bool,
    /// Retarder step, 0 = off.
    pub retarder_level: u8,
    /// Brake air-tank pressure, bar. `NaN` when not from a live feed (a scripted
    /// daemon computes its own from the brake model).
    pub air_pressure_bar: f32,

    // --- Engine temperature ---
    /// Engine coolant temperature, degC. `NaN` when not from a live feed (a
    /// scripted daemon computes its own from the engine model).
    pub coolant_temp_c: f32,

    // --- Lights ---
    /// Low-beam headlights.
    pub beam_low: bool,
    /// High-beam headlights.
    pub beam_high: bool,
    /// Beacon / rotating warning light.
    pub beacon: bool,
    /// Parking / side lights.
    pub side_lights: bool,
    /// Left turn indicator (this blink).
    pub turn_left: bool,
    /// Right turn indicator (this blink).
    pub turn_right: bool,
    /// Reversing lamp.
    pub reverse_lamp: bool,
    /// Cruise control active.
    pub cruise_on: bool,

    // --- Agricultural (no road-game source; inert on a live road feed) ---
    /// Rear PTO engaged.
    pub pto_engaged: bool,
    /// Rear PTO shaft speed, r/min.
    pub pto_speed_rpm: f32,
    /// Rear hitch position, percent (100 = raised for transport).
    pub hitch_pct: f32,
    /// Rear work light on.
    pub work_light: bool,
    /// Amber diagnostic fault active.
    pub fault_amber: bool,
}

/// Coarse motion phase inferred from a raw game frame (the game does not expose
/// "accelerating" vs "cruising" directly, so it is derived from speed and the
/// brake/reverse/cruise flags).
fn phase_from_scs(raw: &ScsRaw) -> MotionPhase {
    let kmh = raw.speed_ms.abs() * 3.6;
    if kmh < 1.0 {
        MotionPhase::Parked
    } else if raw.gear < 0 || raw.reverse_lamp {
        MotionPhase::Reversing
    } else if raw.brake_lamp || raw.motor_brake {
        MotionPhase::Braking
    } else if raw.cruise_control {
        MotionPhase::Cruising
    } else {
        MotionPhase::Accelerating
    }
}

impl TelemetrySnapshot {
    /// Map a live SCS game frame onto the snapshot. Agricultural signals have no
    /// road-game source and stay inert.
    pub fn from_scs(raw: &ScsRaw) -> Self {
        let speed_kmh = raw.speed_ms.abs() * 3.6;
        let fuel_pct = if raw.fuel_capacity_l > 0.0 {
            (raw.fuel_l / raw.fuel_capacity_l * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        Self {
            source: Source::Scs,
            speed_kmh,
            reversing: raw.gear < 0 || raw.reverse_lamp,
            odometer_km: raw.odometer_km as f64,
            phase: phase_from_scs(raw),
            gear: raw.gear_dashboard.clamp(i8::MIN as i32 + 1, i8::MAX as i32) as i8,
            engine_rpm: raw.engine_rpm.max(0.0),
            engine_on: raw.engine_enabled,
            key_on: raw.electric_enabled,
            fuel_pct,
            fuel_low: raw.fuel_warning || fuel_pct <= FUEL_LOW_PCT,
            parking_brake: raw.park_brake,
            service_brake: raw.brake_lamp,
            retarder_level: raw.retarder_brake.min(u8::MAX as u32) as u8,
            air_pressure_bar: raw.air_pressure_psi / PSI_PER_BAR,
            coolant_temp_c: raw.water_temperature_c,
            beam_low: raw.beam_low,
            beam_high: raw.beam_high,
            beacon: raw.beacon,
            side_lights: raw.lights_parking,
            // The *_on field is the actual blinking lamp (for both a single turn
            // and hazards); the *_active field is only a steady "stalk engaged"
            // flag, so ORing it in would pin the tell-tale constant-on.
            turn_left: raw.blinker_left_on,
            turn_right: raw.blinker_right_on,
            reverse_lamp: raw.reverse_lamp,
            cruise_on: raw.cruise_control,
            pto_engaged: false,
            pto_speed_rpm: 0.0,
            hitch_pct: 100.0,
            work_light: false,
            fault_amber: false,
        }
    }

    /// Build a snapshot from the scripted working-day timeline at `elapsed`. This
    /// is the always-available backend and the fallback whenever a live feed is
    /// selected but absent. Lamp states here are coarse (the authoritative cab
    /// lamp logic lives in `cabd`); motion, engine on/off, fuel and the field
    /// overlays are exact.
    pub fn scripted(elapsed: Duration) -> Self {
        let ds = scenario::at(elapsed);
        let vs = VehicleModel::new().state(ds.vehicle_local);
        let driving = matches!(
            vs.phase,
            MotionPhase::Accelerating | MotionPhase::Cruising | MotionPhase::Braking
        );
        Self {
            source: Source::Scripted,
            speed_kmh: vs.road_speed_kmh as f32,
            reversing: vs.reversing,
            odometer_km: vs.total_distance_km,
            phase: vs.phase,
            // Not provided in scripted mode: etc2d derives its own gear from speed.
            gear: i8::MIN,
            engine_rpm: scripted_rpm(&ds, &vs),
            engine_on: ds.engine_local.is_some(),
            key_on: ds.key_on,
            fuel_pct: ds.fuel_pct as f32,
            fuel_low: ds.fuel_pct as f32 <= FUEL_LOW_PCT,
            parking_brake: vs.phase == MotionPhase::Parked,
            service_brake: vs.phase == MotionPhase::Braking && !ds.work.pto_engaged,
            retarder_level: 0,
            // Plant-model scalars are computed by the scripted daemons themselves
            // (et1d, air1d), so they are not populated here.
            air_pressure_bar: f32::NAN,
            coolant_temp_c: f32::NAN,
            beam_low: ds.key_on && driving,
            beam_high: vs.phase == MotionPhase::Cruising,
            beacon: false,
            side_lights: ds.key_on,
            turn_left: false,
            turn_right: false,
            reverse_lamp: vs.reversing,
            cruise_on: false,
            pto_engaged: ds.work.pto_engaged,
            pto_speed_rpm: ds.work.pto_speed_rpm as f32,
            hitch_pct: ds.work.hitch_pct as f32,
            work_light: ds.work.work_light,
            fault_amber: matches!(ds.fault, scenario::Fault::Amber),
        }
    }
}

/// A coarse engine-speed estimate for the scripted fallback: off when the engine
/// is off, otherwise idle plus a road-speed term (the exact tach comes from the
/// engine model in `eecd`, not this fallback).
fn scripted_rpm(ds: &scenario::DayState, vs: &vehicle_model::VehicleState) -> f32 {
    if ds.engine_local.is_none() {
        return 0.0;
    }
    let idle = 600.0_f32;
    (idle + vs.road_speed_kmh as f32 * 14.0).min(1900.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scs::{GAME_ETS2, PLUGIN_REVID, SCS_MMF_SIZE};

    fn live_raw() -> ScsRaw {
        // 24 m/s, 700 L tank with 105 L (15 %), low beam + left blinker.
        let mut b = vec![0u8; SCS_MMF_SIZE];
        let pf = |b: &mut [u8], o: usize, v: f32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let pu = |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        b[0] = 1; // sdkActive
        pu(&mut b, 40, PLUGIN_REVID);
        pu(&mut b, 52, GAME_ETS2);
        pf(&mut b, 704, 700.0); // fuelCapacity
        pf(&mut b, 948, 24.0); // speed m/s
        pf(&mut b, 952, 1450.0); // rpm
        pf(&mut b, 1000, 105.0); // fuel
        pf(&mut b, 1056, 79_619.0); // odometer
        b[1570] = 1; // fuelWarning (the game lights it at ~15 %)
        b[1576] = 1; // engineEnabled
        b[1575] = 1; // electricEnabled
        b[1583] = 1; // beam_low
        b[1580] = 1; // blinker_left_on (the blinking lamp field)
        ScsRaw::parse(&b).expect("decodes")
    }

    #[test]
    fn scs_frame_maps_to_cluster_units() {
        let s = TelemetrySnapshot::from_scs(&live_raw());
        assert_eq!(s.source, Source::Scs);
        assert!((s.speed_kmh - 86.4).abs() < 0.1); // 24 m/s
        assert!((s.fuel_pct - 15.0).abs() < 0.1); // 105/700
        assert!(s.fuel_low); // at the threshold
        assert!(s.beam_low && s.turn_left && !s.turn_right);
        assert!(s.engine_on && s.key_on);
        assert_eq!(s.phase, MotionPhase::Accelerating); // moving, no brake/cruise
        assert!((s.odometer_km - 79_619.0).abs() < 1e-3);
    }

    #[test]
    fn turn_signals_come_from_the_on_fields() {
        // The blinking lamp is the *_on field (for both a single turn and
        // hazards); the steady *_active field must not light the tell-tale.
        let mut b = vec![0u8; SCS_MMF_SIZE];
        b[0] = 1; // sdkActive
        b[52] = GAME_ETS2 as u8;
        b[1581] = 1; // blinker_right_on: the blinking lamp -> tell-tale lit
        b[1578] = 1; // blinker_left_active (steady stalk flag) -> must NOT light
        let s = TelemetrySnapshot::from_scs(&ScsRaw::parse(&b).expect("decodes"));
        assert!(s.turn_right && !s.turn_left);
    }

    #[test]
    fn empty_tank_capacity_does_not_divide_by_zero() {
        let mut raw = live_raw();
        raw.fuel_capacity_l = 0.0;
        let s = TelemetrySnapshot::from_scs(&raw);
        assert_eq!(s.fuel_pct, 0.0);
    }

    #[test]
    fn scripted_is_coherent_across_the_day() {
        // Cold start: engine off, key off, low fuel.
        let dawn = TelemetrySnapshot::scripted(Duration::from_secs_f64(0.0));
        assert_eq!(dawn.source, Source::Scripted);
        assert!(!dawn.engine_on);
        assert_eq!(dawn.phase, MotionPhase::Parked);
        assert!(dawn.fuel_low);
        // Well into the day: engine running, moving.
        let rolling =
            TelemetrySnapshot::scripted(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        assert!(rolling.engine_on && rolling.key_on);
        assert!(rolling.speed_kmh > 0.0);
        assert!(rolling.engine_rpm > 600.0);
    }
}
