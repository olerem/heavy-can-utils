// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Human-readable decoders for the ISO 11783-9 TECU's ISOBUS messages, shared by
//! the `request` and `monitor` subcommands. All the wire parsing lives in the
//! `iso11783` / `j1939` payload crates; this just projects the getters to text.

use iso11783::payloads::aux_valve::AuxValveFlow;
use iso11783::payloads::gbsd::Gbsd;
use iso11783::payloads::language::LanguageCommand;
use iso11783::payloads::tractor_facilities::{Facility, TractorFacilities};
use iso11783::payloads::wbsd::Wbsd;
use iso11783::pgn::{
    ISO_11783_PGN_65033_TRACTOR_FACILITIES, ISO_11783_PGN_65039_LANGUAGE,
    ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED, ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
    ISO_11783_PGN_65088_LIGHTING_DATA, ISO_11783_PGN_65089_LIGHTING_CMD, ISO_11783_PGN_65096_WBSD,
    ISO_11783_PGN_65097_GBSD,
};
use j1939::payloads::ack::Acknowledgment;
use j1939::payloads::ahr1::Ahr1;
use j1939::payloads::eec1::Eec1;
use j1939::payloads::lighting_cmd::{Lamp, LightingCmd};
use j1939::payloads::pto::Pto;
use j1939::payloads::timedate::TimeDatePacket;
use j1939::pgn::SAE_J1939_PGN_65254_TIME_DATE;
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_59392_ACK,
    SAE_J1939_PGN_61444_EEC1,
};

/// The facilities a tractor may declare in 65033, with readable names. Ordered
/// to match the ISO 11783-7 B.24.3 classification bytes.
const FACILITIES: &[(Facility, &str)] = &[
    (Facility::PowerKeySwitch, "key switch"),
    (Facility::PowerMaxTimeTractorPower, "max power time"),
    (Facility::PowerMaintainPower, "maintain power"),
    (Facility::SpeedWheelBased, "wheel-based speed"),
    (Facility::SpeedGroundBased, "ground-based speed"),
    (Facility::SpeedEngine, "engine speed"),
    (Facility::HitchRearPosition, "rear hitch position"),
    (Facility::HitchRearInWork, "rear hitch in-work"),
    (Facility::PtoRearShaftSpeed, "rear PTO speed"),
    (Facility::PtoRearShaftEngagement, "rear PTO engagement"),
    (Facility::LanguageCommandStorage, "language storage"),
    (Facility::LightingMinimalSet, "lighting minimal set"),
    (Facility::LightingFullSet, "lighting full set"),
    (Facility::TimeDate, "time/date"),
    (Facility::WheelBasedDistance, "wheel-based distance"),
    (Facility::WheelBasedDirection, "wheel-based direction"),
    (Facility::GroundBasedDistance, "ground-based distance"),
    (Facility::GroundBasedDirection, "ground-based direction"),
    (Facility::RearDraft, "rear draft"),
    (Facility::AuxValveStatus, "aux valve status"),
];

/// An aux-valve state (A.21.6) as text.
fn valve_state(v: u8) -> &'static str {
    match v {
        0 => "blocked",
        1 => "extend",
        2 => "retract",
        3 => "floating",
        14 => "error",
        _ => "n/a",
    }
}

/// An optional percentage flow as text.
fn flow(v: Option<f32>) -> String {
    v.map(|x| format!("{x:.0}%"))
        .unwrap_or_else(|| "n/a".into())
}

/// True if the `n`-byte field at `i` is all 0xFF (the J1939 not-available code).
fn na(data: &[u8], i: usize, n: usize) -> bool {
    data.get(i..i + n)
        .is_some_and(|s| s.iter().all(|&b| b == 0xFF))
}

/// A 2-bit machine direction (A.7 / A.10) as text.
fn dir(v: u8) -> &'static str {
    match v {
        0 => "reverse",
        1 => "forward",
        2 => "error",
        _ => "n/a",
    }
}

