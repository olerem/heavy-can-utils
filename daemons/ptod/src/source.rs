// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `ptod`.
//!
//! The transmit loop pulls one [`PtoSignals`] sample from a [`PtoSource`] and
//! hands the physical values to the J1939 [`Pto`](j1939::payloads::pto::Pto)
//! encoder. The scripted [`SimPto`] reads the rear-PTO state from the shared
//! working-day [`scenario`], so the PTO only spins up during the field visit -
//! coherently with the hitch (`hitchd`), the work light (`cabd`) and the truck
//! actually being stopped in the field, never at highway speed. A real PTO
//! controller or a bridge is a drop-in [`PtoSource`]; the loop and encoder do
//! not change. The seam carries physical units (r/min, selector states), never
//! raw SPN bytes.

use std::time::Duration;

/// One rear-PTO sample, in physical units, as produced by a [`PtoSource`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PtoSignals {
    /// Rear PTO engagement status: 1 = engaged, 0 = disengaged.
    pub engagement_status: u8,
    /// Rear PTO output shaft speed, r/min.
    pub output_shaft_speed_rpm: f64,
    /// Rear PTO mode selector: 0 = 540 r/min.
    pub mode: u8,
    /// Rear PTO economy mode: 0 = economy disengaged.
    pub economy_mode: u8,
}

/// A source of rear-PTO signals, sampled once per transmit tick.
pub trait PtoSource: Send {
    /// Sample the PTO state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> PtoSignals;
}

/// Reads the rear-PTO state from the shared working-day [`scenario`], in standard
/// (non-economy) 540 r/min mode.
#[derive(Default)]
pub struct SimPto;

impl SimPto {
    /// A fresh PTO source.
    pub fn new() -> Self {
        Self
    }
}

impl PtoSource for SimPto {
    fn sample(&mut self, elapsed: Duration) -> PtoSignals {
        let w = scenario::at(elapsed).work;
        PtoSignals {
            engagement_status: u8::from(w.pto_engaged),
            output_shaft_speed_rpm: w.pto_speed_rpm,
            mode: 0x00,
            economy_mode: 0x00,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disengaged_off_field() {
        let mut p = SimPto::new();
        // Rolling down the road just after the fuel stop: no PTO.
        let s = p.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 5.0));
        assert_eq!(s.engagement_status, 0x00);
        assert_eq!(s.output_shaft_speed_rpm, 0.0);
    }

    #[test]
    fn engages_near_rated_during_field_work() {
        let mut p = SimPto::new();
        // Scan the first day; the PTO must engage and reach ~540 r/min somewhere.
        let mut max_rpm = 0.0_f64;
        let mut saw_engaged = false;
        let mut t = 0.0;
        while t < 250.0 {
            let s = p.sample(Duration::from_secs_f64(t));
            if s.engagement_status == 0x01 {
                saw_engaged = true;
                max_rpm = max_rpm.max(s.output_shaft_speed_rpm);
            }
            t += 0.5;
        }
        assert!(saw_engaged, "PTO never engaged over a day");
        assert!((535.0..=545.0).contains(&max_rpm), "peak PTO rpm={max_rpm}");
    }
}
