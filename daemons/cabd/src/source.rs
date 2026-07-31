// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `cabd`.
//!
//! The transmit loop pulls one [`CabSignals`] sample from a [`CabSource`] and
//! encodes it into the cab's payloads: [`Vep1`](j1939::payloads::vep1::Vep1)
//! (battery), [`LightingCmd`](j1939::payloads::lighting_cmd::LightingCmd)
//! (lights), [`Wbsd`](iso11783::payloads::wbsd::Wbsd) (key switch), and the MAN
//! proprietary tell-tale frames.
//!
//! The scripted [`SimCab`] reads the *same* shared working-day [`scenario`] and
//! [`vehicle_model`] every other simulator daemon reads, so the cab tell-tales
//! can never contradict the gauges: the parking brake is set only while stopped,
//! the low-fuel lamp follows the same fuel level the gauge (`ddd`) shows and the
//! refuel that clears it, the PTO/work-light track the field visit, and the
//! key/stop/retarder lamps track the real motion. Retarder and service brake are
//! told apart - the retarder lamp lights on the downhill grade, the stop lamps
//! only when actually braking to a stop. Only the turn signals and head-lamp
//! beams are scripted cab events, and they are gated so they cannot fire while
//! parked. A real body controller or a bridge is a drop-in [`CabSource`]; the
//! loop and encoders do not change. The seam carries the logical cab state (lamp
//! on/off, key on/off, volts), never raw SPN bytes.

use std::time::Duration;

use telemetry::{SnapshotSource, Source, TelemetrySnapshot};
use vehicle_model::{MotionPhase, VehicleModel};

/// Fuel level (percent) at or below which the low-fuel warning lights. Compared
/// against the shared [`scenario`] fuel level - the same one the fuel gauge
/// (`ddd`) shows - so the lamp can never disagree with the needle. Above the
/// day's low start level so it is lit at dawn and clears after the refuel.
const FUEL_LOW_PCT: f32 = 15.0;

/// Below this speed (km/h) a turn signal may blink for a pull-away / approach.
const MANEUVER_SPEED_KMH: f64 = 25.0;

/// Retarder level shown while descending the grade on the retarder.
const RETARDER_LEVEL: u8 = 3;

/// Charging-system voltage with the engine running; resting voltage otherwise.
const CHARGING_V: f64 = 13.8;
const RESTING_V: f64 = 12.6;

/// One cab sample: the logical electrical state, as produced by a [`CabSource`].
///
/// The lighting/key/battery fields feed the standard ISO 11783 payloads; the
/// remaining tell-tale fields (beams, parking brake, PTO, fuel, retarder) feed
/// the MAN proprietary indicator frames the instrument cluster reads. All of it
/// is physical cab state - lamp on/off, gear, fuel - not protocol encoding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CabSignals {
    /// Key switch on (accessory/run) rather than off.
    pub key_switch_on: bool,
    pub marker_lights: bool,
    pub left_turn: bool,
    pub right_turn: bool,
    pub left_stop: bool,
    pub right_stop: bool,
    pub rear_work_light: bool,
    /// Low-beam (dipped) headlights on.
    pub low_beam: bool,
    /// High-beam (main) headlights on.
    pub high_beam: bool,
    /// Parking brake applied.
    pub parking_brake: bool,
    /// Rear PTO engaged.
    pub pto: bool,
    /// Fuel level low warning.
    pub fuel_low: bool,
    /// Displayed retarder level, 0..=6.
    pub retarder_level: u8,
    /// Battery potential (SPN 168), volts.
    pub battery_volts: f64,
}

/// A source of cab signals, sampled once per lighting tick.
pub trait CabSource: Send {
    /// Sample the cab state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> CabSignals;
}

/// Derives the cab tell-tales from the shared working-day [`scenario`] and the
/// [`vehicle_model`], so every lamp stays coherent with the gauges the other
/// daemons broadcast.
pub struct SimCab {
    vehicle: VehicleModel,
    /// Last emitted scenario phase, for one-shot transition logging.
    phase: Option<scenario::Phase>,
}

impl SimCab {
    /// A fresh cab simulation.
    pub fn new() -> Self {
        Self {
            vehicle: VehicleModel::new(),
            phase: None,
        }
    }
}

impl Default for SimCab {
    fn default() -> Self {
        Self::new()
    }
}

