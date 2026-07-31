// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `vdhrd`.
//!
//! The transmit loop pulls a [`DistanceSignals`] sample from a
//! [`DistanceSource`] and lets the [`Vdhr`](j1939::payloads::vdhr::Vdhr) core
//! encode it. [`TelemetryOdometer`] reads the total distance out of the shared
//! [`telemetry::TelemetrySnapshot`] - the same odometer the snapshot carries for
//! every consumer, which in the scripted day is the time integral of the very
//! road speed `ccvsd` broadcasts, so the odometer can never disagree with the
//! speedometer. A real distance sensor is still a drop-in [`DistanceSource`]; the
//! loop and encoder do not change. The seam carries kilometres, never the raw
//! SPN bytes.

use std::time::Duration;

use telemetry::SnapshotSource;

/// One odometer sample, in physical units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistanceSignals {
    /// Total vehicle distance, km (SPN 917).
    pub total_km: f32,
}

/// A source of odometer signals, sampled once per transmit tick.
pub trait DistanceSource: Send {
    /// Sample the total distance at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> DistanceSignals;
}

/// Projects the odometer out of the shared telemetry snapshot (the scripted day,
/// or a live game feed).
pub struct TelemetryOdometer {
    source: SnapshotSource,
}

impl TelemetryOdometer {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self { source }
    }
}

impl DistanceSource for TelemetryOdometer {
    fn sample(&mut self, elapsed: Duration) -> DistanceSignals {
        DistanceSignals {
            total_km: self.source.sample(elapsed).odometer_km as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use telemetry::Mode;

    use super::*;

    #[test]
    fn odometer_starts_seeded_and_grows() {
        // Standalone mode = the in-process scripted day; the file path is unused.
        let mut s = TelemetryOdometer::new(SnapshotSource::with_mode(
            Mode::Standalone,
            "/dev/shm/unused",
        ));
        let t0 = s.sample(Duration::from_secs_f64(0.0)).total_km;
        let later = s.sample(Duration::from_secs_f64(60.0)).total_km;
        assert!(
            (t0 - vehicle_model::ODOMETER_START_KM as f32).abs() < 1.0,
            "t0={t0}"
        );
        assert!(later > t0, "later={later} should exceed t0={t0}");
    }
}
