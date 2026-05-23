// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Inbound aggregation: fold powertrain-bus (and a couple of ISOBUS) frames into
//! the [`TractorState`] model. Everything here is pure state mutation (no IO), so
//! the parse-and-aggregate logic is unit-testable frame by frame.

use heavy_can_core::j1939_socket::J1939Addr;
use iso11783::payloads::gbsd::Gbsd;
use iso11783::payloads::maintain_power::MaintainPower;
use iso11783::payloads::wbsd::Wbsd;
use iso11783::pgn::{
    ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED, ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
    ISO_11783_PGN_65089_LIGHTING_CMD, ISO_11783_PGN_65096_WBSD, ISO_11783_PGN_65097_GBSD,
};
use j1939::payloads::ahr1::Ahr1;
use j1939::payloads::ccvs1::Ccvs1;
use j1939::payloads::eec1::Eec1;
use j1939::payloads::pto::Pto;
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_61444_EEC1,
    SAE_J1939_PGN_65265_CCVS1,
};

use crate::tecu::state::TractorState;

/// Route a powertrain-bus frame to the handler that folds it into `st`. Frames
/// shorter than a full 8-byte payload, or for a PGN the TECU does not aggregate,
/// are logged and dropped.
pub(super) fn dispatch_pt_bus_frame(addr: &J1939Addr, buf: &[u8], n: usize, st: &mut TractorState) {
    log::trace!(
        "RX PT Bus: PGN {} len {} SA=0x{:02X} data: {:02X?}",
        addr.pgn,
        n,
        addr.addr,
        &buf[..n]
    );
    let data = &buf[..n];
    match addr.pgn {
        SAE_J1939_PGN_61444_EEC1 if n >= 8 => apply_eec1(data, addr, st),
        SAE_J1939_PGN_65265_CCVS1 if n >= 8 => apply_ccvs1(data, addr, st),
        ISO_11783_PGN_65091_REAR_PTO if n >= 8 => apply_pto(data, addr, st),
        ISO_11783_PGN_65093_AHR1 if n >= 8 => apply_ahr1(data, addr, st),
        ISO_11783_PGN_65096_WBSD if n >= 8 => apply_wbsd(data, addr, st),
        ISO_11783_PGN_65097_GBSD if n >= 8 => apply_gbsd(data, addr, st),
        ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED if n >= 8 => {
            st.aux_valve0_estimated.copy_from_slice(&data[..8]);
        }
        ISO_11783_PGN_65056_AUX_VALVE0_MEASURED if n >= 8 => {
            st.aux_valve0_measured.copy_from_slice(&data[..8]);
        }
        ISO_11783_PGN_65089_LIGHTING_CMD if n >= 8 => apply_lighting_cmd(data, addr, st),
        _ => {
            log::debug!(
                "RX PT Bus: Unhandled PGN {} from SA=0x{:02X}",
                addr.pgn,
                addr.addr
            );
        }
    }
}

/// Log that a powertrain PGN failed to parse. Shared by the per-PGN handlers so
/// the parse-or-log shape stays uniform.
fn log_pt_parse_failure(pgn: &str, addr: &J1939Addr) {
    log::debug!(
        "RX PT Bus: {pgn} from SA=0x{:02X} failed to parse",
        addr.addr
    );
}

fn apply_eec1(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(eec1) = Eec1::from_bytes(data) else {
        return log_pt_parse_failure("EEC1", addr);
    };
    let rpm = eec1.get_engine_speed_rpm() as f32;
    log::debug!(
        "RX PT Bus: EEC1 from SA=0x{:02X} processed rpm={}",
        addr.addr,
        rpm
    );
    // Keep an out-of-range or not-available speed as NaN so guard-on-emit
    // re-broadcasts it as NA (valid range 0..8031.875 rpm).
    st.engine_speed_rpm = if (0.0..=8_031.875).contains(&rpm) {
        rpm
    } else {
        f32::NAN
    };
}

fn apply_ccvs1(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(ccvs1) = Ccvs1::from_bytes(data) else {
        return log_pt_parse_failure("CCVS1", addr);
    };
    let kmh = ccvs1.get_vehicle_speed_kmh() as f32;
    log::debug!(
        "RX PT Bus: CCVS1 from SA=0x{:02X} processed kmh={}",
        addr.addr,
        kmh
    );
    st.wheel_speed_kmh = kmh;
    st.wheel_distance_m += (kmh / 3.6) * 0.1; // CCVS1 is 100ms
}

fn apply_pto(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(pto) = Pto::from_bytes(data) else {
        return log_pt_parse_failure("PTO", addr);
    };
    // Keep an out-of-range or not-available speed as NaN so guard-on-emit
    // re-broadcasts it as NA (valid range 0..8031.875 rpm).
    let speed = pto.get_rear_pto_output_shaft_speed();
    st.pto_speed_rpm = if (0.0..=8_031.875).contains(&speed) {
        speed as f32
    } else {
        f32::NAN
    };
    st.pto_engaged = pto.get_rear_pto_engagement_status();
    log::debug!("RX PT Bus: PTO from SA=0x{:02X} processed", addr.addr);
}

