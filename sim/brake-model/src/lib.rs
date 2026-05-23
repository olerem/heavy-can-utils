#![no_std]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared brake/air *plant model* for the simulator daemons.
//!
//! The plant model for the **EBS / brake Controller Function**, sibling to
//! [`engine_model`](../engine_model) and [`trans_model`](../trans_model). It is
//! the single source of air-reservoir pressure that brake-CF emitters read
//! (today just `air1d`), so those emitters stay coherent by sharing one
//! deterministic [`BrakeState`] keyed on elapsed time.
//!
//! It models a compressor charging the reservoirs from a leaked-down start
//! toward the governor cut-out pressure. The wet-tank (pneumatic supply) charges
//! fastest; the two downstream service-brake circuits fill a little slower
//! through their protection valves, so early on supply leads the circuits and
//! all three converge on the governed pressure - the shape a cluster shows while
//! a parked truck builds air.
//!
//! [`BrakeModel::state`] is a pure function of time (`no_std`, no clock of its
//! own), so a real EBS or a bridge can replace the scripted charge curve while
//! every consumer keeps reading a [`BrakeState`].

use core::time::Duration;

/// Wet-tank (supply) pressure at start-up after overnight leak-down, bar.
pub const SUPPLY_START_BAR: f64 = 6.5;
/// Service-circuit pressure at start-up, bar (downstream of the supply).
pub const CIRCUIT_START_BAR: f64 = 5.5;
/// Compressor governor cut-out pressure, bar (all reservoirs asymptote here).
pub const GOVERNED_BAR: f64 = 10.5;
/// Wet-tank charge time constant, seconds.
pub const SUPPLY_TAU_S: f64 = 30.0;
/// Service-circuit charge time constant, seconds (slower than the wet tank).
pub const CIRCUIT_TAU_S: f64 = 55.0;

/// One brake-system snapshot: the pressures the cluster shows, in bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrakeState {
    /// Pneumatic supply / wet-tank pressure (SPN 46).
    pub supply_bar: f64,
    /// Service-brake air pressure, circuit 1 (SPN 1087).
    pub circuit1_bar: f64,
    /// Service-brake air pressure, circuit 2 (SPN 1088).
    pub circuit2_bar: f64,
}

/// A scripted air system: reservoirs charge from a leaked-down start toward the
/// governor cut-out pressure.
#[derive(Debug, Clone, Copy)]
pub struct BrakeModel {
    /// Wet-tank pressure at start-up, bar.
    pub supply_start_bar: f64,
    /// Service-circuit pressure at start-up, bar.
    pub circuit_start_bar: f64,
    /// Governor cut-out pressure, bar.
    pub governed_bar: f64,
    /// Wet-tank charge time constant, seconds.
    pub supply_tau_s: f64,
    /// Service-circuit charge time constant, seconds.
    pub circuit_tau_s: f64,
}

impl Default for BrakeModel {
    fn default() -> Self {
        Self {
            supply_start_bar: SUPPLY_START_BAR,
            circuit_start_bar: CIRCUIT_START_BAR,
            governed_bar: GOVERNED_BAR,
            supply_tau_s: SUPPLY_TAU_S,
            circuit_tau_s: CIRCUIT_TAU_S,
        }
    }
}

impl BrakeModel {
    /// A model with the default charge parameters.
    pub fn new() -> Self {
        Self::default()
    }

    /// The brake-system state at `elapsed` since start - a pure function of time.
    pub fn state(&self, elapsed: Duration) -> BrakeState {
        let t = elapsed.as_secs_f64();
        let circuit = self.charge(self.circuit_start_bar, self.circuit_tau_s, t);
        BrakeState {
            supply_bar: self.charge(self.supply_start_bar, self.supply_tau_s, t),
            circuit1_bar: circuit,
            circuit2_bar: circuit,
        }
    }

    /// Saturating charge: `start` at `t == 0`, asymptoting toward the governed
    /// pressure. Rational (no `exp`) so it stays `no_std` without `libm`.
    fn charge(&self, start: f64, tau: f64, t: f64) -> f64 {
        start + (self.governed_bar - start) * (t / (t + tau))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_leaked_down() {
        let s = BrakeModel::new().state(Duration::from_secs_f64(0.0));
        assert!(
            (s.supply_bar - SUPPLY_START_BAR).abs() < 1e-9,
            "supply={}",
            s.supply_bar
        );
        assert!(
            (s.circuit1_bar - CIRCUIT_START_BAR).abs() < 1e-9,
            "c1={}",
            s.circuit1_bar
        );
    }

    #[test]
    fn supply_leads_circuits_while_charging() {
        let s = BrakeModel::new().state(Duration::from_secs_f64(20.0));
        // Wet tank charges faster than the downstream circuits.
        assert!(
            s.supply_bar > s.circuit1_bar,
            "supply={} c1={}",
            s.supply_bar,
            s.circuit1_bar
        );
        assert_eq!(s.circuit1_bar, s.circuit2_bar);
    }

    #[test]
    fn all_reservoirs_charge_toward_the_governor() {
        let m = BrakeModel::new();
        let early = m.state(Duration::from_secs_f64(5.0));
        let late = m.state(Duration::from_secs_f64(600.0));
        assert!(late.supply_bar > early.supply_bar);
        assert!(late.circuit1_bar > early.circuit1_bar);
        assert!(late.supply_bar < GOVERNED_BAR && late.circuit1_bar < GOVERNED_BAR);
    }
}