impl CabSource for SimCab {
    fn sample(&mut self, elapsed: Duration) -> CabSignals {
        let sc = scenario::at(elapsed);
        let driving = sc.phase == scenario::Phase::Driving;
        let running = sc.engine_local.is_some() && sc.key_on;

        let vs = self.vehicle.state(sc.vehicle_local);
        let motion = vs.phase;
        let stopped = !driving || motion == MotionPhase::Parked;

        // Tell service braking (arriving/stopping) apart from retarding down the
        // grade: the stop lamps light for the former, the retarder lamp for the
        // latter.
        let d = vehicle_model::day_local_s(sc.vehicle_local);
        let downhill =
            (vehicle_model::DOWNHILL_START_S..vehicle_model::DOWNHILL_END_S).contains(&d);
        let braking = driving && motion == MotionPhase::Braking;
        let service_brake = braking && !downhill;
        let retarding = braking && downhill;

        // Headlights + marker on while driving with the key on (off at the fuel
        // stop, where the key is off).
        let lit = driving && sc.key_on;

        // Turn signals: pull away (accelerating from low speed) / approach a stop
        // (service braking at low speed); never while parked.
        let blink = ((d * 2.0) as u64).is_multiple_of(2); // 0.5 s on / 0.5 s off
        let pulling_away = driving
            && motion == MotionPhase::Accelerating
            && vs.road_speed_kmh < MANEUVER_SPEED_KMH;
        let approaching = service_brake && vs.road_speed_kmh < MANEUVER_SPEED_KMH;

        let sig = CabSignals {
            key_switch_on: sc.key_on,
            marker_lights: lit,
            low_beam: lit,
            high_beam: lit && motion == MotionPhase::Cruising, // main beam on the open road
            left_turn: pulling_away && blink,
            right_turn: approaching && blink,
            left_stop: service_brake,
            right_stop: service_brake,
            // Field work: the rear work light and PTO come from the shared work
            // state, so they only run during the field visit.
            rear_work_light: sc.work.work_light,
            parking_brake: stopped,
            pto: sc.work.pto_engaged,
            fuel_low: (sc.fuel_pct as f32) <= FUEL_LOW_PCT,
            retarder_level: if retarding { RETARDER_LEVEL } else { 0 },
            battery_volts: if running { CHARGING_V } else { RESTING_V },
        };

        if self.phase != Some(sc.phase) {
            log::debug!("cab scenario phase -> {}", sc.phase.label());
            self.phase = Some(sc.phase);
        }

        sig
    }
}

/// Map a live telemetry snapshot (a running game) onto the cab tell-tales. The
/// lamp states come straight from the game, so the beams, blinkers, brake and
/// retarder lamps reflect what the driver is actually doing rather than the
/// scripted timeline. Battery volts have no game channel here, so they follow
/// the engine-running state as in the scripted cab.
fn cab_from_live(s: &TelemetrySnapshot) -> CabSignals {
    CabSignals {
        key_switch_on: s.key_on,
        marker_lights: s.side_lights,
        left_turn: s.turn_left,
        right_turn: s.turn_right,
        left_stop: s.service_brake,
        right_stop: s.service_brake,
        rear_work_light: s.work_light,
        low_beam: s.beam_low,
        high_beam: s.beam_high,
        parking_brake: s.parking_brake,
        pto: s.pto_engaged,
        fuel_low: s.fuel_low,
        retarder_level: s.retarder_level,
        battery_volts: if s.engine_on { CHARGING_V } else { RESTING_V },
    }
}

/// Drives the cab tell-tales from the shared telemetry seam: the live game feed
/// when one is present, otherwise the rich scripted [`SimCab`].
///
/// A live frame carries the real lamp states, so they pass straight through. When
/// the source is the scripted day (standalone mode, or a live feed that is absent
/// or stale) the [`SimCab`] logic runs instead - keeping the scripted cab's
/// maneuver-gated turn signals, downhill retarder lamp and open-road main beam,
/// which the deliberately coarse scripted snapshot does not reproduce.
pub struct TelemetryCab {
    source: SnapshotSource,
    scripted: SimCab,
}

impl TelemetryCab {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self {
            source,
            scripted: SimCab::new(),
        }
    }
}

