#![no_std]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared engine *plant model* for the simulator daemons.
//!
//! The single source of engine physics that separate per-PGN emitters read, so
//! their bus values stay coherent: `et1d` (ET1, coolant) and `ddd` (DD, fuel)
//! project this state, and `eecd` (EEC1) uses the starter/idle here for the
//! cranking phase.
//!
//! Note what this model does *not* own: the engine speed while **driving**. Once
//! the engine is running, its rpm is set by the driveline - road speed and the
//! engaged gear - not by a private clock, so `eecd` composes this model's idle
//! floor with [`trans_model`](../trans_model)'s `driveline_rpm`. This model only
//! provides the cranking ramp and the idle/redline limits ([`IDLE_RPM`],
//! [`REDLINE_RPM`]); above idle, speedxgear decides.
//!
//! [`EngineModel::state`] is a pure function of elapsed time (deterministic,
//! `no_std`), so a bridge or a real ECU can replace the scripted curve while
//! every consumer keeps reading an [`EngineState`]. It deals only in physical
//! units, never J1939 bytes.

use core::time::Duration;

/// Idle engine speed, rpm - the floor the engine holds when running and stopped.
/// A MAN TGX (D15/D26/D38) idles around 550-600 rpm.
pub const IDLE_RPM: f64 = 600.0;
/// Redline, rpm - the ceiling the driveline rpm is clamped to. The TGX is
/// governed around 2100-2500 rpm; rated power is at 1600-1800.
pub const REDLINE_RPM: f64 = 2300.0;
/// Seconds the starter cranks before the engine idles.
pub const CRANK_S: f64 = 2.0;

/// Coolant temperature at start-up (cold engine), degC.
pub const AMBIENT_C: f64 = 20.0;
/// Coolant temperature the warm engine asymptotes to, degC.
pub const OPERATING_C: f64 = 88.0;
/// Warm-up time constant, seconds: coolant reaches the ambient->operating
/// half-way point at `t == WARMUP_TAU_S`.
pub const WARMUP_TAU_S: f64 = 90.0;

/// Fuel level at start-up, percent.
pub const FUEL_START_PCT: f64 = 80.0;
/// Simplified constant fuel burn, percent per second (~1.2 %/min).
pub const FUEL_BURN_PCT_PER_S: f64 = 0.02;

/// Engine total hours of operation at start-up (SPN 247).
///
/// Seeded to stay consistent with the odometer: 79 619 km / 3185 h ~ 25 km/h, a
/// plausible lifetime average (highway + idle + city). Engine hours and the
/// odometer measure different things and only *partially* overlap: the counter
/// advances with *engine-running* time (not wall-clock uptime), so it tracks the
/// odometer while the truck is moving but keeps ticking through idle - air-build,
/// waiting, PTO - when the odometer is frozen. So engine hours always cover at
/// least the moving time (`hours >= moving-time`), and the gap between them is the
/// idle/PTO time; reporting both is what makes that gap visible. In the scenario
/// the engine cranks (T_CRANK) before the truck launches (T_LAUNCH), so the
/// odometer never advances on a tick where engine hours do not.
pub const ENGINE_HOURS_START: f64 = 3185.0;

/// The scripted engine's coarse phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnginePhase {
    /// Starter engaged, rpm ramping up to idle.
    Cranking,
    /// Running: at least idle; the actual rpm while driving comes from the
    /// driveline, not this model.
    Running,
}

impl EnginePhase {
    /// A short label for logging.
    pub fn label(self) -> &'static str {
        match self {
            EnginePhase::Cranking => "cranking",
            EnginePhase::Running => "running",
        }
    }
}

/// One coherent snapshot of engine physics, in physical units.
///
/// `et1d` reads `coolant_c`, `ddd` reads `fuel_pct`, `eecd` reads
/// `starter_mode`/`phase` and - during cranking only - `rpm`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineState {
    /// Coarse phase (cranking / running).
    pub phase: EnginePhase,
    /// Engine speed while cranking / at idle, rpm. Driving rpm is the
    /// driveline's job, not this field's.
    pub rpm: f64,
    /// Engine starter mode: 1 = starter active, 0 = not active.
    pub starter_mode: u8,
    /// Engine coolant temperature, degC.
    pub coolant_c: f64,
    /// Fuel level, percent (monotonically non-increasing while running).
    pub fuel_pct: f64,
    /// Engine total hours of operation (SPN 247) - the seed plus the elapsed
    /// engine-running time. Because the caller feeds this model the scenario's
    /// *engine* clock (which only runs once the engine has started), this tracks
    /// running time, not wall-clock uptime.
    pub engine_hours: f64,
}

/// A scripted engine: a short crank to idle, a coolant warm-up and a slow fuel
/// burn, all as pure functions of elapsed time.
#[derive(Debug, Clone, Copy)]
pub struct EngineModel {
    /// Idle rpm floor.
    pub idle_rpm: f64,
    /// Seconds of cranking before idle.
    pub crank_s: f64,
    /// Cold-start coolant temperature, degC.
    pub ambient_c: f64,
    /// Warm-engine coolant temperature, degC.
    pub operating_c: f64,
    /// Warm-up time constant, seconds.
    pub warmup_tau_s: f64,
    /// Fuel level at start-up, percent.
    pub fuel_start_pct: f64,
    /// Fuel burn, percent per second.
    pub fuel_burn_pct_per_s: f64,
    /// Engine total hours at start-up.
    pub engine_hours_start: f64,
}

