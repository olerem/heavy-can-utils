// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `etc2d`.
//!
//! The transmit loop pulls a [`GearSignals`] sample from a [`GearSource`] and
//! lets the [`Etc2`](j1939::payloads::etc2::Etc2) core encode it.
//! [`TelemetryTransmission`] reads road speed from the shared
//! [`telemetry::TelemetrySnapshot`] (the same speed `ccvsd` broadcasts and
//! `vdhrd` integrates - scripted, or a live game feed) and feeds it to the
//! [`trans_model::TransModel`] shift map to pick a gear. So the gearbox
//! up-/down-shifts always track the displayed road speed, whatever its source. A
//! real transmission ECU is still a drop-in [`GearSource`]; the loop and encoder
//! do not change. The seam carries gear numbers, never the raw SPN byte.
//!
//! Note: gear is derived from the reported speed, so it stays coherent with the
//! speedometer. Mirroring a live game's exact selected gear (which can differ
//! from a speed-derived gear) would mean carrying gear in the snapshot; that is
//! left as a future refinement.

use std::time::Duration;

use telemetry::SnapshotSource;
use trans_model::TransModel;

/// One transmission sample: the gears the cluster displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearSignals {
    /// Selected gear (SPN 524).
    pub selected_gear: i8,
    /// Currently engaged gear (SPN 523).
    pub current_gear: i8,
}

/// A source of gear signals, sampled once per transmit tick.
pub trait GearSource: Send {
    /// Sample the transmission state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> GearSignals;
}

/// Picks a gear for the shared vehicle's current road speed (from the telemetry
/// snapshot) via the shift map.
pub struct TelemetryTransmission {
    source: SnapshotSource,
    trans: TransModel,
}

impl TelemetryTransmission {
    /// Wrap a telemetry [`SnapshotSource`] (built from the `--source` selectors).
    pub fn new(source: SnapshotSource) -> Self {
        Self {
            source,
            trans: TransModel::new(),
        }
    }
}

impl GearSource for TelemetryTransmission {
    fn sample(&mut self, elapsed: Duration) -> GearSignals {
        let speed = self.source.sample(elapsed).speed_kmh as f64;
        let st = self.trans.gear_for_speed(speed);
        GearSignals {
            selected_gear: st.selected_gear,
            current_gear: st.current_gear,
        }
    }
}

#[cfg(test)]
mod tests {
    use telemetry::Mode;

    use super::*;

    #[test]
    fn neutral_until_launch_then_engages() {
        // Standalone mode = the in-process scripted day; the file path is unused.
        let mut s = TelemetryTransmission::new(SnapshotSource::with_mode(
            Mode::Standalone,
            "/dev/shm/unused",
        ));
        // During start-up the truck is parked -> neutral.
        assert_eq!(s.sample(Duration::from_secs_f64(5.0)).selected_gear, 0);
        // Well after launch it is in a forward gear.
        let moving = s.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        assert!(moving.selected_gear > 0, "gear={}", moving.selected_gear);
    }
}
