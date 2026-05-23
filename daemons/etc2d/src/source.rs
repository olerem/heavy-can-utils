// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `etc2d`.
//!
//! The transmit loop pulls a [`GearSignals`] sample from a [`GearSource`] and
//! lets the [`Etc2`](j1939::payloads::etc2::Etc2) core encode it. The scripted
//! implementation [`SimTransmission`] *composes two shared models*: it reads road
//! speed from the [`vehicle_model::VehicleModel`] (the same speed `ccvsd`
//! broadcasts and `vdhrd` integrates) and feeds it to the
//! [`trans_model::TransModel`] shift map to pick a gear. So the gearbox
//! up-/down-shifts track the drive cycle coherently across CFs. A real
//! transmission ECU or a bridge is a drop-in [`GearSource`]; the loop and encoder
//! do not change. The seam carries gear numbers, never the raw SPN byte.

use std::time::Duration;

use trans_model::TransModel;
use vehicle_model::VehicleModel;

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

/// Picks a gear for the shared vehicle's current road speed.
pub struct SimTransmission {
    vehicle: VehicleModel,
    trans: TransModel,
}

impl SimTransmission {
    /// A fresh pair of models (vehicle kinematics + shift map).
    pub fn new() -> Self {
        Self {
            vehicle: VehicleModel::new(),
            trans: TransModel::new(),
        }
    }
}

impl GearSource for SimTransmission {
    fn sample(&mut self, elapsed: Duration) -> GearSignals {
        // Neutral until the scenario launches the truck (vehicle clock parked).
        let speed = self
            .vehicle
            .state(scenario::at(elapsed).vehicle_local)
            .road_speed_kmh;
        let st = self.trans.gear_for_speed(speed);
        GearSignals {
            selected_gear: st.selected_gear,
            current_gear: st.current_gear,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_until_launch_then_engages() {
        let mut s = SimTransmission::new();
        // During start-up the truck is parked -> neutral.
        assert_eq!(s.sample(Duration::from_secs_f64(5.0)).selected_gear, 0);
        // Well after launch it is in a forward gear.
        let moving = s.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        assert!(moving.selected_gear > 0, "gear={}", moving.selected_gear);
    }
}
