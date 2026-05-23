// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `ccvsd`.
//!
//! The transmit loop pulls a [`SpeedSignals`] sample from a [`SpeedSource`] and
//! lets the [`Ccvs1`](j1939::payloads::ccvs1::Ccvs1) core encode the road speed
//! (and derive the brake/clutch discretes from the phase). The scripted
//! implementation [`SimVehicle`] projects speed + phase out of the shared
//! [`vehicle_model::VehicleModel`] - the *same* model `vdhrd` integrates for the
//! odometer and `etc2d` reads for its gear, so speed, distance and gear can
//! never disagree. A real speed sensor or a bridge is a drop-in [`SpeedSource`];
//! the loop and encoder do not change. The seam carries km/h, never the raw SPN
//! bytes.

use std::time::Duration;

use vehicle_model::{MotionPhase, VehicleModel};

/// One vehicle-speed sample: the road speed and the motion phase that drives the
/// CCVS1 brake/clutch discretes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedSignals {
    /// Road speed, km/h (SPN 84).
    pub speed_kmh: f32,
    /// Coarse motion phase (parked / accelerating / braking).
    pub phase: MotionPhase,
}

/// A source of vehicle-speed signals, sampled once per transmit tick.
pub trait SpeedSource: Send {
    /// Sample the vehicle state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> SpeedSignals;
}

/// Projects road speed + phase out of the shared [`VehicleModel`].
pub struct SimVehicle {
    model: VehicleModel,
}

impl SimVehicle {
    /// A fresh model, starting parked.
    pub fn new() -> Self {
        Self {
            model: VehicleModel::new(),
        }
    }
}

impl SpeedSource for SimVehicle {
    fn sample(&mut self, elapsed: Duration) -> SpeedSignals {
        // The truck stays parked until the scenario launches it (air up, in gear).
        let st = self.model.state(scenario::at(elapsed).vehicle_local);
        SpeedSignals {
            speed_kmh: st.road_speed_kmh as f32,
            phase: st.phase,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parked_until_launch_then_moving() {
        let mut s = SimVehicle::new();
        // Before launch (during start-up) the truck is parked, speed 0.
        let parked = s.sample(Duration::from_secs_f64(5.0));
        assert_eq!(parked.phase, MotionPhase::Parked);
        assert_eq!(parked.speed_kmh, 0.0);
        // Well after launch it is accelerating.
        let moving = s.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 5.0));
        assert_eq!(moving.phase, MotionPhase::Accelerating);
        assert!(moving.speed_kmh > 0.0);
    }
}
