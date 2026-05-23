// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Outbound broadcast building: project the aggregated [`TractorState`] into the
//! set of ISOBUS frames the TECU emits every 100 ms. [`build_broadcast_frames`]
//! is pure (state + a time/date payload in, `(PGN, priority, bytes)` tuples out),
//! so the state->packet mapping and per-PGN priorities are testable without IO.

use heavy_can_core::j1939::timedate_from_system_time;
use iso11783::payloads::gbsd::Gbsd;
use iso11783::payloads::language::LanguageCommand;
use iso11783::payloads::wbsd::Wbsd;
use iso11783::pgn::{
    ISO_11783_PGN_65039_LANGUAGE, ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
    ISO_11783_PGN_65056_AUX_VALVE0_MEASURED, ISO_11783_PGN_65089_LIGHTING_CMD,
    ISO_11783_PGN_65096_WBSD, ISO_11783_PGN_65097_GBSD,
};
use iso11783::priority::{
    ISO_11783_PRIO_65039_LANGUAGE, ISO_11783_PRIO_65040_AUX_VALVE0_ESTIMATED,
    ISO_11783_PRIO_65056_AUX_VALVE0_MEASURED, ISO_11783_PRIO_65089_LIGHTING_CMD,
    ISO_11783_PRIO_65096_WBSD, ISO_11783_PRIO_65097_GBSD,
};
use j1939::payloads::ahr1::Ahr1;
use j1939::payloads::eec1::Eec1;
use j1939::payloads::pto::Pto;
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_61444_EEC1,
    SAE_J1939_PGN_65254_TIME_DATE,
};
use j1939::priority::{
    ISO_11783_PRIO_65091_REAR_PTO, ISO_11783_PRIO_65093_AHR1, SAE_J1939_PRIO_61444_EEC1,
    SAE_J1939_PRIO_65254_TIME_DATE,
};

use crate::tecu::state::TractorState;

/// One aggregated-state broadcast: its PGN, its default priority, and its payload.
pub(super) type BroadcastFrame = (u32, u8, [u8; 8]);

/// The current time/date as a Time/Date (65254) payload, from the system clock.
pub(super) fn now_time_date() -> [u8; 8] {
    timedate_from_system_time().to_bytes()
}

/// Build the stored Language Command from the configured code, with metric
/// European defaults for the number/date/time/units formats.
pub(super) fn build_language(code: [u8; 2]) -> LanguageCommand {
    let mut lc = LanguageCommand::new();
    lc.set_language_code(code);
    lc.set_decimal_symbol(0); // comma
    lc.set_time_format(0); // 24 h
    lc.set_date_format(0); // ddmmyyyy
    lc.set_distance_units(0); // metric
    lc
}

