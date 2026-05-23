// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `ddd`.
//!
//! Mirrors the other engine-CF emitters: the transmit loop pulls a
//! [`FuelSignals`] sample from a [`FuelSource`] and lets the
//! [`Dd`](j1939::payloads::dd::Dd) core encode it. The scripted implementation
//! [`SimEngineFuel`] reads the fuel level straight from the shared working-day
//! [`scenario`], which starts the tank low, drains it as the truck runs, and
//! refills it at the fuel station - so the gauge, the low-fuel lamp (cabd) and
//! the refuel event all agree. A real sender or a bridge is a drop-in
//! [`FuelSource`]; the loop and encoder do not change. The seam carries percent,
//! never the raw SPN byte.

use std::time::Duration;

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

/// Reads fuel level from the shared working-day [`scenario`].
#[derive(Default)]
pub struct SimEngineFuel;

impl SimEngineFuel {
    /// A fresh fuel source.
    pub fn new() -> Self {
        Self
    }
}

impl FuelSource for SimEngineFuel {
    fn sample(&mut self, elapsed: Duration) -> FuelSignals {
        FuelSignals {
            fuel_pct: scenario::at(elapsed).fuel_pct as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuel_starts_low_and_falls_before_the_station() {
        let mut s = SimEngineFuel::new();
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
