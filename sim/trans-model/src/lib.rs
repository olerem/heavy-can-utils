#![no_std]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared transmission *shift + driveline model* - a MAN TipMatic-style 12-speed.
//!
//! Modelled on a MAN TGX (D15/D26/D38 + TipMatic 12-speed AMT). Two jobs, both
//! pure functions of road speed:
//!
//! 1. [`gear_for_speed`](TransModel::gear_for_speed) - the gear the box selects. A real TipMatic
//!    **skip-shifts** (it almost never runs D1->D2->D3...): pulling away it uses a launch gear and
//!    then jumps gears, a typical sequence being **D3 -> D5 -> D7 -> D9 -> D11 -> D12** (see
//!    [`USED_GEARS`]). `etc2d` shows this.
//! 2. [`driveline_rpm`](TransModel::driveline_rpm) - engine speed for that road speed and gear:
//!    `rpm = speed x k(gear)`. `eecd` uses it so the tach is coupled to speed and gear: rpm climbs
//!    to the up-shift point (~1450), drops to ~900 on each skip-shift (the 900-1400 efficiency
//!    band), and settles at ~1300 rpm in 12th at ~87 km/h - the TGX's real cruising point.
//!
//! The 12 ratios are a *representative* geometric spread (step [`RATIO_STEP`],
//! `k(1)` = [`K1`]) tuned to the published TGX endpoints, not OEM-exact figures.
//! A loaded 40 t truck would launch lower (D2/D3) and an empty one higher
//! (D4-D6); this models the documented D3 launch. Both entry points are `no_std`,
//! so a real transmission ECU or a bridge can replace the schedule.

/// Engine speed at which the box up-shifts, rpm (top of the efficiency band).
pub const UPSHIFT_RPM: f64 = 1450.0;
/// `k` for 1st gear: engine rpm per km/h. Higher gears are geometrically taller.
pub const K1: f64 = 190.0;
/// Geometric ratio step between adjacent gears.
pub const RATIO_STEP: f64 = 1.26;
/// Number of forward gears.
pub const GEARS: i8 = 12;
/// The gears the TipMatic actually engages pulling away and cruising (the skip
/// pattern): D3 launch, then +2 up to direct/overdrive top.
pub const USED_GEARS: [i8; 6] = [3, 5, 7, 9, 11, 12];
/// Below this speed the box sits in neutral (a stopped truck shows neutral).
pub const STANDSTILL_KMH: f64 = 1.0;

/// One transmission snapshot: the gears the cluster displays.
///
/// The scripted box shifts cleanly, so `selected` and `current` agree; a model
/// with clutch slip or in-progress shifts would let them differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransState {
    /// Selected gear (SPN 524): 0 = neutral, + = forward, - = reverse.
    pub selected_gear: i8,
    /// Currently engaged gear (SPN 523).
    pub current_gear: i8,
}

/// A scripted TipMatic-style 12-speed: neutral at standstill, a skip-shift
/// schedule up through [`USED_GEARS`], and the driveline speed that goes with it.
#[derive(Debug, Clone, Copy)]
pub struct TransModel {
    /// Engine speed at which the box up-shifts, rpm.
    pub upshift_rpm: f64,
    /// `k` for 1st gear, rpm per km/h.
    pub k1: f64,
    /// Geometric ratio step between gears.
    pub ratio_step: f64,
    /// Neutral-below-this speed, km/h.
    pub standstill_kmh: f64,
}

impl Default for TransModel {
    fn default() -> Self {
        Self {
            upshift_rpm: UPSHIFT_RPM,
            k1: K1,
            ratio_step: RATIO_STEP,
            standstill_kmh: STANDSTILL_KMH,
        }
    }
}

impl TransModel {
    /// A model with the default shift schedule.
    pub fn new() -> Self {
        Self::default()
    }

    /// The gear the box selects for `speed_kmh` - a pure function of speed.
    pub fn gear_for_speed(&self, speed_kmh: f64) -> TransState {
        let g = self.gear_number(speed_kmh);
        TransState {
            selected_gear: g,
            current_gear: g,
        }
    }

    /// Engine speed the driveline turns at for `speed_kmh` in the selected gear,
    /// rpm. Zero in neutral (the engine's own idle floor is applied by the
    /// caller). Rises with speed inside a gear; drops on each skip-shift.
    pub fn driveline_rpm(&self, speed_kmh: f64) -> f64 {
        let g = self.gear_number(speed_kmh);
        if g == 0 {
            0.0
        } else {
            speed_kmh * self.k_for_gear(g)
        }
    }

    /// The engaged gear for a speed: neutral below standstill, then the launch
    /// gear, up-shifting to the next *used* gear each time the driveline reaches
    /// the up-shift rpm.
    fn gear_number(&self, speed_kmh: f64) -> i8 {
        if speed_kmh < self.standstill_kmh {
            return 0;
        }
        let mut gear = USED_GEARS[0];
        for pair in USED_GEARS.windows(2) {
            let shift_speed = self.upshift_rpm / self.k_for_gear(pair[0]);
            if speed_kmh > shift_speed {
                gear = pair[1];
            } else {
                break;
            }
        }
        gear
    }

    /// `k` for a gear: rpm per km/h. 1st is `k1`; each higher gear is a factor
    /// `ratio_step` smaller.
    fn k_for_gear(&self, gear: i8) -> f64 {
        let mut k = self.k1;
        let mut g = 1;
        while g < gear {
            k /= self.ratio_step;
            g += 1;
        }
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_at_standstill() {
        let s = TransModel::new().gear_for_speed(0.0);
        assert_eq!(s.selected_gear, 0);
        assert_eq!(TransModel::new().driveline_rpm(0.0), 0.0);
    }

    #[test]
    fn launches_in_third_and_skip_shifts() {
        let m = TransModel::new();
        // Pull away in D3, then the documented D3 -> D5 -> D7 -> D9 -> D11 -> D12.
        assert_eq!(m.gear_for_speed(4.0).selected_gear, 3);
        assert_eq!(m.gear_for_speed(15.0).selected_gear, 5);
        assert_eq!(m.gear_for_speed(25.0).selected_gear, 7);
        assert_eq!(m.gear_for_speed(40.0).selected_gear, 9);
        assert_eq!(m.gear_for_speed(60.0).selected_gear, 11);
        assert_eq!(m.gear_for_speed(87.0).selected_gear, 12);
        // No even gears in this pattern.
        for speed in [4.0, 15.0, 25.0, 40.0, 60.0, 87.0] {
            assert!(USED_GEARS.contains(&m.gear_for_speed(speed).selected_gear));
        }
    }

    #[test]
    fn twelfth_gear_cruises_near_1300_rpm_at_highway_speed() {
        let m = TransModel::new();
        let rpm = m.driveline_rpm(87.0);
        assert!((1250.0..=1360.0).contains(&rpm), "cruise rpm={rpm}");
    }

    #[test]
    fn rpm_revs_toward_upshift_then_drops_on_the_skip_shift() {
        let m = TransModel::new();
        // Just before the D3->D5 up-shift the engine is near the up-shift rpm.
        let before = m.driveline_rpm(11.9); // still D3
        assert!(before > 1350.0, "before shift rpm={before}");
        // Just after, in D5, rpm has dropped toward the band floor (~900).
        let after = m.driveline_rpm(12.5); // now D5
        assert!(after < 1050.0 && after > 800.0, "after-shift rpm={after}");
    }
}