/// Build the aggregated-state broadcast frames as `(PGN, priority, payload)`
/// tuples. Pure: no IO, so the state -> packet mapping and per-PGN priority are
/// testable. All go out every call (100 ms).
pub(super) fn build_broadcast_frames(st: &TractorState, time_date: [u8; 8]) -> Vec<BroadcastFrame> {
    let mut frames = Vec::with_capacity(6);

    // C2-2: time and date (J1939-71 65254), built from the system clock by the
    // caller and passed in so this stays a pure function of its inputs.
    frames.push((
        SAE_J1939_PGN_65254_TIME_DATE,
        SAE_J1939_PRIO_65254_TIME_DATE,
        time_date,
    ));

    // C1-3: forward the aggregated engine speed to the implement bus (EEC1,
    // ISO 11783-8 / SAE J1939-71). The other EEC1 fields stay "not available".
    let mut eec1 = Eec1::new();
    if st.engine_speed_rpm.is_finite() {
        eec1.set_engine_speed_rpm(st.engine_speed_rpm as f64);
    }
    frames.push((
        SAE_J1939_PGN_61444_EEC1,
        SAE_J1939_PRIO_61444_EEC1,
        eec1.to_bytes(),
    ));

    let mut wbsd = Wbsd::new();
    wbsd.set_speed_kmh(st.wheel_speed_kmh);
    wbsd.set_distance_m(st.wheel_distance_m);
    // Key switch state rides in WBSD byte 8 (ISO 11783-7 A.11).
    wbsd.set_key_switch_state(st.key_switch);
    // C2-1: wheel-based direction (A.10), WBSD byte 8 bits 1-2.
    wbsd.set_direction(st.wheel_direction);
    // C1-2: advertise the max time of tractor power in WBSD byte 7 (A.12) when
    // configured; otherwise leave the 0xFF "not available" default.
    if st.max_power_time_min <= 250 {
        wbsd.set_max_time_of_tractor_power_min(st.max_power_time_min);
    }
    frames.push((
        ISO_11783_PGN_65096_WBSD,
        ISO_11783_PRIO_65096_WBSD,
        wbsd.to_bytes(),
    ));

    // C1-1: ground-based speed/distance. Only populated when a ground-speed
    // source has been seen on the PT bus; otherwise the payload stays "not
    // available". Ground speed is never inferred from the wheel speed.
    let mut gbsd = Gbsd::new();
    if st.ground_speed_kmh.is_finite() {
        gbsd.set_speed_kmh(st.ground_speed_kmh);
        gbsd.set_distance_m(st.ground_distance_m);
    }
    // C2-1: ground-based direction (A.7), GBSD byte 8 bits 1-2.
    gbsd.set_direction(st.ground_direction);
    frames.push((
        ISO_11783_PGN_65097_GBSD,
        ISO_11783_PRIO_65097_GBSD,
        gbsd.to_bytes(),
    ));

    // C1-4: the stored language/units parameters (low-rate config; broadcast
    // here for simplicity and answered on request).
    frames.push((
        ISO_11783_PGN_65039_LANGUAGE,
        ISO_11783_PRIO_65039_LANGUAGE,
        st.language.to_bytes(),
    ));

    let mut ahr1 = Ahr1::new();
    if st.hitch_position.is_finite() {
        ahr1.set_rear_hitch_position(st.hitch_position as f64);
    }
    ahr1.set_implement_in_work_indication(st.hitch_in_work);
    // Only populate draft/force when known; otherwise leave the payload's
    // 0xFF/0xFFFF "not available" default in place.
    if st.hitch_draft_n.is_finite() {
        ahr1.set_rear_draft(st.hitch_draft_n as f64);
    }
    if st.hitch_nominal_force_pct.is_finite() {
        ahr1.set_rear_nominal_lower_link_force(st.hitch_nominal_force_pct as f64);
    }
    frames.push((
        ISO_11783_PGN_65093_AHR1,
        ISO_11783_PRIO_65093_AHR1,
        ahr1.to_bytes(),
    ));

    let mut pto = Pto::new();
    if st.pto_speed_rpm.is_finite() {
        pto.set_rear_pto_output_shaft_speed(st.pto_speed_rpm as f64);
    }
    pto.set_rear_pto_engagement_status(st.pto_engaged);
    frames.push((
        ISO_11783_PGN_65091_REAR_PTO,
        ISO_11783_PRIO_65091_REAR_PTO,
        pto.to_bytes(),
    ));

    // C2-4: aux valve 0 estimated (B.11) and measured (B.12) flow, forwarded.
    frames.push((
        ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
        ISO_11783_PRIO_65040_AUX_VALVE0_ESTIMATED,
        st.aux_valve0_estimated,
    ));
    frames.push((
        ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
        ISO_11783_PRIO_65056_AUX_VALVE0_MEASURED,
        st.aux_valve0_measured,
    ));

    // C2-3: broadcast only the lighting command (65089), verbatim (all 32 B.18
    // fields). LightingData (65088) is a lighting-controller-to-tractor response
    // sent only when requested (ISO 11783-7 B.19, "As requested"), not a tractor
    // broadcast, so the TECU does not emit it here; it stays request-answerable
    // (see facilities).
    frames.push((
        ISO_11783_PGN_65089_LIGHTING_CMD,
        ISO_11783_PRIO_65089_LIGHTING_CMD,
        st.lighting,
    ));

    frames
}

#[cfg(test)]
mod tests {
    use iso11783::pgn::ISO_11783_PGN_65088_LIGHTING_DATA;

    use super::*;

