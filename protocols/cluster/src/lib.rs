// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Sans-IO instrument-cluster model: fold received J1939 + MAN proprietary
//! frames into a [`ClusterState`] the UI renders. Pure and unit-testable; the
//! tests are anchored to real frames captured from a MAN cluster
//! (github.com/mihai-demian/truck).

use j1939::payloads::air1::Air1;
use j1939::payloads::ccvs1::Ccvs1;
use j1939::payloads::dd::Dd;
use j1939::payloads::dm1::{Dm1, Dtc};
use j1939::payloads::eec1::Eec1;
use j1939::payloads::et1::Et1;
use j1939::payloads::etc2::Etc2;
use j1939::payloads::vdhr::Vdhr;
use j1939::pgn::{
    SAE_J1939_PGN_61444_EEC1, SAE_J1939_PGN_61445_ETC2, SAE_J1939_PGN_65198_AIR1,
    SAE_J1939_PGN_65217_VDHR, SAE_J1939_PGN_65226_DM1, SAE_J1939_PGN_65262_ET1,
    SAE_J1939_PGN_65265_CCVS1, SAE_J1939_PGN_65276_DD,
};
use man::pgn::{
    MAN_PGN_65441_AUX_STAT_1, MAN_PGN_65442_INDICATORS_2, MAN_PGN_65443_INDICATORS_3,
    MAN_PGN_65444_FAULTS_4,
};
use man::telltales::{AuxStat1, Faults4, Indicators2, Indicators3};

/// Standard J1939 source addresses whose diagnostics drive named warnings.
const SA_ENGINE: u8 = 0x00;
const SA_TRANSMISSION: u8 = 0x03;

/// The PGNs the cluster consumes - used to program the RX filter.
pub const CONSUMED_PGNS: [u32; 12] = [
    SAE_J1939_PGN_61444_EEC1,
    SAE_J1939_PGN_65265_CCVS1,
    SAE_J1939_PGN_65262_ET1,
    SAE_J1939_PGN_65276_DD,
    SAE_J1939_PGN_61445_ETC2,
    SAE_J1939_PGN_65198_AIR1,
    SAE_J1939_PGN_65217_VDHR,
    SAE_J1939_PGN_65226_DM1,
    MAN_PGN_65441_AUX_STAT_1,
    MAN_PGN_65442_INDICATORS_2,
    MAN_PGN_65443_INDICATORS_3,
    MAN_PGN_65444_FAULTS_4,
];

/// Number of consumed PGNs; staleness is tracked one slot per PGN.
const NUM_PGNS: usize = CONSUMED_PGNS.len();

/// Analogue-gauge readings. `None` = the source has not reported a valid value.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Gauges {
    pub engine_rpm: Option<f32>,
    pub road_speed_kmh: Option<f32>,
    pub coolant_temp_c: Option<f32>,
    pub fuel_level_pct: Option<f32>,
    pub washer_fluid_pct: Option<f32>,
    pub selected_gear: Option<i8>,
    pub current_gear: Option<i8>,
    /// Service brake air pressure, circuit 1 / circuit 2 (bar).
    pub air_primary_bar: Option<f32>,
    pub air_secondary_bar: Option<f32>,
    /// Pneumatic supply pressure (bar) - the digital readout in the tach dial.
    pub supply_pressure_bar: Option<f32>,
    /// Total vehicle distance (odometer), km.
    pub odometer_km: Option<f32>,
}

/// On/off dashboard tell-tales.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Telltales {
    pub turn_left: bool,
    pub turn_right: bool,
    pub high_beam: bool,
    pub low_beam: bool,
    pub parking_brake: bool,
    /// Displayed retarder level, 0..=6.
    pub retarder_level: u8,
    pub pto: bool,
    pub abs_tractor: bool,
    pub abs_trailer: bool,
    pub fuel_low: bool,
    pub reverse_gear: bool,
    pub emergency_off: bool,
    pub washer_fluid_low: bool,
    pub esp_failure: bool,
}

