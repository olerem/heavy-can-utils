// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `et1d`.
//!
//! Mirrors `eecd`'s seam: the transmit loop pulls a [`TempSignals`] sample from
//! a [`TempSource`] and lets the [`Et1`](j1939::payloads::et1::Et1) core encode
//! it. The scripted implementation [`SimEngineTemp`] projects coolant out of the
//! shared [`engine_model::EngineModel`] - the *same* model `eecd` reads for rpm -
//! so the temperature gauge and the tach on a cluster stay coherent. A real
//! sensor or a bridge is a drop-in [`TempSource`]; the loop and encoder do not
//! change. The seam carries degC, never the raw SPN byte.

use std::time::Duration;

use engine_model::EngineModel;
use telemetry::{SnapshotSource, Source};

/// One engine-temperature sample, in physical units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempSignals {
    /// Engine coolant temperature, degC (SPN 110).
    pub coolant_c: f32,
}

/// A source of engine-temperature signals, sampled once per transmit tick.
pub trait TempSource: Send {
    /// Sample the engine temperature at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> TempSignals;
}

/// Projects coolant temperature out of the shared [`EngineModel`].
pub struct SimEngineTemp {
    model: EngineModel,
}

impl SimEngineTemp {
    /// A fresh model, starting cold at ambient.
    pub fn new() -> Self {
        Self {
            model: EngineModel::new(),
        }
    }
}

impl TempSource for SimEngineTemp {
    fn sample(&mut self, elapsed: Duration) -> TempSignals {
        // Coolant only warms once the engine is running (scenario engine clock);
        // before that it sits at ambient.
        let engine_local = scenario::at(elapsed).engine_local.unwrap_or(Duration::ZERO);
        TempSignals {
            coolant_c: self.model.state(engine_local).coolant_c as f32,
        }
    }
}

/// Drives the coolant temperature from the shared telemetry seam: the live game
/// feed when present, otherwise the scripted [`SimEngineTemp`].
pub struct TelemetryEngineTemp {
    source: SnapshotSource,
    scripted: SimEngineTemp,
}

impl TelemetryEngineTemp {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self {
            source,
            scripted: SimEngineTemp::new(),
        }
    }
}

impl TempSource for TelemetryEngineTemp {
    fn sample(&mut self, elapsed: Duration) -> TempSignals {
        let snap = self.source.sample(elapsed);
        match snap.source {
            Source::Scs => TempSignals {
                coolant_c: snap.coolant_temp_c,
            },
            Source::Scripted => self.scripted.sample(elapsed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_matches_the_scripted_temp() {
        use telemetry::Mode;
        let mut te =
            TelemetryEngineTemp::new(SnapshotSource::with_mode(Mode::Standalone, "/dev/shm/x"));
        let mut sc = SimEngineTemp::new();
        for t in [0.0, 300.0, 600.0] {
            let a = te.sample(Duration::from_secs_f64(t)).coolant_c;
            let b = sc.sample(Duration::from_secs_f64(t)).coolant_c;
            assert!((a - b).abs() < 1e-6, "mismatch at t={t}: {a} vs {b}");
        }
    }

    #[test]
    fn coolant_starts_cold_and_warms() {
        let mut s = SimEngineTemp::new();
        let cold = s.sample(Duration::from_secs_f64(0.0)).coolant_c;
        let warm = s.sample(Duration::from_secs_f64(600.0)).coolant_c;
        assert!(
            (cold - engine_model::AMBIENT_C as f32).abs() < 1e-3,
            "cold={cold}"
        );
        assert!(warm > cold, "warm={warm} should exceed cold={cold}");
    }
}
