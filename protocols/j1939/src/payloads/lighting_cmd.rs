// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::{copy_fixed, get_bits, set_bits};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Every lamp in the ISO 11783-7 B.18 lighting command (65089) map. Each is a
/// 2-bit command; `pos()` gives its `(byte index 0-based, bit shift)`. Data
/// (65088, B.19) shares bytes 1-7 of this layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lamp {
    HighBeamHeadlights,
    LowBeamHeadlights,
    AlternateHeadlights,
    DaytimeRunning,
    LeftTurn,
    RightTurn,
    RotatingBeacon,
    FrontFog,
    LeftStop,
    RightStop,
    CentreStop,
    BackupAndAlarm,
    TractorMarker,
    ImplementMarker,
    TractorClearance,
    ImplementClearance,
    TractorRearHighWork,
    TractorRearLowWork,
    TractorUndersideWork,
    RearFog,
    TractorFrontHighWork,
    TractorFrontLowWork,
    TractorSideHighWork,
    TractorSideLowWork,
    ImplementLeftForwardWork,
    ImplementRightForwardWork,
    ImplementOemOption1,
    ImplementOemOption2,
    ImplementRearWork,
    ImplementLeftFacingWork,
    ImplementRightFacingWork,
}

impl Lamp {
    /// `(byte index 0-based, bit shift)` for this lamp's 2-bit field.
    pub fn pos(self) -> (usize, u8) {
        use Lamp::*;
        match self {
            HighBeamHeadlights => (0, 6),
            LowBeamHeadlights => (0, 4),
            AlternateHeadlights => (0, 2),
            DaytimeRunning => (0, 0),
            LeftTurn => (1, 6),
            RightTurn => (1, 4),
            RotatingBeacon => (1, 2),
            FrontFog => (1, 0),
            LeftStop => (2, 6),
            RightStop => (2, 4),
            CentreStop => (2, 2),
            BackupAndAlarm => (2, 0),
            TractorMarker => (3, 6),
            ImplementMarker => (3, 4),
            TractorClearance => (3, 2),
            ImplementClearance => (3, 0),
            TractorRearHighWork => (4, 6),
            TractorRearLowWork => (4, 4),
            TractorUndersideWork => (4, 2),
            RearFog => (4, 0),
            TractorFrontHighWork => (5, 6),
            TractorFrontLowWork => (5, 4),
            TractorSideHighWork => (5, 2),
            TractorSideLowWork => (5, 0),
            ImplementLeftForwardWork => (6, 6),
            ImplementRightForwardWork => (6, 4),
            ImplementOemOption1 => (6, 2),
            ImplementOemOption2 => (6, 0),
            ImplementRearWork => (7, 6),
            ImplementLeftFacingWork => (7, 4),
            ImplementRightFacingWork => (7, 2),
        }
    }
}

/// ISO 11783-7 Lighting command (B.18), PGN 65089 (0xFE41).
///
/// An 8-byte message of 2-bit lamp commands (00 = off, 01 = on, 11 = don't care).
/// Only the lamps this project drives are exposed; the rest stay "don't care".
/// Byte/bit positions (1-based bytes, 1-based bits) per B.18:
/// * Byte 2 bits 7-8: left-turn signal; bits 5-6: right-turn signal.
/// * Byte 3 bits 7-8: left stop; bits 5-6: right stop.
/// * Byte 4 bits 7-8: tractor marker (position) lights.
/// * Byte 5 bits 7-8: tractor rear high-mounted work lights.
///
/// (Not the J1939-71 PGN 64931, which is Electronic Engine Controller 6.)
#[derive(Debug, Clone, Copy)]
pub struct LightingCmd {
    pub data: [u8; 8],
}

impl Default for LightingCmd {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl LightingCmd {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a 2-bit field at byte index `idx`, 0-based bit `shift`.
    fn set_2bit(&mut self, idx: usize, shift: u8, state: u8) {
        set_bits(&mut self.data, idx, shift, 2, state);
    }

    fn get_2bit(&self, idx: usize, shift: u8) -> u8 {
        get_bits(&self.data, idx, shift, 2)
    }

    /// Set any lamp in the complete B.18 map (00 = off, 01 = on, 11 = don't care).
    pub fn set_lamp(&mut self, lamp: Lamp, state: u8) {
        let (idx, shift) = lamp.pos();
        self.set_2bit(idx, shift, state);
    }

    /// Get any lamp in the complete B.18 map.
    pub fn get_lamp(&self, lamp: Lamp) -> u8 {
        let (idx, shift) = lamp.pos();
        self.get_2bit(idx, shift)
    }