/// Diagnostic warning state derived from DM1 (per source ECU).
#[derive(Debug, Clone, Default)]
pub struct Diag {
    /// Engine DM1 asserting the red stop lamp -> "Check engine" red.
    pub check_engine_red: bool,
    pub check_engine_amber: bool,
    /// Transmission DM1 asserting the red stop lamp -> gearbox red.
    pub gearbox_red: bool,
    pub gearbox_amber: bool,
    /// Active DTCs, tagged with the source SA that reported them.
    pub dtcs: Vec<(u8, Dtc)>,
}

/// The whole cluster display state.
#[derive(Debug, Clone, Default)]
pub struct ClusterState {
    pub gauges: Gauges,
    pub telltales: Telltales,
    pub diag: Diag,
    /// Monotonic ms timestamp of the last valid frame per consumed PGN (indexed
    /// by [`CONSUMED_PGNS`]), used by [`ClusterState::expire`] to age signals.
    last_seen: [Option<u64>; NUM_PGNS],
}

/// Keep a decoded value only if it falls in a plausible operating range;
/// otherwise treat it as not-available (the source's NA/error raw code decodes
/// to an out-of-range physical value).
fn plausible(v: f64, lo: f64, hi: f64) -> Option<f32> {
    if v >= lo && v < hi {
        Some(v as f32)
    } else {
        None
    }
}

