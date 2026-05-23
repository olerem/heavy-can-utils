// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! What this TECU provides. A single [`PROVIDED`] table maps each broadcast PGN
//! to the ISO 11783-7 B.24.3 facilities it implies; both the Tractor Facilities
//! (65033) declaration and the generic request responder are derived from it, so
//! a change to the broadcast set flows to both automatically.

use iso11783::payloads::tractor_facilities::{Facility, TractorFacilities};
use iso11783::pgn::{
    ISO_11783_PGN_65033_TRACTOR_FACILITIES, ISO_11783_PGN_65039_LANGUAGE,
    ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED, ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
    ISO_11783_PGN_65088_LIGHTING_DATA, ISO_11783_PGN_65089_LIGHTING_CMD, ISO_11783_PGN_65096_WBSD,
    ISO_11783_PGN_65097_GBSD,
};
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_61444_EEC1,
    SAE_J1939_PGN_65254_TIME_DATE,
};

/// The single source of truth for what this TECU provides: the broadcast PGNs
/// it emits and, for each, the ISO 11783-7 B.24.3 facilities that PGN implies.
/// Both the generic request responder (which PGNs are answerable) and the
/// Tractor Facilities (65033) declaration are built from this one list, so a
/// change to the broadcast set flows to both.
const PROVIDED: &[(u32, &[Facility])] = &[
    // C1-3: forwarded engine speed.
    (SAE_J1939_PGN_61444_EEC1, &[Facility::SpeedEngine]),
    (
        ISO_11783_PGN_65096_WBSD,
        &[
            Facility::SpeedWheelBased,
            Facility::PowerKeySwitch,
            // C1-2: max time of tractor power rides in WBSD byte 7 (A.12).
            Facility::PowerMaxTimeTractorPower,
            // C2-1: wheel-based distance and direction.
            Facility::WheelBasedDistance,
            Facility::WheelBasedDirection,
        ],
    ),
    // C1-1: ground-based speed; C2-1: ground-based distance and direction.
    (
        ISO_11783_PGN_65097_GBSD,
        &[
            Facility::SpeedGroundBased,
            Facility::GroundBasedDistance,
            Facility::GroundBasedDirection,
        ],
    ),
    // C1-4: language/units command storage.
    (
        ISO_11783_PGN_65039_LANGUAGE,
        &[Facility::LanguageCommandStorage],
    ),
    (
        ISO_11783_PGN_65093_AHR1,
        &[Facility::HitchRearPosition, Facility::HitchRearInWork],
    ),
    (
        ISO_11783_PGN_65091_REAR_PTO,
        &[
            Facility::PtoRearShaftSpeed,
            Facility::PtoRearShaftEngagement,
        ],
    ),
    (
        ISO_11783_PGN_65089_LIGHTING_CMD,
        &[Facility::LightingFullSet],
    ),
    // C2-3: lighting data (actual lamp state) - the facility is declared by the
    // lighting command above; this entry just makes 65088 request-answerable.
    (ISO_11783_PGN_65088_LIGHTING_DATA, &[]),
    // C2-4: auxiliary valve status (estimated + measured flow).
    (
        ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
        &[Facility::AuxValveStatus],
    ),
    (ISO_11783_PGN_65056_AUX_VALVE0_MEASURED, &[]),
    // C2-2: time and date.
    (SAE_J1939_PGN_65254_TIME_DATE, &[Facility::TimeDate]),
];

/// Capability facilities the TECU provides that are not tied to a single
/// broadcast PGN (so they cannot live in [`PROVIDED`]). C1-2: the TECU honours
/// Maintain Power (65095) requests received from implements.
const EXTRA_FACILITIES: &[Facility] = &[Facility::PowerMaintainPower];

/// Build the Tractor Facilities (65033) declaration for a class from
/// [`PROVIDED`] and [`EXTRA_FACILITIES`] - not a hand-maintained constant.
/// `class` is the human class (1/2/3); the payload encodes it as class - 1.
pub(super) fn declare_facilities(class: u8) -> TractorFacilities {
    let mut fac = TractorFacilities::new();
    fac.set_tractor_class(class.saturating_sub(1));
    for (_, facilities) in PROVIDED {
        for &f in *facilities {
            fac.set_facility(f, true);
        }
    }
    for &f in EXTRA_FACILITIES {
        fac.set_facility(f, true);
    }
    fac
}

/// How the TECU should answer a Request for `pgn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestOutcome {
    /// Send the Tractor Facilities declaration (65033).
    Facilities,
    /// Send the current value of a provided broadcast PGN.
    Data(u32),
    /// NACK: the TECU does not provide this PGN.
    Nack,
}

/// Classify a requested PGN against what the TECU provides.
pub(super) fn classify_request(pgn: u32) -> RequestOutcome {
    if pgn == ISO_11783_PGN_65033_TRACTOR_FACILITIES {
        RequestOutcome::Facilities
    } else if PROVIDED.iter().any(|(p, _)| *p == pgn) {
        RequestOutcome::Data(pgn)
    } else {
        RequestOutcome::Nack
    }
}

#[cfg(test)]
mod tests {
    use j1939::pgn::SAE_J1939_PGN_65265_CCVS1;

    use super::*;

    #[test]
    fn classify_request_answers_provided_pgns_and_nacks_the_rest() {
        // Facilities request.
        assert_eq!(
            classify_request(ISO_11783_PGN_65033_TRACTOR_FACILITIES),
            RequestOutcome::Facilities
        );
        // Every provided broadcast PGN is answerable as data.
        for (pgn, _) in PROVIDED {
            assert_eq!(classify_request(*pgn), RequestOutcome::Data(*pgn));
        }
        // Engine speed is now forwarded (C1-3), so EEC1 is answered as data.
        assert_eq!(
            classify_request(SAE_J1939_PGN_61444_EEC1),
            RequestOutcome::Data(SAE_J1939_PGN_61444_EEC1)
        );
        // A PGN the TECU neither ingests nor broadcasts is NACKed.
        assert_eq!(
            classify_request(SAE_J1939_PGN_65265_CCVS1),
            RequestOutcome::Nack
        );
        assert_eq!(classify_request(0x1234), RequestOutcome::Nack);
    }

    #[test]
    fn declare_facilities_is_derived_from_the_provided_set() {
        let fac = declare_facilities(1);
        assert_eq!(fac.get_tractor_class(), 0); // human class 1 -> raw 0
        // Every facility every provided PGN implies is declared.
        for (_, facilities) in PROVIDED {
            for &f in *facilities {
                assert!(fac.get_facility(f), "facility {f:?} should be declared");
            }
        }
        // The capability facilities (not tied to a broadcast PGN) are declared.
        assert!(fac.get_facility(Facility::PowerMaintainPower));
        assert!(fac.get_facility(Facility::PowerMaxTimeTractorPower));
        // A facility the TECU does not provide (Class 3 command) is not declared.
        assert!(!fac.get_facility(Facility::HitchRearPositionCommand));
        // Class flows through to the payload.
        assert_eq!(declare_facilities(2).get_tractor_class(), 1);
        assert_eq!(declare_facilities(3).get_tractor_class(), 2);
    }
}