fn apply_ahr1(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(ahr1) = Ahr1::from_bytes(data) else {
        return log_pt_parse_failure("AHR1", addr);
    };
    // Keep an out-of-range or not-available position as NaN so it re-broadcasts
    // as NA (valid range 0..100 %).
    let pos = ahr1.get_rear_hitch_position();
    st.hitch_position = if (0.0..=100.0).contains(&pos) {
        pos as f32
    } else {
        f32::NAN
    };
    st.hitch_in_work = ahr1.get_implement_in_work_indication();
    // Draft/force are optional: a raw value outside the data range is a
    // not-available/error code, kept as NaN so it re-broadcasts as NA.
    let draft = ahr1.get_rear_draft();
    st.hitch_draft_n = if (-320_000.0..=322_550.0).contains(&draft) {
        draft as f32
    } else {
        f32::NAN
    };
    let force = ahr1.get_rear_nominal_lower_link_force();
    st.hitch_nominal_force_pct = if (-100.0..=100.0).contains(&force) {
        force as f32
    } else {
        f32::NAN
    };
    log::debug!("RX PT Bus: AHR1 from SA=0x{:02X} processed", addr.addr);
}

fn apply_wbsd(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(wbsd) = Wbsd::from_bytes(data) else {
        return log_pt_parse_failure("WBSD", addr);
    };
    // Key switch state rides in WBSD byte 8 (ISO 11783-7 A.11).
    st.key_switch = wbsd.get_key_switch_state();
    st.wheel_direction = wbsd.get_direction();
    log::debug!("RX PT Bus: WBSD from SA=0x{:02X} processed", addr.addr);
}

/// Aggregate a ground-based speed/distance source (a radar/GNSS sensor's GBSD)
/// from the powertrain bus. The TECU forwards the sensor's values; it does not
/// synthesise a ground speed when no sensor is present.
fn apply_gbsd(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(gbsd) = Gbsd::from_bytes(data) else {
        return log_pt_parse_failure("GBSD", addr);
    };
    st.ground_speed_kmh = gbsd.get_speed_kmh();
    st.ground_distance_m = gbsd.get_distance_m();
    st.ground_direction = gbsd.get_direction();
    log::debug!("RX PT Bus: GBSD from SA=0x{:02X} processed", addr.addr);
}

fn apply_lighting_cmd(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    // Store the full command verbatim (all 32 B.18 lamp fields) so every lamp is
    // forwarded, not just a decoded subset.
    st.lighting.copy_from_slice(&data[..8]);
    log::debug!(
        "RX PT Bus: LIGHTING_CMD from SA=0x{:02X} processed",
        addr.addr
    );
}

/// Honour a Maintain Power request (65095, B.4) from an implement: record the
/// requested ECU/actuator power maintenance so the tractor keeps power alive
/// after key-off. Driving the actual power hold (via `pdmd`) is a follow-up;
/// here the TECU tracks and logs the request.
pub(super) fn apply_maintain_power(data: &[u8], addr: &J1939Addr, st: &mut TractorState) {
    let Some(mp) = MaintainPower::from_bytes(data) else {
        log::debug!(
            "RX ISO Bus: MAINTAIN_POWER from SA=0x{:02X} failed to parse",
            addr.addr
        );
        return;
    };
    st.maintain_ecu_power_req = mp.get_maintain_ecu_power();
    st.maintain_actuator_power_req = mp.get_maintain_actuator_power();
    log::info!(
        "RX ISO Bus: Maintain Power from SA=0x{:02X} — ECU={} actuator={}",
        addr.addr,
        st.maintain_ecu_power_req,
        st.maintain_actuator_power_req
    );
}

#[cfg(test)]
mod tests {
    use heavy_can_core::j1939_socket::J1939_NO_NAME;
    use iso11783::pgn::ISO_11783_PGN_65095_MAINTAIN_POWER;
    use j1939::address::SAE_J1939_ADDR_ENGINE_1;

    use super::*;

    /// A powertrain-bus source address for the given PGN (ifindex/SA irrelevant to
    /// the aggregation logic - only used for log lines).
    fn pt_addr(pgn: u32) -> J1939Addr {
        J1939Addr::new(0, pgn)
            .with_address(SAE_J1939_ADDR_ENGINE_1)
            .with_name(J1939_NO_NAME)
    }

    #[test]
    fn eec1_aggregates_engine_speed() {
        let mut e = Eec1::new();
        e.set_engine_speed_rpm(1000.0);
        let mut st = TractorState::default();
        apply_eec1(&e.to_bytes(), &pt_addr(SAE_J1939_PGN_61444_EEC1), &mut st);
        assert!(
            (st.engine_speed_rpm - 1000.0).abs() < 0.2,
            "engine {}",
            st.engine_speed_rpm
        );
    }

