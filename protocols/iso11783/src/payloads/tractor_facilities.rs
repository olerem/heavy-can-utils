// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! ISO 11783-7 Tractor facility response message (B.24.3), PGN 65033 (0xFE09).
//!
//! An 8-byte classification bit-map returned by a Tractor ECU in response to a
//! request for its class and facilities. Byte 1 bits 7-8 carry the TECU class
//! (A.27.4); every other bit is a per-facility "available" flag (A.27.5):
//! 0 = not available, 1 = available. Reserved bits are 0.

use j1939::codec::{copy_fixed, get_bits, set_bits};

/// One facility bit in the B.24.3 response, identified by its (byte, bit) slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facility {
    // Byte 1 - Classification 1 (power / speed information)
    PowerKeySwitch,
    PowerMaxTimeTractorPower,
    PowerMaintainPower,
    SpeedWheelBased,
    SpeedGroundBased,
    SpeedEngine,
    // Byte 2 - Classification 1 (hitch / PTO information, lighting minimal)
    HitchRearPosition,
    HitchRearInWork,
    PtoRearShaftSpeed,
    PtoRearShaftEngagement,
    LightingMinimalSet,
    LanguageCommandStorage,
    // Byte 3 - Classification 2
    TimeDate,
    GroundBasedDistance,
    GroundBasedDirection,
    WheelBasedDistance,
    WheelBasedDirection,
    RearDraft,
    LightingFullSet,
    AuxValveStatus,
    // Byte 4 - Classification 3 (commands)
    HitchRearPositionCommand,
    PtoRearSpeedCommand,
    PtoRearEngagementCommand,
    AuxValveCommands,
    LimitStatusReporting,
    PtoRearModeCommand,
    // Byte 5 - navigation / speed control / lighting controls
    NavHighOutputPosition,
    NavPositionData,
    NavPseudoRangeNoise,
    OperatorExternalLightControls,
    MachineSelectedSpeed,
    MachineSelectedSpeedControl,
    DirectionControl,
    // Byte 6 - front hitch / PTO
    HitchFrontPosition,
    HitchFrontInWork,
    PtoFrontShaftSpeed,
    PtoFrontShaftEngagement,
    FrontDraft,
    HitchFrontPositionCommand,
    PtoFrontSpeedCommand,
    PtoFrontEngagementCommand,
    // Byte 7
    PtoFrontModeCommand,
    ExternalGuidance,
    DriveStrategy,
}

impl Facility {
    /// `(byte index 0-based, bit position 1-based)` of this facility flag.
    const fn pos(self) -> (usize, u8) {
        use Facility::*;
        match self {
            PowerKeySwitch => (0, 6),
            PowerMaxTimeTractorPower => (0, 5),
            PowerMaintainPower => (0, 4),
            SpeedWheelBased => (0, 3),
            SpeedGroundBased => (0, 2),
            SpeedEngine => (0, 1),
            HitchRearPosition => (1, 8),
            HitchRearInWork => (1, 7),
            PtoRearShaftSpeed => (1, 6),
            PtoRearShaftEngagement => (1, 5),
            LightingMinimalSet => (1, 4),
            LanguageCommandStorage => (1, 3),
            TimeDate => (2, 8),
            GroundBasedDistance => (2, 7),
            GroundBasedDirection => (2, 6),
            WheelBasedDistance => (2, 5),
            WheelBasedDirection => (2, 4),
            RearDraft => (2, 3),
            LightingFullSet => (2, 2),
            AuxValveStatus => (2, 1),
            HitchRearPositionCommand => (3, 8),
            PtoRearSpeedCommand => (3, 7),
            PtoRearEngagementCommand => (3, 6),
            AuxValveCommands => (3, 5),
            LimitStatusReporting => (3, 4),
            PtoRearModeCommand => (3, 3),
            NavHighOutputPosition => (4, 8),
            NavPositionData => (4, 7),
            NavPseudoRangeNoise => (4, 6),
            OperatorExternalLightControls => (4, 4),
            MachineSelectedSpeed => (4, 3),
            MachineSelectedSpeedControl => (4, 2),
            DirectionControl => (4, 1),
            HitchFrontPosition => (5, 8),
            HitchFrontInWork => (5, 7),
            PtoFrontShaftSpeed => (5, 6),
            PtoFrontShaftEngagement => (5, 5),
            FrontDraft => (5, 4),
            HitchFrontPositionCommand => (5, 3),
            PtoFrontSpeedCommand => (5, 2),
            PtoFrontEngagementCommand => (5, 1),
            PtoFrontModeCommand => (6, 8),
            ExternalGuidance => (6, 2),
            DriveStrategy => (6, 1),
        }
    }
}