    /// Left-turn signal lights (byte 2, bits 7-8).
    pub fn set_left_turn_signal_lights(&mut self, state: u8) {
        self.set_2bit(1, 6, state);
    }
    pub fn get_left_turn_signal_lights(&self) -> u8 {
        self.get_2bit(1, 6)
    }

    /// Right-turn signal lights (byte 2, bits 5-6).
    pub fn set_right_turn_signal_lights(&mut self, state: u8) {
        self.set_2bit(1, 4, state);
    }
    pub fn get_right_turn_signal_lights(&self) -> u8 {
        self.get_2bit(1, 4)
    }

    /// Tractor marker (position) lights (byte 4, bits 7-8).
    pub fn set_marker_lights(&mut self, state: u8) {
        self.set_2bit(3, 6, state);
    }
    pub fn get_marker_lights(&self) -> u8 {
        self.get_2bit(3, 6)
    }

    /// Left stop lights (byte 3, bits 7-8).
    pub fn set_left_stop_light(&mut self, state: u8) {
        self.set_2bit(2, 6, state);
    }
    pub fn get_left_stop_light(&self) -> u8 {
        self.get_2bit(2, 6)
    }

    /// Right stop lights (byte 3, bits 5-6).
    pub fn set_right_stop_light(&mut self, state: u8) {
        self.set_2bit(2, 4, state);
    }
    pub fn get_right_stop_light(&self) -> u8 {
        self.get_2bit(2, 4)
    }

    /// Tractor rear high-mounted work lights (byte 5, bits 7-8).
    pub fn set_rear_work_light(&mut self, state: u8) {
        self.set_2bit(4, 6, state);
    }
    pub fn get_rear_work_light(&self) -> u8 {
        self.get_2bit(4, 6)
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
    fn test_lighting_cmd_roundtrips() {
        let mut cmd = LightingCmd::new();

        cmd.set_left_turn_signal_lights(1);
        cmd.set_right_turn_signal_lights(2);
        cmd.set_marker_lights(3);
        cmd.set_left_stop_light(0);
        cmd.set_right_stop_light(1);
        cmd.set_rear_work_light(2);

        assert_eq!(cmd.get_left_turn_signal_lights(), 1);
        assert_eq!(cmd.get_right_turn_signal_lights(), 2);
        assert_eq!(cmd.get_marker_lights(), 3);
        assert_eq!(cmd.get_left_stop_light(), 0);
        assert_eq!(cmd.get_right_stop_light(), 1);
        assert_eq!(cmd.get_rear_work_light(), 2);
    }

    // --- Spec-anchored positions (ISO 11783-7 B.18, PGN 65089) ---

    #[test]
    fn turn_signals_in_byte_2() {
        let mut c = LightingCmd::new();
        c.set_left_turn_signal_lights(0b01); // byte 2 bits 7-8
        c.set_right_turn_signal_lights(0b01); // byte 2 bits 5-6
        // from all-1s default: bits 7-8=01, bits 5-6=01 -> 0b0101_1111 = 0x5F
        assert_eq!(c.to_bytes()[1], 0b0101_1111);
        // byte 1 (headlights) untouched
        assert_eq!(c.to_bytes()[0], 0xFF);
    }

    #[test]
    fn lamp_enum_covers_the_full_map() {
        let mut c = LightingCmd::new();
        // The enum reaches the same field as a named accessor...
        c.set_lamp(Lamp::LeftTurn, 0b01);
        assert_eq!(c.get_lamp(Lamp::LeftTurn), 0b01);
        assert_eq!(c.get_left_turn_signal_lights(), 0b01);
        // ...and lamps the named API never exposed (byte 1 headlights, byte 8).
        c.set_lamp(Lamp::HighBeamHeadlights, 0b01);
        assert_eq!((c.to_bytes()[0] >> 6) & 0b11, 0b01);
        c.set_lamp(Lamp::ImplementRearWork, 0b01);
        assert_eq!((c.to_bytes()[7] >> 6) & 0b11, 0b01);
    }

    #[test]
    fn stop_lights_in_byte_3_marker_byte_4_work_byte_5() {
        let mut c = LightingCmd::new();
        c.set_left_stop_light(0b01);
        c.set_right_stop_light(0b01);
        assert_eq!(c.to_bytes()[2], 0b0101_1111); // byte 3
        c.set_marker_lights(0b01);
        assert_eq!(c.to_bytes()[3], 0b0111_1111); // byte 4 bits 7-8
        c.set_rear_work_light(0b01);
        assert_eq!(c.to_bytes()[4], 0b0111_1111); // byte 5 bits 7-8
    }
}