    #[test]
    fn ccvs1_aggregates_speed_and_accumulates_distance() {
        let mut c = Ccvs1::new();
        c.set_vehicle_speed_kmh(36.0); // 36 km/h = 10 m/s
        let mut st = TractorState::default();
        apply_ccvs1(&c.to_bytes(), &pt_addr(SAE_J1939_PGN_65265_CCVS1), &mut st);
        assert!((st.wheel_speed_kmh - 36.0).abs() < 0.1);
        // (36 / 3.6) * 0.1 s = 1.0 m accumulated over one 100 ms CCVS1 period.
        assert!(
            (st.wheel_distance_m - 1.0).abs() < 0.05,
            "distance {}",
            st.wheel_distance_m
        );
    }

    #[test]
    fn pto_aggregates_speed_and_engagement() {
        let mut p = Pto::new();
        p.set_rear_pto_output_shaft_speed(540.0);
        p.set_rear_pto_engagement_status(1);
        let mut st = TractorState::default();
        apply_pto(
            &p.to_bytes(),
            &pt_addr(ISO_11783_PGN_65091_REAR_PTO),
            &mut st,
        );
        assert!((st.pto_speed_rpm - 540.0).abs() < 1.0);
        assert_eq!(st.pto_engaged, 1);
    }

    #[test]
    fn ahr1_aggregates_hitch() {
        let mut a = Ahr1::new();
        a.set_rear_hitch_position(50.0);
        a.set_implement_in_work_indication(1);
        let mut st = TractorState::default();
        apply_ahr1(&a.to_bytes(), &pt_addr(ISO_11783_PGN_65093_AHR1), &mut st);
        assert!((st.hitch_position - 50.0).abs() < 0.5);
        assert_eq!(st.hitch_in_work, 1);
    }

    #[test]
    fn wbsd_aggregates_key_switch() {
        let mut w = Wbsd::new();
        w.set_key_switch_state(1);
        let mut st = TractorState::default();
        apply_wbsd(&w.to_bytes(), &pt_addr(ISO_11783_PGN_65096_WBSD), &mut st);
        assert_eq!(st.key_switch, 1);
    }

    #[test]
    fn gbsd_aggregates_ground_speed_and_distance() {
        let mut g = Gbsd::new();
        g.set_speed_kmh(9.5);
        g.set_distance_m(1234.0);
        let mut st = TractorState::default();
        apply_gbsd(&g.to_bytes(), &pt_addr(ISO_11783_PGN_65097_GBSD), &mut st);
        assert!(
            (st.ground_speed_kmh - 9.5).abs() < 0.01,
            "speed {}",
            st.ground_speed_kmh
        );
        assert!((st.ground_distance_m - 1234.0).abs() < 0.01);
    }

    #[test]
    fn lighting_cmd_stored_verbatim() {
        use j1939::payloads::lighting_cmd::{Lamp, LightingCmd};
        // A command touching lamps across the whole map (incl. byte 1/8 that the
        // old named subset never covered) must be stored byte-for-byte.
        let mut l = LightingCmd::new();
        l.set_lamp(Lamp::HighBeamHeadlights, 1);
        l.set_left_turn_signal_lights(1);
        l.set_lamp(Lamp::ImplementRearWork, 1);
        let mut st = TractorState::default();
        apply_lighting_cmd(
            &l.to_bytes(),
            &pt_addr(ISO_11783_PGN_65089_LIGHTING_CMD),
            &mut st,
        );
        assert_eq!(st.lighting, l.to_bytes());
    }

    #[test]
    fn dispatch_routes_by_pgn_and_ignores_unknown() {
        let mut st = TractorState::default();

        // An unhandled PGN leaves the state untouched (engine speed still NaN NA).
        dispatch_pt_bus_frame(&pt_addr(0x1234), &[0u8; 8], 8, &mut st);
        assert!(st.engine_speed_rpm.is_nan());

        // A known PGN routes to the matching handler.
        let mut e = Eec1::new();
        e.set_engine_speed_rpm(800.0);
        dispatch_pt_bus_frame(
            &pt_addr(SAE_J1939_PGN_61444_EEC1),
            &e.to_bytes(),
            8,
            &mut st,
        );
        assert!((st.engine_speed_rpm - 800.0).abs() < 0.2);
    }

    #[test]
    fn dispatch_ignores_short_frames() {
        let mut st = TractorState::default();
        // EEC1 PGN but only 4 bytes: the `n >= 8` guard rejects it.
        dispatch_pt_bus_frame(&pt_addr(SAE_J1939_PGN_61444_EEC1), &[0u8; 8], 4, &mut st);
        assert!(st.engine_speed_rpm.is_nan());
    }

    #[test]
    fn apply_maintain_power_records_the_request() {
        let mut m = MaintainPower::new();
        m.set_maintain_ecu_power(1); // 2 s more ECU power
        m.set_maintain_actuator_power(0); // no actuator power
        let mut st = TractorState::default();
        apply_maintain_power(
            &m.to_bytes(),
            &pt_addr(ISO_11783_PGN_65095_MAINTAIN_POWER),
            &mut st,
        );
        assert_eq!(st.maintain_ecu_power_req, 1);
        assert_eq!(st.maintain_actuator_power_req, 0);
    }
}