/// The default is all-zero: TECU class 1, no facilities available, reserved 0.
#[derive(Debug, Clone, Copy, Default)]
pub struct TractorFacilities {
    pub data: [u8; 8],
}

impl TractorFacilities {
    pub fn new() -> Self {
        Self::default()
    }

    /// TECU class (A.27.4), byte 1 bits 7-8. 0 = class 1, 1 = class 2, 2 = class 3.
    pub fn set_tractor_class(&mut self, class: u8) {
        set_bits(&mut self.data, 0, 6, 2, class);
    }

    pub fn get_tractor_class(&self) -> u8 {
        get_bits(&self.data, 0, 6, 2)
    }

    /// Mark a facility available (`true`) or not available (`false`).
    pub fn set_facility(&mut self, facility: Facility, available: bool) {
        let (idx, bit) = facility.pos();
        let mask = 1u8 << (bit - 1);
        if available {
            self.data[idx] |= mask;
        } else {
            self.data[idx] &= !mask;
        }
    }

    pub fn get_facility(&self, facility: Facility) -> bool {
        let (idx, bit) = facility.pos();
        self.data[idx] & (1u8 << (bit - 1)) != 0
    }

    pub fn to_bytes(&self) -> [u8; 8] {
        self.data
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            data: copy_fixed(bytes)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_class_1_no_facilities() {
        let f = TractorFacilities::new();
        assert_eq!(f.to_bytes(), [0u8; 8]);
        assert_eq!(f.get_tractor_class(), 0);
    }

    #[test]
    fn facility_bits_land_at_spec_positions() {
        let mut f = TractorFacilities::new();
        f.set_facility(Facility::SpeedWheelBased, true); // byte 1 bit 3
        assert_eq!(f.to_bytes()[0], 0b0000_0100);
        f.set_facility(Facility::PtoRearShaftSpeed, true); // byte 2 bit 6
        f.set_facility(Facility::HitchRearPosition, true); // byte 2 bit 8
        assert_eq!(f.to_bytes()[1], 0b1010_0000);
        f.set_facility(Facility::TimeDate, true); // byte 3 bit 8
        assert_eq!(f.to_bytes()[2], 0b1000_0000);

        assert!(f.get_facility(Facility::PtoRearShaftSpeed));
        assert!(!f.get_facility(Facility::PtoRearShaftEngagement));

        f.set_facility(Facility::SpeedWheelBased, false);
        assert!(!f.get_facility(Facility::SpeedWheelBased));
    }

    #[test]
    fn tractor_class_at_byte_1_bits_7_8_coexists_with_facilities() {
        let mut f = TractorFacilities::new();
        f.set_tractor_class(0b01); // class 2 -> byte 1 bits 7-8
        assert_eq!(f.to_bytes()[0], 0b0100_0000);
        assert_eq!(f.get_tractor_class(), 0b01);
        f.set_facility(Facility::PowerKeySwitch, true); // byte 1 bit 6
        assert_eq!(f.to_bytes()[0], 0b0110_0000);
        assert_eq!(f.get_tractor_class(), 0b01);
    }
}