impl ClusterState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one received frame (identified by `pgn` and source address `sa`)
    /// into the state. `now_ms` is a monotonic millisecond timestamp used to
    /// track signal freshness for [`expire`](Self::expire). Unknown PGNs and
    /// unparseable frames are ignored.
    pub fn apply(&mut self, pgn: u32, sa: u8, data: &[u8], now_ms: u64) {
        if let Some(slot) = pgn_slot(pgn) {
            self.last_seen[slot] = Some(now_ms);
        }
        match pgn {
            SAE_J1939_PGN_61444_EEC1 => {
                if let Some(e) = Eec1::from_bytes(data) {
                    self.gauges.engine_rpm = plausible(e.get_engine_speed_rpm(), 0.0, 8000.0);
                }
            }
            SAE_J1939_PGN_65265_CCVS1 => {
                if let Some(c) = Ccvs1::from_bytes(data) {
                    self.gauges.road_speed_kmh = plausible(c.get_vehicle_speed_kmh(), 0.0, 250.0);
                }
            }
            SAE_J1939_PGN_65262_ET1 => {
                if let Some(t) = Et1::from_bytes(data) {
                    self.gauges.coolant_temp_c = t.get_coolant_temp_c();
                }
            }
            SAE_J1939_PGN_65276_DD => {
                if let Some(d) = Dd::from_bytes(data) {
                    self.gauges.fuel_level_pct = d.get_fuel_level_pct();
                    self.gauges.washer_fluid_pct = d.get_washer_fluid_pct();
                }
            }
            SAE_J1939_PGN_61445_ETC2 => {
                if let Some(g) = Etc2::from_bytes(data) {
                    self.gauges.selected_gear = g.get_selected_gear();
                    self.gauges.current_gear = g.get_current_gear();
                }
            }
            SAE_J1939_PGN_65198_AIR1 => {
                if let Some(a) = Air1::from_bytes(data) {
                    self.gauges.air_primary_bar = a.get_service_brake_circuit1_bar();
                    self.gauges.air_secondary_bar = a.get_service_brake_circuit2_bar();
                    self.gauges.supply_pressure_bar = a.get_pneumatic_supply_bar();
                }
            }
            SAE_J1939_PGN_65217_VDHR => {
                if let Some(v) = Vdhr::from_bytes(data) {
                    self.gauges.odometer_km = v.get_total_distance_km();
                }
            }
            SAE_J1939_PGN_65226_DM1 => self.apply_dm1(sa, data),
            MAN_PGN_65441_AUX_STAT_1 => {
                if let Some(a) = AuxStat1::from_bytes(data) {
                    self.telltales.fuel_low = a.fuel_low.is_on();
                    self.telltales.reverse_gear = a.reverse_gear.is_on();
                    self.telltales.emergency_off = a.emergency_off.is_on();
                }
            }
            MAN_PGN_65442_INDICATORS_2 => {
                if let Some(i) = Indicators2::from_bytes(data) {
                    self.telltales.parking_brake = i.parking_brake.is_on();
                    self.telltales.retarder_level = i.retarder_level;
                    self.telltales.pto = i.pto1.is_on() || i.pto2.is_on() || i.pto3.is_on();
                    self.telltales.abs_tractor = i.abs_tractor.is_on();
                    self.telltales.abs_trailer = i.abs_trailer.is_on();
                    self.telltales.washer_fluid_low = i.washer_fluid_low.is_on();
                }
            }
            MAN_PGN_65443_INDICATORS_3 => {
                if let Some(i) = Indicators3::from_bytes(data) {
                    self.telltales.turn_left = i.turn_left.is_on();
                    self.telltales.turn_right = i.turn_right.is_on();
                    self.telltales.high_beam = i.high_beam.is_on();
                    self.telltales.low_beam = i.low_beam.is_on();
                }
            }
            MAN_PGN_65444_FAULTS_4 => {
                if let Some(f) = Faults4::from_bytes(data) {
                    self.telltales.esp_failure = f.esp_failure.is_on();
                }
            }
            _ => {}
        }
    }

    fn apply_dm1(&mut self, sa: u8, data: &[u8]) {
        let Some(dm1) = Dm1::from_bytes(data) else {
            return;
        };
        let red = dm1.get_red_stop_lamp_status() == 1;
        let amber = dm1.get_amber_warning_lamp_status() == 1;
        match sa {
            SA_ENGINE => {
                self.diag.check_engine_red = red;
                self.diag.check_engine_amber = amber;
            }
            SA_TRANSMISSION => {
                self.diag.gearbox_red = red;
                self.diag.gearbox_amber = amber;
            }
            _ => {}
        }
        // A DM1 is a full snapshot of one ECU's active faults; replace this
        // source's prior DTCs with the current set.
        self.diag.dtcs.retain(|(s, _)| *s != sa);
        for d in dm1.dtcs {
            self.diag.dtcs.push((sa, d));
        }
    }

    /// Revert stale signals to unavailable. Call once per render pass with a
    /// monotonic millisecond timestamp. A PGN whose last valid frame is older
    /// than its timeout has the display fields it drives cleared, so a source
    /// that goes silent blanks its gauges/tell-tales instead of freezing at the
    /// last reading. The odometer is a cumulative total and is never aged.
    pub fn expire(&mut self, now_ms: u64) {
        for (slot, &pgn) in CONSUMED_PGNS.iter().enumerate() {
            let Some(seen) = self.last_seen[slot] else {
                continue; // never seen: already at the unavailable default
            };
            if now_ms.saturating_sub(seen) > pgn_timeout_ms(pgn) {
                self.clear_pgn(pgn);
                self.last_seen[slot] = None;
            }
        }
    }

    /// Reset the display fields driven by `pgn` to their unavailable defaults.
    /// Mirrors the assignments in [`apply`](Self::apply). The odometer (VDHR) is
    /// intentionally omitted - a real cluster retains the total distance.
    fn clear_pgn(&mut self, pgn: u32) {
        match pgn {
            SAE_J1939_PGN_61444_EEC1 => self.gauges.engine_rpm = None,
            SAE_J1939_PGN_65265_CCVS1 => self.gauges.road_speed_kmh = None,
            SAE_J1939_PGN_65262_ET1 => self.gauges.coolant_temp_c = None,
            SAE_J1939_PGN_65276_DD => {
                self.gauges.fuel_level_pct = None;
                self.gauges.washer_fluid_pct = None;
            }
            SAE_J1939_PGN_61445_ETC2 => {
                self.gauges.selected_gear = None;
                self.gauges.current_gear = None;
            }
            SAE_J1939_PGN_65198_AIR1 => {
                self.gauges.air_primary_bar = None;
                self.gauges.air_secondary_bar = None;
                self.gauges.supply_pressure_bar = None;
            }
            SAE_J1939_PGN_65217_VDHR => {} // odometer is a retained total
            SAE_J1939_PGN_65226_DM1 => self.diag = Diag::default(),
            MAN_PGN_65441_AUX_STAT_1 => {
                self.telltales.fuel_low = false;
                self.telltales.reverse_gear = false;
                self.telltales.emergency_off = false;
            }
            MAN_PGN_65442_INDICATORS_2 => {
                self.telltales.parking_brake = false;
                self.telltales.retarder_level = 0;
                self.telltales.pto = false;
                self.telltales.abs_tractor = false;
                self.telltales.abs_trailer = false;
                self.telltales.washer_fluid_low = false;
            }
            MAN_PGN_65443_INDICATORS_3 => {
                self.telltales.turn_left = false;
                self.telltales.turn_right = false;
                self.telltales.high_beam = false;
                self.telltales.low_beam = false;
            }
            MAN_PGN_65444_FAULTS_4 => self.telltales.esp_failure = false,
            _ => {}
        }
    }
}

