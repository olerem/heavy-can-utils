// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `ccvsd`.
//!
//! The transmit loop pulls a [`SpeedSignals`] sample from a [`SpeedSource`] and
//! lets the [`Ccvs1`](j1939::payloads::ccvs1::Ccvs1) core encode the road speed
//! (and derive the brake/clutch discretes from the phase). [`TelemetrySpeed`]
//! projects that sample out of the shared [`telemetry::TelemetrySnapshot`], so
//! the speed is whatever the selected telemetry source reports - the in-process
//! scripted day, or the provider daemon's live feed - and it is the *same* speed
//! `vdhrd` integrates for the odometer and `etc2d` reads for its gear. A real
//! speed sensor is still a drop-in [`SpeedSource`]; the loop and encoder do not
//! change. The seam carries km/h, never the raw SPN bytes.

use std::time::Duration;

use telemetry::SnapshotSource;
use vehicle_model::MotionPhase;

/// One vehicle-speed sample: the road speed and the motion phase that drives the
/// CCVS1 brake/clutch discretes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedSignals {
    /// Road speed, km/h (SPN 84).
    pub speed_kmh: f32,
    /// Coarse motion phase (parked / accelerating / braking / ...).
    pub phase: MotionPhase,
}

/// A source of vehicle-speed signals, sampled once per transmit tick.
pub trait SpeedSource: Send {
    /// Sample the vehicle state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> SpeedSignals;
}

/// Projects road speed + phase out of the shared telemetry snapshot.
pub struct TelemetrySpeed {
    source: SnapshotSource,
}

impl TelemetrySpeed {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self { source }
    }
}

impl SpeedSource for TelemetrySpeed {
    fn sample(&mut self, elapsed: Duration) -> SpeedSignals {
        let snap = self.source.sample(elapsed);
        SpeedSignals {
            speed_kmh: snap.speed_kmh,
            phase: snap.phase,
        }
    }
}

#[cfg(test)]
mod tests {
    use telemetry::Mode;

    use super::*;

    #[test]
    fn parked_until_launch_then_moving() {
        // Standalone mode = the in-process scripted day; the file path is unused.
        let mut s = TelemetrySpeed::new(SnapshotSource::with_mode(
            Mode::Standalone,
            "/dev/shm/unused",
        ));
        // Before launch (during start-up) the truck is parked, speed 0.
        let parked = s.sample(Duration::from_secs_f64(5.0));
        assert_eq!(parked.phase, MotionPhase::Parked);
        assert_eq!(parked.speed_kmh, 0.0);
        // Once launched and accelerating into town, it is moving.
        let moving = s.sample(Duration::from_secs_f64(18.0));
        assert_eq!(moving.phase, MotionPhase::Accelerating);
        assert!(moving.speed_kmh > 0.0);
    }
}
