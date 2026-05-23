// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `hoursd`.
//!
//! The transmit loop pulls an [`HoursSignals`] sample from an [`HoursSource`] and
//! lets the [`Hours`](j1939::payloads::hours::Hours) core encode it. The scripted
//! [`SimEngineHours`] reads the engine total hours out of the shared
//! [`engine_model::EngineModel`] via the **scenario engine clock** - which only
//! advances once the engine has started - so the counter tracks engine-running
//! time, not wall-clock uptime (it does not move during preheat or with the
//! engine off). A real ECU or a bridge is a drop-in [`HoursSource`]; the loop and
//! encoder do not change. The seam carries hours, never the raw SPN bytes.

use std::time::Duration;

use engine_model::EngineModel;

/// One engine-hours sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoursSignals {
    /// Engine total hours of operation (SPN 247).
    pub engine_hours: f32,
}

/// A source of engine-hours signals, sampled once per transmit tick.
pub trait HoursSource: Send {
    /// Sample the engine hours at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> HoursSignals;
}

/// Projects engine hours out of the shared [`EngineModel`], on the scenario's
/// engine clock (running time).
pub struct SimEngineHours {
    model: EngineModel,
}

impl SimEngineHours {
    /// A fresh model, hours at the seeded start reading.
    pub fn new() -> Self {
        Self {
            model: EngineModel::new(),
        }
    }
}

impl HoursSource for SimEngineHours {
    fn sample(&mut self, elapsed: Duration) -> HoursSignals {
        // Only the engine's running clock counts - zero before the engine starts.
        let engine_local = scenario::at(elapsed).engine_local.unwrap_or(Duration::ZERO);
        HoursSignals {
            engine_hours: self.model.state(engine_local).engine_hours as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_hold_before_start_then_advance_with_running_time() {
        let mut s = SimEngineHours::new();
        // During preheat (engine off) hours sit at the seed.
        let pre = s.sample(Duration::from_secs_f64(2.0)).engine_hours;
        assert!(
            (pre - engine_model::ENGINE_HOURS_START as f32).abs() < 1e-3,
            "pre={pre}"
        );
        // Long after start they have advanced.
        let later = s
            .sample(Duration::from_secs_f64(scenario::T_CRANK + 7200.0))
            .engine_hours;
        assert!(later > pre, "later={later} should exceed pre={pre}");
    }
}
