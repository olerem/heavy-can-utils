// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `air1d`.
//!
//! Same shape as the other emitters, reading the **brake** model: the transmit
//! loop pulls a [`PressureSignals`] sample from a [`PressureSource`] and lets the
//! [`Air1`](j1939::payloads::air1::Air1) core encode it. The scripted
//! implementation [`SimBrakes`] projects reservoir pressures out of the shared
//! [`brake_model::BrakeModel`]. A real EBS or a bridge is a drop-in
//! [`PressureSource`]; the loop and encoder do not change. The seam carries bar,
//! never the raw SPN byte.

use std::time::Duration;

use brake_model::BrakeModel;
use telemetry::{SnapshotSource, Source};

/// One brake-system sample, in physical units (bar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressureSignals {
    /// Pneumatic supply / wet-tank pressure (SPN 46).
    pub supply_bar: f32,
    /// Service-brake air pressure, circuit 1 (SPN 1087).
    pub circuit1_bar: f32,
    /// Service-brake air pressure, circuit 2 (SPN 1088).
    pub circuit2_bar: f32,
}

/// A source of brake-pressure signals, sampled once per transmit tick.
pub trait PressureSource: Send {
    /// Sample the brake system at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> PressureSignals;
}

/// Projects reservoir pressures out of the shared [`BrakeModel`].
pub struct SimBrakes {
    model: BrakeModel,
}

impl SimBrakes {
    /// A fresh model, reservoirs leaked down at start-up.
    pub fn new() -> Self {
        Self {
            model: BrakeModel::new(),
        }
    }
}

impl PressureSource for SimBrakes {
    fn sample(&mut self, elapsed: Duration) -> PressureSignals {
        // The compressor is engine-driven: air only charges on the scenario's
        // air clock, which starts when the engine idles (static before that).
        let st = self.model.state(scenario::at(elapsed).air_local);
        PressureSignals {
            supply_bar: st.supply_bar as f32,
            circuit1_bar: st.circuit1_bar as f32,
            circuit2_bar: st.circuit2_bar as f32,
        }
    }
}

/// Drives the reservoir pressures from the shared telemetry seam: the live game
/// feed when present, otherwise the scripted [`SimBrakes`]. The game exposes a
/// single air-tank pressure, so all three reservoirs report it (a dual-circuit
/// split has no game source).
pub struct TelemetryBrakes {
    source: SnapshotSource,
    scripted: SimBrakes,
}

impl TelemetryBrakes {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self {
            source,
            scripted: SimBrakes::new(),
        }
    }
}

impl PressureSource for TelemetryBrakes {
    fn sample(&mut self, elapsed: Duration) -> PressureSignals {
        let snap = self.source.sample(elapsed);
        match snap.source {
            Source::Scs => {
                let bar = snap.air_pressure_bar;
                PressureSignals {
                    supply_bar: bar,
                    circuit1_bar: bar,
                    circuit2_bar: bar,
                }
            }
            Source::Scripted => self.scripted.sample(elapsed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_matches_the_scripted_brakes() {
        use telemetry::Mode;
        let mut tb =
            TelemetryBrakes::new(SnapshotSource::with_mode(Mode::Standalone, "/dev/shm/x"));
        let mut sc = SimBrakes::new();
        for t in [0.0, 100.0, 300.0] {
            let a = tb.sample(Duration::from_secs_f64(t));
            let b = sc.sample(Duration::from_secs_f64(t));
            assert_eq!(a, b, "mismatch at t={t}");
        }
    }

    #[test]
    fn reservoirs_charge_over_time() {
        let mut s = SimBrakes::new();
        let early = s.sample(Duration::from_secs_f64(0.0));
        let late = s.sample(Duration::from_secs_f64(300.0));
        assert!(
            late.supply_bar > early.supply_bar,
            "{} !> {}",
            late.supply_bar,
            early.supply_bar
        );
        assert!(late.circuit1_bar > early.circuit1_bar);
    }
}