impl Default for EngineModel {
    fn default() -> Self {
        Self {
            idle_rpm: IDLE_RPM,
            crank_s: CRANK_S,
            ambient_c: AMBIENT_C,
            operating_c: OPERATING_C,
            warmup_tau_s: WARMUP_TAU_S,
            fuel_start_pct: FUEL_START_PCT,
            fuel_burn_pct_per_s: FUEL_BURN_PCT_PER_S,
            engine_hours_start: ENGINE_HOURS_START,
        }
    }
}

impl EngineModel {
    /// A model with the default parameters.
    pub fn new() -> Self {
        Self::default()
    }

    /// The engine state at `elapsed` since start - a pure function of time.
    pub fn state(&self, elapsed: Duration) -> EngineState {
        let t = elapsed.as_secs_f64();

        let (phase, rpm, starter_mode) = if t <= self.crank_s {
            // Cranking: rpm ramps 0 -> idle over the crank window, starter active.
            (EnginePhase::Cranking, (t / self.crank_s) * self.idle_rpm, 1)
        } else {
            // Running: idle floor; driving rpm is applied by the caller.
            (EnginePhase::Running, self.idle_rpm, 0)
        };

        EngineState {
            phase,
            rpm,
            starter_mode,
            coolant_c: self.coolant_c(t),
            fuel_pct: self.fuel_pct(t),
            // Engine hours advance with running time: seed + elapsed (in hours).
            engine_hours: self.engine_hours_start + t / 3600.0,
        }
    }

    /// Saturating warm-up: ambient at `t == 0`, asymptoting toward the operating
    /// temperature. Rational (no `exp`) so it stays `no_std` without `libm`.
    fn coolant_c(&self, t: f64) -> f64 {
        self.ambient_c + (self.operating_c - self.ambient_c) * (t / (t + self.warmup_tau_s))
    }

    /// Fuel level: a simplified constant burn from the start level, clamped so it
    /// bottoms out at empty rather than going negative.
    fn fuel_pct(&self, t: f64) -> f64 {
        (self.fuel_start_pct - self.fuel_burn_pct_per_s * t).clamp(0.0, 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cranks_to_idle_with_starter_active() {
        let m = EngineModel::new();
        let mid = m.state(Duration::from_secs_f64(1.0)); // half of a 2 s crank
        assert_eq!(mid.phase, EnginePhase::Cranking);
        assert_eq!(mid.starter_mode, 1);
        assert!((mid.rpm - IDLE_RPM / 2.0).abs() < 1e-9, "rpm={}", mid.rpm);
    }

    #[test]
    fn settles_to_idle_after_cranking() {
        let m = EngineModel::new();
        let run = m.state(Duration::from_secs_f64(3.0));
        assert_eq!(run.phase, EnginePhase::Running);
        assert_eq!(run.starter_mode, 0);
        assert!((run.rpm - IDLE_RPM).abs() < 1e-9, "rpm={}", run.rpm);
    }

    #[test]
    fn coolant_starts_cold_and_warms_monotonically() {
        let m = EngineModel::new();
        let cold = m.state(Duration::from_secs_f64(0.0)).coolant_c;
        let warm = m.state(Duration::from_secs_f64(90.0)).coolant_c;
        let hot = m.state(Duration::from_secs_f64(3600.0)).coolant_c;
        assert!((cold - AMBIENT_C).abs() < 1e-9, "cold={cold}");
        assert!(
            (warm - (AMBIENT_C + OPERATING_C) / 2.0).abs() < 1e-9,
            "warm={warm}"
        );
        assert!(cold < warm && warm < hot, "{cold} < {warm} < {hot}");
        assert!(
            hot < OPERATING_C,
            "hot={hot} should stay below operating temp"
        );
    }

    #[test]
    fn engine_hours_seed_plus_running_time() {
        let m = EngineModel::new();
        let start = m.state(Duration::from_secs_f64(0.0)).engine_hours;
        assert!((start - ENGINE_HOURS_START).abs() < 1e-9, "start={start}");
        // One hour of running time adds exactly one engine hour.
        let after = m.state(Duration::from_secs_f64(3600.0)).engine_hours;
        assert!(
            (after - (ENGINE_HOURS_START + 1.0)).abs() < 1e-9,
            "after={after}"
        );
    }

    #[test]
    fn fuel_starts_full_and_only_falls() {
        let m = EngineModel::new();
        let t0 = m.state(Duration::from_secs_f64(0.0)).fuel_pct;
        let t100 = m.state(Duration::from_secs_f64(100.0)).fuel_pct;
        assert!((t0 - FUEL_START_PCT).abs() < 1e-9, "t0={t0}");
        assert!(
            (t0 - t100 - 100.0 * FUEL_BURN_PCT_PER_S).abs() < 1e-9,
            "t100={t100}"
        );
        assert_eq!(m.state(Duration::from_secs_f64(1_000_000.0)).fuel_pct, 0.0);
    }
}