/// The complete B.18 lamp map with readable names (shared by 65089 and 65088).
const ALL_LAMPS: &[(Lamp, &str)] = &[
    (Lamp::HighBeamHeadlights, "high-beam"),
    (Lamp::LowBeamHeadlights, "low-beam"),
    (Lamp::AlternateHeadlights, "alt-headlights"),
    (Lamp::DaytimeRunning, "drl"),
    (Lamp::LeftTurn, "left-turn"),
    (Lamp::RightTurn, "right-turn"),
    (Lamp::RotatingBeacon, "beacon"),
    (Lamp::FrontFog, "front-fog"),
    (Lamp::LeftStop, "left-stop"),
    (Lamp::RightStop, "right-stop"),
    (Lamp::CentreStop, "centre-stop"),
    (Lamp::BackupAndAlarm, "backup"),
    (Lamp::TractorMarker, "tractor-marker"),
    (Lamp::ImplementMarker, "impl-marker"),
    (Lamp::TractorClearance, "tractor-clearance"),
    (Lamp::ImplementClearance, "impl-clearance"),
    (Lamp::TractorRearHighWork, "rear-high-work"),
    (Lamp::TractorRearLowWork, "rear-low-work"),
    (Lamp::TractorUndersideWork, "underside-work"),
    (Lamp::RearFog, "rear-fog"),
    (Lamp::TractorFrontHighWork, "front-high-work"),
    (Lamp::TractorFrontLowWork, "front-low-work"),
    (Lamp::TractorSideHighWork, "side-high-work"),
    (Lamp::TractorSideLowWork, "side-low-work"),
    (Lamp::ImplementLeftForwardWork, "impl-left-fwd-work"),
    (Lamp::ImplementRightForwardWork, "impl-right-fwd-work"),
    (Lamp::ImplementOemOption1, "impl-oem1"),
    (Lamp::ImplementOemOption2, "impl-oem2"),
    (Lamp::ImplementRearWork, "impl-rear-work"),
    (Lamp::ImplementLeftFacingWork, "impl-left-facing"),
    (Lamp::ImplementRightFacingWork, "impl-right-facing"),
];

/// The lamps commanded/reported "on" (state 01) across the full map.
fn lit_lamps(bytes: &[u8]) -> String {
    let Some(l) = LightingCmd::from_bytes(bytes) else {
        return "<parse error>".into();
    };
    let on: Vec<&str> = ALL_LAMPS
        .iter()
        .filter(|(lamp, _)| l.get_lamp(*lamp) == 1)
        .map(|(_, name)| *name)
        .collect();
    if on.is_empty() {
        "(none on)".to_string()
    } else {
        on.join(", ")
    }
}

