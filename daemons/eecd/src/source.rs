// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `eecd`.
//!
//! The transmit loop pulls one [`EngineSignals`] sample from an [`EngineSource`]
//! and hands the physical quantities to the J1939 [`Eec1`](j1939::payloads::eec1::Eec1)
//! encoder. The scripted [`SimEngine`] composes three shared models so the tach
//! is coherent with the rest of the truck:
//!
//! - [`engine_model`] gives the starter/cranking phase and the idle floor,
//! - [`vehicle_model`] gives road speed and the drive phase,
//! - [`trans_model`] turns that speed into the **driveline rpm** (speed x gear).
//!
//! So engine rpm is `idle` while cranking/stopped and `speed x k(gear)` while
//! driving - it climbs with speed inside a gear and drops on every up-shift,
//! exactly tracking what `ccvsd` (speed) and `etc2d` (gear) report. A real ECU
//! or a bridge is a drop-in [`EngineSource`]; the loop and encoder do not change.
//! The seam carries physical units (rpm, %), never raw SPN bytes.

use std::time::Duration;

use engine_model::{EngineModel, EnginePhase, IDLE_RPM, REDLINE_RPM};
use heavy_can_core::sys::random;
use telemetry::{SnapshotSource, Source, TelemetrySnapshot};
use trans_model::TransModel;
use vehicle_model::{MotionPhase, VehicleModel};

/// One engine sample, in physical units, as produced by an [`EngineSource`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineSignals {
    /// Engine speed, rpm (SPN 190).
    pub rpm: f64,
    /// Actual engine percent torque (SPN 513), -125..125 %.
    pub torque_pct: i8,
    /// Engine starter mode (SPN 1675): 1 = starter active, 0 = not active.
    pub starter_mode: u8,
}

/// A source of engine signals, sampled once per transmit tick.
pub trait EngineSource: Send {
    /// Sample the engine state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> EngineSignals;
}

/// Derives EEC1 signals from the engine, vehicle and transmission models.
pub struct SimEngine {
    engine: EngineModel,
    vehicle: VehicleModel,
    trans: TransModel,
    /// Last emitted phase, for one-shot transition logging.
    phase: Option<EnginePhase>,
}

impl SimEngine {
    /// A fresh set of models.
    pub fn new() -> Self {
        Self {
            engine: EngineModel::new(),
            vehicle: VehicleModel::new(),
            trans: TransModel::new(),
            phase: None,
        }
    }
}

impl EngineSource for SimEngine {
    fn sample(&mut self, elapsed: Duration) -> EngineSignals {
        let scn = scenario::at(elapsed);

        // Key off (before start-up, and while stopped at the fuel station): the
        // engine is shut down regardless of its thermal clock.
        if !scn.key_on {
            self.phase = None;
            return EngineSignals {
                rpm: 0.0,
                torque_pct: 0,
                starter_mode: 0,
            };
        }

        // Engine off (before the starter engages): no rpm, no starter.
        let Some(engine_local) = scn.engine_local else {
            self.phase = None;
            return EngineSignals {
                rpm: 0.0,
                torque_pct: 0,
                starter_mode: 0,
            };
        };

        let es = self.engine.state(engine_local);

        let (rpm, torque_pct) = if es.starter_mode == 1 {
            // Cranking: the engine model's ramp, no load yet.
            (es.rpm, 0)
        } else {
            // Running: rpm is the driveline's (speed x gear), floored at idle and
            // capped at redline; torque follows what the driver is doing.
            let v = self.vehicle.state(scn.vehicle_local);
            let rpm = self
                .trans
                .driveline_rpm(v.road_speed_kmh)
                .clamp(IDLE_RPM, REDLINE_RPM);
            let torque = match v.phase {
                MotionPhase::Parked => 12,
                // Under load, a little jitter around a high pull.
                MotionPhase::Accelerating => 55 + ((random() % 5) as i8 - 2),
                MotionPhase::Cruising => 25,
                // Off the throttle / engine braking.
                MotionPhase::Braking => 0,
                // Easing backward under light load.
                MotionPhase::Reversing => 20,
                // Creeping with the PTO loaded.
                MotionPhase::Working => 45 + ((random() % 5) as i8 - 2),
            };
            (rpm, torque)
        };

        // Log phase transitions once (verbose), not every tick.
        if self.phase != Some(es.phase) {
            log::debug!("engine phase -> {} (rpm={:.0})", es.phase.label(), rpm);
            self.phase = Some(es.phase);
        }

        EngineSignals {
            rpm,
            torque_pct,
            starter_mode: es.starter_mode,
        }
    }
}

