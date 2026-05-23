// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `vdhrd`.
//!
//! The transmit loop pulls a [`DistanceSignals`] sample from a
//! [`DistanceSource`] and lets the [`Vdhr`](j1939::payloads::vdhr::Vdhr) core
//! encode it. The scripted implementation [`SimOdometer`] reads the total
//! distance out of the shared [`vehicle_model::VehicleModel`] - which is the time
//! integral of the very road speed `ccvsd` broadcasts - so the odometer can
//! never disagree with the speedometer. A real distance sensor or a bridge is a
//! drop-in [`DistanceSource`]; the loop and encoder do not change. The seam
//! carries kilometres, never the raw SPN bytes.

use std::time::Duration;

use vehicle_model::VehicleModel;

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

/// Projects the odometer out of the shared [`VehicleModel`].
pub struct SimOdometer {
    model: VehicleModel,
}

impl SimOdometer {
    /// A fresh model, odometer at its seeded start reading.
    pub fn new() -> Self {
        Self {
            model: VehicleModel::new(),
        }
    }
}

impl DistanceSource for SimOdometer {
    fn sample(&mut self, elapsed: Duration) -> DistanceSignals {
        // The odometer only advances once the truck is moving (vehicle clock).
        let vehicle_local = scenario::at(elapsed).vehicle_local;
        DistanceSignals {
            total_km: self.model.state(vehicle_local).total_distance_km as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odometer_starts_seeded_and_grows() {
        let mut s = SimOdometer::new();
        let t0 = s.sample(Duration::from_secs_f64(0.0)).total_km;
        let later = s.sample(Duration::from_secs_f64(60.0)).total_km;
        assert!(
            (t0 - vehicle_model::ODOMETER_START_KM as f32).abs() < 1.0,
            "t0={t0}"
        );
        assert!(later > t0, "later={later} should exceed t0={t0}");
    }
}