impl CabSource for TelemetryCab {
    fn sample(&mut self, elapsed: Duration) -> CabSignals {
        let snap = self.source.sample(elapsed);
        match snap.source {
            Source::Scs => cab_from_live(&snap),
            Source::Scripted => self.scripted.sample(elapsed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute elapsed (s) that lands `d` seconds into the first day profile.
    fn day_time(d: f64) -> f64 {
        scenario::T_VEHICLE_START + d
    }

    fn sample_at(t: f64) -> CabSignals {
        SimCab::new().sample(Duration::from_secs_f64(t))
    }

    #[test]
    fn off_at_power_up_is_dark_and_braked() {
        let s = sample_at(scenario::KEY_ON_S / 2.0);
        assert!(!s.key_switch_on);
        assert!(s.parking_brake);
        assert!(!s.low_beam && !s.high_beam && !s.marker_lights);
        assert!(!s.left_turn && !s.right_turn);
        assert!((s.battery_volts - RESTING_V).abs() < 1e-9);
    }

    #[test]
    fn idling_before_launch_is_running_but_still_braked() {
        let s = sample_at(scenario::T_IDLE + 1.0);
        assert!(s.key_switch_on);
        assert!(s.parking_brake);
        assert!(!s.low_beam);
        assert!((s.battery_volts - CHARGING_V).abs() < 1e-9);
    }

    #[test]
    fn driving_releases_the_brake_and_lights_the_headlamps() {
        // A few seconds into the town-accel leg.
        let s = sample_at(scenario::T_LAUNCH + 3.0);
        assert!(!s.parking_brake);
        assert!(s.low_beam && s.marker_lights);
        assert!(s.key_switch_on);
    }

    #[test]
    fn fuel_low_is_lit_at_dawn_and_clears_after_the_refuel() {
        assert!(
            sample_at(0.0).fuel_low,
            "low-fuel lamp should be lit at dawn"
        );
        let after_fill = sample_at(day_time(vehicle_model::REFUEL_END_S + 2.0));
        assert!(
            !after_fill.fuel_low,
            "low-fuel should clear after refuelling"
        );
    }

    #[test]
    fn key_and_lights_are_off_at_the_fuel_station() {
        let mid_refuel = sample_at(day_time(
            (vehicle_model::REFUEL_START_S + vehicle_model::REFUEL_END_S) / 2.0,
        ));
        assert!(!mid_refuel.key_switch_on);
        assert!(mid_refuel.parking_brake);
        assert!(!mid_refuel.low_beam);
    }

    #[test]
    fn field_visit_runs_pto_and_work_light() {
        let mid_work = sample_at(day_time(
            (vehicle_model::FIELD_WORK_START_S + vehicle_model::FIELD_WORK_END_S) / 2.0,
        ));
        assert!(mid_work.pto && mid_work.rear_work_light);
        assert!(!mid_work.fuel_low); // tank was filled at the station
    }

    #[test]
    fn retarder_lights_on_the_downhill_not_the_stop() {
        let downhill = sample_at(day_time(
            (vehicle_model::DOWNHILL_START_S + vehicle_model::DOWNHILL_END_S) / 2.0,
        ));
        assert_eq!(downhill.retarder_level, RETARDER_LEVEL);
        assert!(!downhill.left_stop && !downhill.right_stop);
    }

    #[test]
    fn turn_signals_never_fire_while_parked() {
        let mut c = SimCab::new();
        let mut t = 0.0;
        while t < scenario::T_LAUNCH {
            let s = c.sample(Duration::from_secs_f64(t));
            assert!(
                !s.left_turn && !s.right_turn,
                "turn signal at t={t} while parked"
            );
            t += 0.1;
        }
    }

    #[test]
    fn live_snapshot_lights_the_cab_lamps() {
        // A live frame's lamp states pass straight through to the cab.
        let mut s = TelemetrySnapshot::scripted(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        s.source = Source::Scs;
        s.beam_low = true;
        s.beam_high = true;
        s.turn_left = true;
        s.parking_brake = true;
        s.service_brake = true;
        s.retarder_level = 3;
        s.fuel_low = true;
        s.pto_engaged = true;
        s.work_light = true;
        s.side_lights = true;
        let cab = cab_from_live(&s);
        assert!(cab.low_beam && cab.high_beam && cab.left_turn && !cab.right_turn);
        assert!(cab.parking_brake && cab.left_stop && cab.right_stop);
        assert!(cab.fuel_low && cab.pto && cab.rear_work_light && cab.marker_lights);
        assert_eq!(cab.retarder_level, 3);
    }

    #[test]
    fn standalone_cab_matches_the_scripted_cab() {
        // In standalone mode TelemetryCab must reproduce SimCab exactly (the
        // scripted snapshot is coarse, so the rich SimCab logic runs instead).
        let mut tc = TelemetryCab::new(SnapshotSource::with_mode(
            telemetry::Mode::Standalone,
            "/dev/shm/x",
        ));
        let mut sc = SimCab::new();
        for t in [3.0, scenario::T_LAUNCH + 3.0, 40.0, 80.0] {
            let a = tc.sample(Duration::from_secs_f64(t));
            let b = sc.sample(Duration::from_secs_f64(t));
            assert_eq!(a, b, "standalone cab must equal scripted at t={t}");
        }
    }
}