/// The staleness slot for a consumed PGN, or `None` if it is not consumed.
fn pgn_slot(pgn: u32) -> Option<usize> {
    CONSUMED_PGNS.iter().position(|&p| p == pgn)
}

/// Per-PGN staleness timeout in milliseconds, roughly 3x the source's broadcast
/// period. The MAN proprietary tell-tale PGNs have no documented rate, so they
/// get a generous window.
fn pgn_timeout_ms(pgn: u32) -> u64 {
    match pgn {
        SAE_J1939_PGN_61444_EEC1 => 150,  // 50 ms period
        SAE_J1939_PGN_65265_CCVS1 => 300, // 100 ms
        SAE_J1939_PGN_61445_ETC2 => 300,  // 100 ms
        SAE_J1939_PGN_65198_AIR1 => 1500, // 500 ms
        SAE_J1939_PGN_65262_ET1 => 3000,  // 1000 ms
        SAE_J1939_PGN_65276_DD => 3000,   // 1000 ms
        SAE_J1939_PGN_65226_DM1 => 3000,  // 1000 ms
        _ => 3000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse "AABBCC.." (16 hex chars) into 8 bytes.
    fn h(s: &str) -> [u8; 8] {
        let mut out = [0u8; 8];
        for (i, byte) in out.iter_mut().enumerate() {
            let hi = (s.as_bytes()[i * 2] as char).to_digit(16).unwrap() as u8;
            let lo = (s.as_bytes()[i * 2 + 1] as char).to_digit(16).unwrap() as u8;
            *byte = (hi << 4) | lo;
        }
        out
    }

    #[test]
    #[allow(clippy::cognitive_complexity)] // a long, flat list of asserts
    fn folds_a_captured_parked_truck_snapshot() {
        // A one-cycle slice of real frames (github.com/mihai-demian/truck).
        let mut st = ClusterState::new();
        st.apply(SAE_J1939_PGN_61444_EEC1, 0x00, &h("F17DFF0000FFF0FF"), 0); // rpm 0
        st.apply(SAE_J1939_PGN_65265_CCVS1, 0x00, &h("C300000400001F00"), 0); // 0 km/h
        st.apply(SAE_J1939_PGN_65262_ET1, 0x00, &h("28FF1F22FFFFFFFF"), 0); // coolant 0 C
        st.apply(SAE_J1939_PGN_65276_DD, 0x21, &h("FFE310FFFFFFFFFF"), 0); // fuel ~90.8%
        st.apply(SAE_J1939_PGN_61445_ETC2, 0x03, &h("7DFFFF7D20202020"), 0); // neutral
        st.apply(SAE_J1939_PGN_65198_AIR1, 0x30, &h("FFFF7171FFFFFFFF"), 0); // 9.04 bar
        st.apply(SAE_J1939_PGN_65217_VDHR, 0xEE, &h("53FAF20000000000"), 0); // ~79619 km
        st.apply(SAE_J1939_PGN_65226_DM1, 0x00, &h("00FF000000000000"), 0); // no faults
        st.apply(MAN_PGN_65443_INDICATORS_3, 0x21, &h("F0CFF4FFFFFFFFFF"), 0); // low beam
        st.apply(MAN_PGN_65442_INDICATORS_2, 0x21, &h("FFFFCCFFFFFFFFF0"), 0); // park brk off
        st.apply(MAN_PGN_65441_AUX_STAT_1, 0x21, &h("CFFFFFFFFFFFFFFF"), 0); // fuel not low

        assert_eq!(st.gauges.engine_rpm, Some(0.0));
        assert_eq!(st.gauges.road_speed_kmh, Some(0.0));
        assert_eq!(st.gauges.coolant_temp_c, Some(0.0));
        assert!((st.gauges.fuel_level_pct.unwrap() - 90.8).abs() < 0.5);
        assert_eq!(st.gauges.selected_gear, Some(0));
        assert!((st.gauges.air_primary_bar.unwrap() - 9.04).abs() < 0.01);
        assert!((st.gauges.air_secondary_bar.unwrap() - 9.04).abs() < 0.01);
        // Supply-pressure byte is not available in this capture (tach LCD blank).
        assert_eq!(st.gauges.supply_pressure_bar, None);
        assert!((st.gauges.odometer_km.unwrap() - 79_619.0).abs() < 1.0);
        assert!(st.telltales.low_beam);
        assert!(!st.telltales.high_beam);
        assert!(!st.telltales.turn_left && !st.telltales.turn_right);
        assert!(!st.telltales.parking_brake);
        assert!(!st.telltales.fuel_low);
        assert!(!st.diag.check_engine_red);
        assert!(st.diag.dtcs.is_empty());
    }

    #[test]
    fn cab_emitter_frames_light_the_cluster() {
        // The frames hcan-cabd builds from its cab state (through the man
        // encoders) must light the tell-tales the cluster decodes - the
        // end-to-end contract between the body-controller emitter and the
        // display. SA 0x21 is the body controller (MAN_SA_BODY_CONTROLLER).
        use man::telltales::Lamp;
        let on = Lamp::On;
        let mut st = ClusterState::new();

        // Transport: both head-lamp beams on, brake released.
        let ind3 = Indicators3 {
            high_beam: on,
            low_beam: on,
            ..Default::default()
        };
        st.apply(MAN_PGN_65443_INDICATORS_3, 0x21, &ind3.to_bytes(), 0);
        assert!(st.telltales.high_beam && st.telltales.low_beam);
        assert!(!st.telltales.turn_left && !st.telltales.turn_right);

        // Turning: left turn signal on, high beam now off (this frame).
        let ind3 = Indicators3 {
            turn_left: on,
            low_beam: on,
            ..Default::default()
        };
        st.apply(MAN_PGN_65443_INDICATORS_3, 0x21, &ind3.to_bytes(), 0);
        assert!(st.telltales.turn_left && !st.telltales.turn_right);
        assert!(!st.telltales.high_beam);

        // Braking: retarder engaged at level 3.
        let ind2 = Indicators2 {
            retarder_level: 3,
            ..Default::default()
        };
        st.apply(MAN_PGN_65442_INDICATORS_2, 0x21, &ind2.to_bytes(), 0);
        assert_eq!(st.telltales.retarder_level, 3);

        // Field work: parking brake set, PTO engaged, fuel low.
        let ind2 = Indicators2 {
            parking_brake: on,
            pto1: on,
            ..Default::default()
        };
        st.apply(MAN_PGN_65442_INDICATORS_2, 0x21, &ind2.to_bytes(), 0);
        let aux1 = AuxStat1 {
            fuel_low: on,
            ..Default::default()
        };
        st.apply(MAN_PGN_65441_AUX_STAT_1, 0x21, &aux1.to_bytes(), 0);
        assert!(st.telltales.parking_brake && st.telltales.pto && st.telltales.fuel_low);
    }

    #[test]
    fn engine_dm1_red_stop_lights_check_engine() {
        // README: an engine DM1 with the red-stop bit lights "Check engine" red.
        let mut st = ClusterState::new();
        // lamp_status byte: red-stop = 01 at bits 5-6 -> 0x10; one DTC.
        st.apply(
            SAE_J1939_PGN_65226_DM1,
            SA_ENGINE,
            &h("10FF9C040A010000"),
            0,
        );
        assert!(st.diag.check_engine_red);
        assert_eq!(st.diag.dtcs.len(), 1);
        // A later healthy DM1 clears it.
        st.apply(
            SAE_J1939_PGN_65226_DM1,
            SA_ENGINE,
            &h("00FF000000000000"),
            0,
        );
        assert!(!st.diag.check_engine_red);
        assert!(st.diag.dtcs.is_empty());
    }

    #[test]
    fn not_available_gauges_stay_none() {
        let mut st = ClusterState::new();
        st.apply(SAE_J1939_PGN_61444_EEC1, 0x00, &h("FFFFFFFFFFFFFFFF"), 0); // rpm NA
        st.apply(SAE_J1939_PGN_65262_ET1, 0x00, &h("FFFFFFFFFFFFFFFF"), 0); // coolant NA
        assert_eq!(st.gauges.engine_rpm, None);
        assert_eq!(st.gauges.coolant_temp_c, None);
    }

    #[test]
    fn live_signal_ages_out_when_source_goes_silent() {
        let mut st = ClusterState::new();
        st.apply(SAE_J1939_PGN_61444_EEC1, 0x00, &h("F17DFF0000FFF0FF"), 0); // rpm 0
        assert_eq!(st.gauges.engine_rpm, Some(0.0));
        // Within the EEC1 timeout (150 ms): still shown.
        st.expire(100);
        assert_eq!(st.gauges.engine_rpm, Some(0.0));
        // Past the timeout: reverts to unavailable.
        st.expire(200);
        assert_eq!(st.gauges.engine_rpm, None);
    }

    #[test]
    fn refreshing_a_signal_resets_its_staleness() {
        let mut st = ClusterState::new();
        st.apply(SAE_J1939_PGN_61444_EEC1, 0x00, &h("F17DFF0000FFF0FF"), 0);
        // A new frame at t=140 keeps it alive past the original t=150 deadline.
        st.apply(SAE_J1939_PGN_61444_EEC1, 0x00, &h("F17DFF0000FFF0FF"), 140);
        st.expire(200);
        assert_eq!(st.gauges.engine_rpm, Some(0.0));
    }

    #[test]
    fn odometer_is_retained_after_vdhr_stops() {
        let mut st = ClusterState::new();
        st.apply(SAE_J1939_PGN_65217_VDHR, 0xEE, &h("53FAF20000000000"), 0);
        let odo = st.gauges.odometer_km;
        assert!(odo.is_some());
        // Long after VDHR goes silent the cumulative total is still shown.
        st.expire(60_000);
        assert_eq!(st.gauges.odometer_km, odo);
    }

    #[test]
    fn telltale_reverts_off_when_source_goes_silent() {
        let mut st = ClusterState::new();
        st.apply(MAN_PGN_65443_INDICATORS_3, 0x21, &h("F0CFF4FFFFFFFFFF"), 0); // low beam
        assert!(st.telltales.low_beam);
        st.expire(4000); // past the 3000 ms MAN window
        assert!(!st.telltales.low_beam);
    }
}