    /// A fixed Time/Date payload for the pure `build_broadcast_frames` tests
    /// (the real value comes from the system clock at broadcast/request time).
    const TEST_TD: [u8; 8] = [0xFF; 8];

    #[test]
    fn broadcast_frames_have_expected_pgns() {
        let pgns: Vec<u32> = build_broadcast_frames(&TractorState::default(), TEST_TD)
            .iter()
            .map(|(p, _, _)| *p)
            .collect();
        assert_eq!(
            pgns,
            vec![
                SAE_J1939_PGN_65254_TIME_DATE,
                SAE_J1939_PGN_61444_EEC1,
                ISO_11783_PGN_65096_WBSD,
                ISO_11783_PGN_65097_GBSD,
                ISO_11783_PGN_65039_LANGUAGE,
                ISO_11783_PGN_65093_AHR1,
                ISO_11783_PGN_65091_REAR_PTO,
                ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
                ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
                ISO_11783_PGN_65089_LIGHTING_CMD,
            ]
        );
    }

    #[test]
    fn broadcast_wbsd_reflects_state_speed() {
        let st = TractorState {
            wheel_speed_kmh: 12.5,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, wbsd_bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65096_WBSD)
            .expect("WBSD frame present");
        let wbsd = Wbsd::from_bytes(wbsd_bytes).expect("WBSD decodes");
        assert!((wbsd.get_speed_kmh() - 12.5).abs() < 0.1);
    }

    #[test]
    fn broadcast_ahr1_carries_draft_and_force_when_known() {
        let st = TractorState {
            hitch_draft_n: 12_000.0,
            hitch_nominal_force_pct: 40.0,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65093_AHR1)
            .expect("AHR1 frame present");
        let ahr1 = Ahr1::from_bytes(bytes).expect("AHR1 decodes");
        assert!((ahr1.get_rear_draft() - 12_000.0).abs() < 10.0);
        assert!((ahr1.get_rear_nominal_lower_link_force() - 40.0).abs() < 0.8);
    }

    #[test]
    fn broadcast_ahr1_draft_force_default_not_available() {
        // Default state has NaN draft/force, so the payload stays at its
        // 0xFF/0xFFFF "not available" default.
        let frames = build_broadcast_frames(&TractorState::default(), TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65093_AHR1)
            .expect("AHR1 frame present");
        assert_eq!(bytes[2], 0xFF); // force byte 3
        assert_eq!([bytes[3], bytes[4]], [0xFF, 0xFF]); // draft bytes 4-5
    }

    #[test]
    fn lighting_command_forwarded_verbatim_and_data_not_broadcast() {
        // A full command with the high beam on (byte 1) and a data-request in
        // byte 8 bits 1-2 is forwarded verbatim on 65089. LightingData (65088) is
        // a controller-to-tractor response sent only when requested (ISO 11783-7
        // B.19), so the TECU must not broadcast it.
        let mut lighting = [0xFFu8; 8];
        lighting[0] = 0b0111_1111; // high beam = 01 (byte 1 bits 7-8)
        lighting[7] = 0b1111_1101; // byte 8 bits 1-2 = 01 (data request)
        let st = TractorState {
            lighting,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let cmd = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65089_LIGHTING_CMD)
            .expect("command present")
            .2;
        assert_eq!(cmd, lighting); // forwarded verbatim
        assert!(
            !frames
                .iter()
                .any(|(p, _, _)| *p == ISO_11783_PGN_65088_LIGHTING_DATA),
            "65088 LightingData must not be broadcast"
        );
    }