/// Map a live telemetry snapshot (a running game) onto the EEC1 signals. The rpm
/// is the game's real engine speed; torque follows the motion phase (the game
/// exposes no engine-torque channel), and the starter is never reported (the
/// game's engine simply turns on), so `starter_mode` stays 0.
fn engine_from_live(s: &TelemetrySnapshot) -> EngineSignals {
    if !s.engine_on {
        return EngineSignals {
            rpm: 0.0,
            torque_pct: 0,
            starter_mode: 0,
        };
    }
    let torque_pct = match s.phase {
        MotionPhase::Parked => 12,
        MotionPhase::Accelerating => 55,
        MotionPhase::Cruising => 25,
        MotionPhase::Braking => 0,
        MotionPhase::Reversing => 20,
        MotionPhase::Working => 45,
    };
    EngineSignals {
        rpm: s.engine_rpm as f64,
        torque_pct,
        starter_mode: 0,
    }
}

/// Drives EEC1 from the shared telemetry seam: the live game feed when present,
/// otherwise the rich scripted [`SimEngine`].
///
/// A live frame carries the real engine rpm, so it passes through. When the
/// source is the scripted day (standalone mode, or a live feed that is absent or
/// stale) the [`SimEngine`] logic runs instead - keeping the cranking ramp,
/// starter mode and idle floor the coarse scripted snapshot does not reproduce.
pub struct TelemetryEngine {
    source: SnapshotSource,
    scripted: SimEngine,
}

impl TelemetryEngine {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self {
            source,
            scripted: SimEngine::new(),
        }
    }
}

impl EngineSource for TelemetryEngine {
    fn sample(&mut self, elapsed: Duration) -> EngineSignals {
        let snap = self.source.sample(elapsed);
        match snap.source {
            Source::Scs => engine_from_live(&snap),
            Source::Scripted => self.scripted.sample(elapsed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_is_off_before_cranking() {
        let mut e = SimEngine::new();
        let s = e.sample(Duration::from_secs_f64(2.0)); // preheat, engine off
        assert_eq!(s.starter_mode, 0);
        assert_eq!(s.rpm, 0.0);
        assert_eq!(s.torque_pct, 0);
    }

    #[test]
    fn cranking_ramps_rpm_with_starter_active() {
        let mut e = SimEngine::new();
        let s = e.sample(Duration::from_secs_f64(scenario::T_CRANK + 1.0));
        assert_eq!(s.starter_mode, 1);
        assert!(s.rpm > 0.0 && s.rpm < IDLE_RPM, "rpm={}", s.rpm);
        assert_eq!(s.torque_pct, 0);
    }

    #[test]
    fn idles_while_building_air_and_stopped() {
        let mut e = SimEngine::new();
        // Idling before launch: rpm sits at idle, no load.
        let s = e.sample(Duration::from_secs_f64(scenario::T_IDLE + 2.0));
        assert_eq!(s.starter_mode, 0);
        assert!((s.rpm - IDLE_RPM).abs() < 1e-6, "rpm={}", s.rpm);
        assert_eq!(s.torque_pct, 12);
    }

    #[test]
    fn rpm_rises_with_speed_while_driving() {
        let mut e = SimEngine::new();
        // Well into the acceleration ramp after launch: above idle, under load.
        let s = e.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 10.0));
        assert_eq!(s.starter_mode, 0);
        assert!(s.rpm > IDLE_RPM, "rpm={} should exceed idle", s.rpm);
        assert!(s.rpm <= REDLINE_RPM, "rpm={} over redline", s.rpm);
        // Accelerating: 55 % +/- 2 jitter.
        assert!((53..=57).contains(&s.torque_pct), "torque={}", s.torque_pct);
    }

    #[test]
    fn live_snapshot_uses_the_games_rpm() {
        let mut s = TelemetrySnapshot::scripted(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        s.source = Source::Scs;
        s.engine_on = true;
        s.engine_rpm = 1450.0;
        let e = engine_from_live(&s);
        assert!((e.rpm - 1450.0).abs() < 1e-6);
        assert_eq!(e.starter_mode, 0); // the game never reports cranking
        // Engine off -> everything zero.
        s.engine_on = false;
        let off = engine_from_live(&s);
        assert_eq!(off.rpm, 0.0);
        assert_eq!(off.torque_pct, 0);
    }

    #[test]
    fn standalone_engine_matches_the_scripted_engine() {
        // Standalone mode runs the rich SimEngine; check the deterministic parts
        // (rpm, starter) match a bare SimEngine. Torque is skipped where the
        // scripted model adds jitter (accelerating/working).
        let mut te =
            TelemetryEngine::new(SnapshotSource::with_mode(telemetry::Mode::Standalone, "/x"));
        let mut se = SimEngine::new();
        for t in [2.0, scenario::T_CRANK + 1.0, scenario::T_IDLE + 2.0] {
            let a = te.sample(Duration::from_secs_f64(t));
            let b = se.sample(Duration::from_secs_f64(t));
            assert!((a.rpm - b.rpm).abs() < 1e-6, "rpm mismatch at t={t}");
            assert_eq!(a.starter_mode, b.starter_mode, "starter mismatch at t={t}");
        }
    }
}