/// A decoded, human-readable description of a known TECU frame, or `None` if the
/// PGN is not one this tool decodes. Fields at their 0xFF not-available code are
/// shown as `n/a` rather than the decoded sentinel value.
pub fn describe(pgn: u32, data: &[u8]) -> Option<String> {
    match pgn {
        p if p == SAE_J1939_PGN_61444_EEC1 => Eec1::from_bytes(data).map(|e| {
            let rpm = if na(data, 3, 2) {
                "n/a".to_string()
            } else {
                format!("{:.0} rpm", e.get_engine_speed_rpm())
            };
            format!("EEC1       engine {rpm}")
        }),
        p if p == ISO_11783_PGN_65096_WBSD => Wbsd::from_bytes(data).map(|w| {
            let spd = if na(data, 0, 2) {
                "n/a".to_string()
            } else {
                format!("{:.2} km/h", w.get_speed_kmh())
            };
            let dist = if na(data, 2, 4) {
                "n/a".to_string()
            } else {
                format!("{:.1} m", w.get_distance_m())
            };
            format!(
                "WBSD       wheel {spd}, dist {dist}, dir {}, key-switch {}, max-power {}",
                dir(w.get_direction()),
                w.get_key_switch_state(),
                w.get_max_time_of_tractor_power_min()
                    .map(|m| format!("{m} min"))
                    .unwrap_or_else(|| "n/a".into()),
            )
        }),
        p if p == ISO_11783_PGN_65097_GBSD => Gbsd::from_bytes(data).map(|g| {
            let spd = if na(data, 0, 2) {
                "n/a".to_string()
            } else {
                format!("{:.2} km/h", g.get_speed_kmh())
            };
            let dist = if na(data, 2, 4) {
                "n/a".to_string()
            } else {
                format!("{:.1} m", g.get_distance_m())
            };
            format!(
                "GBSD       ground {spd}, dist {dist}, dir {}",
                dir(g.get_direction())
            )
        }),
        p if p == ISO_11783_PGN_65091_REAR_PTO => Pto::from_bytes(data).map(|p| {
            let spd = if na(data, 0, 2) {
                "n/a".to_string()
            } else {
                format!("{:.1} rpm", p.get_rear_pto_output_shaft_speed())
            };
            format!(
                "rear-PTO   {spd}, engagement {}",
                p.get_rear_pto_engagement_status()
            )
        }),
        p if p == ISO_11783_PGN_65093_AHR1 => Ahr1::from_bytes(data).map(|a| {
            let pos = if na(data, 0, 1) {
                "n/a".to_string()
            } else {
                format!("{:.1} %", a.get_rear_hitch_position())
            };
            format!(
                "rear-hitch pos {pos}, in-work {}",
                a.get_implement_in_work_indication()
            )
        }),
        p if p == ISO_11783_PGN_65089_LIGHTING_CMD => {
            Some(format!("lighting-cmd  on: {}", lit_lamps(data)))
        }
        p if p == ISO_11783_PGN_65088_LIGHTING_DATA => {
            Some(format!("lighting-data on: {}", lit_lamps(data)))
        }
        p if p == ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED => {
            AuxValveFlow::from_bytes(data).map(|v| {
                format!(
                    "aux-valve0 est  extend {}, retract {}, state {}",
                    flow(v.get_extend_flow_pct()),
                    flow(v.get_retract_flow_pct()),
                    valve_state(v.get_valve_state())
                )
            })
        }
        p if p == ISO_11783_PGN_65056_AUX_VALVE0_MEASURED => {
            AuxValveFlow::from_bytes(data).map(|v| {
                format!(
                    "aux-valve0 meas extend {}, retract {}, state {}",
                    flow(v.get_extend_flow_pct()),
                    flow(v.get_retract_flow_pct()),
                    valve_state(v.get_valve_state())
                )
            })
        }
        p if p == ISO_11783_PGN_65039_LANGUAGE => LanguageCommand::from_bytes(data).map(|lc| {
            let c = lc.get_language_code();
            format!(
                "language   \"{}{}\", decimal {}, time {}, date {}, dist-units {}",
                c[0] as char,
                c[1] as char,
                lc.get_decimal_symbol(),
                lc.get_time_format(),
                lc.get_date_format(),
                lc.get_distance_units()
            )
        }),
        p if p == SAE_J1939_PGN_65254_TIME_DATE => TimeDatePacket::from_bytes(data).map(|t| {
            format!(
                "time/date  {}-{:02}-{:02.0} {:02}:{:02}:{:04.1} UTC",
                1985 + t.year as u32,
                t.month,
                t.day as f32 * 0.25,
                t.hours,
                t.minutes,
                t.seconds as f32 * 0.25,
            )
        }),
        p if p == ISO_11783_PGN_65033_TRACTOR_FACILITIES => Some(describe_facilities(data)),
        p if p == SAE_J1939_PGN_59392_ACK => Acknowledgment::from_bytes(data).map(|a| {
            let ctrl = a
                .get_control()
                .map(|c| format!("{c:?}"))
                .unwrap_or_else(|| "reserved".into());
            format!(
                "ACK        {} for PGN {} (addr 0x{:02X})",
                ctrl,
                a.get_pgn(),
                a.get_address()
            )
        }),
        _ => None,
    }
}

/// Decode a Tractor Facilities (65033) frame into the class and the list of
/// declared facilities.
pub fn describe_facilities(data: &[u8]) -> String {
    let Some(fac) = TractorFacilities::from_bytes(data) else {
        return "Tractor Facilities: <parse error>".into();
    };
    // The payload stores class - 1; present it as the human class (1/2/3).
    let class = fac.get_tractor_class() + 1;
    let provided: Vec<&str> = FACILITIES
        .iter()
        .filter(|(f, _)| fac.get_facility(*f))
        .map(|(_, name)| *name)
        .collect();
    format!(
        "Tractor Facilities: Class {class}\n  provides: {}",
        if provided.is_empty() {
            "(none)".to_string()
        } else {
            provided.join(", ")
        }
    )
}
