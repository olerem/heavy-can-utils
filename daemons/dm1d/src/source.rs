// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Signal-source seam for `dm1d`.
//!
//! The transmit loop pulls one [`DiagSignals`] sample from a [`DiagSource`] and
//! encodes the lamp state and active DTCs into a J1939
//! [`Dm1`](j1939::payloads::dm1::Dm1). The scripted [`SimDiag`] reads the
//! diagnostic state from the shared working-day [`scenario`]: the truck is
//! healthy all day and an amber trouble code trips mid-field-work, then clears -
//! a diagnostic *event* tied to the day, not a free-running lamp cycle. A real
//! diagnostic engine or a bridge is a drop-in [`DiagSource`]; the loop and
//! encoder do not change. The seam carries the logical fault set, never raw DM1
//! bytes.

use std::time::Duration;

use j1939::payloads::dm1::Dtc;

/// One diagnostic sample: the lamp state plus the active DTCs, as produced by a
/// [`DiagSource`].
#[derive(Debug, Clone)]
pub struct DiagSignals {
    /// Malfunction Indicator Lamp on.
    pub mil_on: bool,
    /// MIL fast-flashing (2 Hz) rather than solid.
    pub mil_flash_fast: bool,
    /// Active diagnostic trouble codes.
    pub dtcs: Vec<Dtc>,
}

/// A source of diagnostic signals, sampled once per transmit tick.
pub trait DiagSource: Send {
    /// Sample the diagnostic state at `elapsed` since the daemon started.
    fn sample(&mut self, elapsed: Duration) -> DiagSignals;
}

/// Reads the diagnostic state from the shared working-day [`scenario`].
pub struct SimDiag {
    /// Last emitted fault, for one-shot transition logging.
    fault: Option<scenario::Fault>,
}

impl SimDiag {
    /// A fresh diagnostic source.
    pub fn new() -> Self {
        Self { fault: None }
    }
}

impl Default for SimDiag {
    fn default() -> Self {
        Self::new()
    }
}

impl DiagSource for SimDiag {
    fn sample(&mut self, elapsed: Duration) -> DiagSignals {
        let fault = scenario::at(elapsed).fault;
        let signals = match fault {
            scenario::Fault::None => DiagSignals {
                mil_on: false,
                mil_flash_fast: false,
                dtcs: Vec::new(),
            },
            // Amber warning, MIL solid: an engine sensor fault (SPN 190 / FMI 0).
            scenario::Fault::Amber => DiagSignals {
                mil_on: true,
                mil_flash_fast: false,
                dtcs: vec![Dtc {
                    spn: 190,
                    fmi: 0,
                    occurrence_count: 1,
                }],
            },
        };

        if self.fault != Some(fault) {
            log::debug!("diagnostic fault -> {:?}", fault);
            self.fault = Some(fault);
        }

        signals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_off_field() {
        let mut d = SimDiag::new();
        // Rolling down the road just after the fuel stop: no fault.
        let s = d.sample(Duration::from_secs_f64(scenario::T_LAUNCH + 5.0));
        assert!(!s.mil_on);
        assert!(s.dtcs.is_empty());
    }

    #[test]
    fn a_fault_trips_during_the_day() {
        let mut d = SimDiag::new();
        // Scan the first day; a single amber DTC must trip somewhere.
        let mut saw_fault = false;
        let mut t = 0.0;
        while t < 250.0 {
            let s = d.sample(Duration::from_secs_f64(t));
            if s.mil_on {
                saw_fault = true;
                assert!(!s.mil_flash_fast);
                assert_eq!(s.dtcs.len(), 1);
                assert_eq!(s.dtcs[0].spn, 190);
            }
            t += 0.5;
        }
        assert!(saw_fault, "no fault tripped over a day");
    }
}
