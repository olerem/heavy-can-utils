// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `ddd`.
//!
//! Mirrors the other engine-CF emitters: the transmit loop pulls a
//! [`FuelSignals`] sample from a [`FuelSource`] and lets the
//! [`Dd`](j1939::payloads::dd::Dd) core encode it. [`TelemetryFuel`] reads the
//! fuel level from the shared [`telemetry::TelemetrySnapshot`] - the scripted
//! working day (tank low at dawn, draining as the truck runs, refilled at the
//! station), or a live game feed. The cluster derives the remaining litres and
//! range from this level, so wiring it makes the fuel gauge, the litres display
//! and the range all follow the same source. A real sender is still a drop-in
//! [`FuelSource`]; the loop and encoder do not change. The seam carries percent,
//! never the raw SPN byte.

use std::time::Duration;

use telemetry::SnapshotSource;

/// One fuel sample, in physical units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelSignals {
    /// Fuel level, percent (SPN 96).
    pub fuel_pct: f32,
}

/// A source of fuel signals, sampled once per transmit tick.
pub trait FuelSource: Send {
    /// Sample the fuel level at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> FuelSignals;
}

/// Reads fuel level from the shared telemetry snapshot (scripted, or a live game
/// feed).
pub struct TelemetryFuel {
    source: SnapshotSource,
}

impl TelemetryFuel {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self { source }
    }
}

impl FuelSource for TelemetryFuel {
    fn sample(&mut self, elapsed: Duration) -> FuelSignals {
        FuelSignals {
            fuel_pct: self.source.sample(elapsed).fuel_pct,
        }
    }
}

#[cfg(test)]
mod tests {
    use telemetry::Mode;

    use super::*;

    #[test]
    fn fuel_starts_low_and_falls_before_the_station() {
        // Standalone mode = the in-process scripted day; the file path is unused.
        let mut s = TelemetryFuel::new(SnapshotSource::with_mode(
            Mode::Standalone,
            "/dev/shm/unused",
        ));
        let t0 = s.sample(Duration::from_secs_f64(0.0)).fuel_pct;
        // Low at dawn.
        assert!(
            (t0 - scenario::FUEL_START_PCT as f32).abs() < 1e-3,
            "t0={t0}"
        );
        // Draining as the truck runs toward the station.
        let later = s
            .sample(Duration::from_secs_f64(scenario::T_LAUNCH + 10.0))
            .fuel_pct;
        assert!(later < t0, "later={later} should be below t0={t0}");
    }
}