    #[test]
    fn broadcast_hitch_position_and_pto_speed_default_not_available() {
        // With no AHR1/PTO seen on the PT bus the analog fields must broadcast
        // 0xFF/0xFFFF, not a value clamped into the data range (regression: the
        // NA-intended defaults used to encode as 100 % / 8031 rpm).
        let frames = build_broadcast_frames(&TractorState::default(), TEST_TD);
        let ahr1 = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65093_AHR1)
            .expect("AHR1 frame present")
            .2;
        assert_eq!(ahr1[0], 0xFF); // rear hitch position (byte 1)
        let pto = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65091_REAR_PTO)
            .expect("PTO frame present")
            .2;
        assert_eq!([pto[0], pto[1]], [0xFF, 0xFF]); // rear PTO speed (bytes 1-2)
    }

    #[test]
    fn wbsd_broadcast_carries_max_time_of_tractor_power() {
        let st = TractorState {
            max_power_time_min: 2,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65096_WBSD)
            .expect("WBSD frame present");
        assert_eq!(bytes[6], 2); // byte 7 = 2 minutes
    }

    #[test]
    fn build_language_sets_code_and_metric_defaults() {
        let lc = build_language(*b"de");
        assert_eq!(lc.get_language_code(), *b"de");
        assert_eq!(lc.get_distance_units(), 0); // metric
        assert_eq!(lc.get_decimal_symbol(), 0); // comma
        assert_eq!(lc.get_time_format(), 0); // 24 h
    }

    #[test]
    fn broadcast_language_carries_the_stored_code() {
        let st = TractorState {
            language: build_language(*b"de"),
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65039_LANGUAGE)
            .expect("Language frame present");
        assert_eq!(&bytes[..2], b"de");
    }

    #[test]
    fn broadcast_gbsd_is_not_available_without_a_source() {
        // Default state has NaN ground speed, so GBSD stays all-0xFF; ground
        // speed is never inferred from the wheel speed.
        let frames = build_broadcast_frames(&TractorState::default(), TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65097_GBSD)
            .expect("GBSD frame present");
        assert_eq!(*bytes, [0xFF; 8]);
    }

    #[test]
    fn broadcast_gbsd_forwards_ground_speed_when_known() {
        let st = TractorState {
            ground_speed_kmh: 9.5,
            ground_distance_m: 1234.0,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == ISO_11783_PGN_65097_GBSD)
            .expect("GBSD frame present");
        let gbsd = Gbsd::from_bytes(bytes).expect("GBSD decodes");
        assert!((gbsd.get_speed_kmh() - 9.5).abs() < 0.01);
        assert!((gbsd.get_distance_m() - 1234.0).abs() < 0.01);
    }

    #[test]
    fn broadcast_eec1_forwards_engine_speed() {
        let st = TractorState {
            engine_speed_rpm: 1300.0,
            ..Default::default()
        };
        let frames = build_broadcast_frames(&st, TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == SAE_J1939_PGN_61444_EEC1)
            .expect("EEC1 frame present");
        let eec1 = Eec1::from_bytes(bytes).expect("EEC1 decodes");
        assert!((eec1.get_engine_speed_rpm() - 1300.0).abs() < 0.2);
    }

    #[test]
    fn broadcast_engine_speed_default_not_available() {
        // No EEC1 seen yet (default NaN engine speed): the forwarded EEC1 leaves
        // the speed bytes at their 0xFFFF "not available" default, not a clamped
        // reading.
        let frames = build_broadcast_frames(&TractorState::default(), TEST_TD);
        let (_, _, bytes) = frames
            .iter()
            .find(|(p, _, _)| *p == SAE_J1939_PGN_61444_EEC1)
            .expect("EEC1 frame present");
        assert_eq!([bytes[3], bytes[4]], [0xFF, 0xFF]);
    }

    #[test]
    fn broadcast_frames_carry_standard_default_priorities() {
        // Each PGN goes out at its ISO 11783-7 / J1939-71 default priority.
        let frames = build_broadcast_frames(&TractorState::default(), TEST_TD);
        for (pgn, prio, _) in frames {
            let expected = match pgn {
                SAE_J1939_PGN_61444_EEC1
                | ISO_11783_PGN_65096_WBSD
                | ISO_11783_PGN_65097_GBSD
                | ISO_11783_PGN_65093_AHR1
                | ISO_11783_PGN_65091_REAR_PTO
                | ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED
                | ISO_11783_PGN_65056_AUX_VALVE0_MEASURED => 3,
                ISO_11783_PGN_65089_LIGHTING_CMD => 3,
                ISO_11783_PGN_65039_LANGUAGE => 6,
                SAE_J1939_PGN_65254_TIME_DATE => SAE_J1939_PRIO_65254_TIME_DATE,
                other => panic!("unexpected PGN {other}"),
            };
            assert_eq!(prio, expected, "PGN {pgn} priority");
        }
    }
}
