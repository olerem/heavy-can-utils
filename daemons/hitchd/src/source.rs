// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `hitchd`.
//!
//! The transmit loop pulls one [`HitchSignals`] sample from a [`HitchSource`]
//! and hands the physical values to the J1939 [`Ahr1`](j1939::payloads::ahr1::Ahr1)
//! encoder. The scripted [`SimHitch`] reads the rear-hitch position from the
//! shared working-day [`scenario`], so the hitch is raised for transport on the
//! road and only drops during the field visit - coherently with the PTO
//! (`ptod`) and the truck being stopped in the field. A real hitch controller or
//! a bridge is a drop-in [`HitchSource`]; the loop and encoder do not change. The
//! seam carries physical units (position %, work indication), never raw SPN bytes.

use std::time::Duration;

/// SPN 1873 convention: 0 % = fully lowered/grounded, 100 % = fully raised. The
/// implement is "in work" once the hitch drops below this position.
const WORK_THRESHOLD_PCT: f64 = 50.0;

const IN_WORK: u8 = 0x01;
const NOT_IN_WORK: u8 = 0x00;

/// One rear-hitch sample, in physical units, as produced by a [`HitchSource`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitchSignals {
    /// Rear hitch position (SPN 1873), 0..100 %.
    pub rear_hitch_position_pct: f64,
    /// Implement in-work indication: 1 = in work, 0 = not in work.
    pub implement_in_work: u8,
}

/// A source of rear-hitch signals, sampled once per transmit tick.
pub trait HitchSource: Send {
    /// Sample the hitch state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> HitchSignals;
}

/// Reads the rear-hitch position from the shared working-day [`scenario`].
#[derive(Default)]
pub struct SimHitch;

impl SimHitch {
    /// A fresh hitch source.
    pub fn new() -> Self {
        Self
    }
}

impl HitchSource for SimHitch {
    fn sample(&mut self, elapsed: Duration) -> HitchSignals {
        let position = scenario::at(elapsed).work.hitch_pct;
        let implement_in_work = if position < WORK_THRESHOLD_PCT {
            IN_WORK
        } else {
            NOT_IN_WORK
        };
        HitchSignals {
            rear_hitch_position_pct: position,
            implement_in_work,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_is_raised_and_not_in_work() {
        let mut h = SimHitch::new();
        // On the road just after the fuel stop: hitch raised for transport.
        let s = h.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 5.0));
        assert_eq!(s.rear_hitch_position_pct, 100.0);
        assert_eq!(s.implement_in_work, NOT_IN_WORK);
    }

    #[test]
    fn drops_and_goes_in_work_during_the_field_visit() {
        let mut h = SimHitch::new();
        // Scan the first day; the hitch must ground (below the work threshold)
        // and read in-work somewhere.
        let mut min_pos = 100.0_f64;
        let mut saw_in_work = false;
        let mut t = 0.0;
        while t < 250.0 {
            let s = h.sample(Duration::from_secs_f64(t));
            min_pos = min_pos.min(s.rear_hitch_position_pct);
            if s.implement_in_work == IN_WORK {
                saw_in_work = true;
            }
            t += 0.5;
        }
        assert!(saw_in_work, "hitch never went in-work over a day");
        assert!(min_pos < 1.0, "hitch never fully lowered: min={min_pos}");
    }
}
