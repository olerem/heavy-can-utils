// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::{copy_fixed, decode_u16, encode_u16, get_bits, set_bits};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Rear PTO output shaft speed (measured and set point): 0.125 rpm per bit.
const RPM_PER_BIT: f64 = 0.125;

/// ISO 11783-7 "Primary or rear PTO output shaft" (B.9), PGN 65091 (0xFE43).
///
/// Byte layout (1-based bytes / 0-based indices), all fields per Annex A:
/// * Bytes 1-2 (idx 0-1): Rear PTO output shaft speed (A.20.2, SPN 1883), 0.125 rpm/bit.
/// * Bytes 3-4 (idx 2-3): Rear PTO output shaft speed set point (A.20.4, SPN 1885), 0.125 rpm/bit.
/// * Byte 5 (idx 4): bits 8-7 engagement (A.20.8); bits 6-5 mode (A.20.10); bits 4-3 economy mode
///   (A.20.12); bits 2-1 engagement request status (A.20.23).
/// * Byte 6 (idx 5): bits 8-7 mode request status (A.20.24); bits 6-5 economy mode request status
///   (A.20.25); bits 4-2 shaft speed limit status (A.20.26); bit 1 reserved.
/// * Byte 7 (idx 6): bits 8-7 reserved; bits 6-1 exit/reason code (A.20.28).
/// * Byte 8 (idx 7): reserved.
///
/// (Not the J1939-71 PTO Info message at PGN 65264, whose byte 1 is oil
/// temperature - a different message.)
#[derive(Debug, Clone, Copy)]
pub struct Pto {
    pub data: [u8; 8],
}

impl Default for Pto {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Pto {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rear PTO engagement (A.20.8), 2-bit state at byte 5 bits 8-7.
    /// 00 = disengaged, 01 = engaged, 10 = error, 11 = not available.
    pub fn set_rear_pto_engagement_status(&mut self, status: u8) {
        set_bits(&mut self.data, 4, 6, 2, status);
    }
    pub fn get_rear_pto_engagement_status(&self) -> u8 {
        get_bits(&self.data, 4, 6, 2)
    }

    /// Rear PTO mode (A.20.10), byte 5 bits 6-5.
    /// 00 = 540 r/min, 01 = 1000 r/min, 10 = error, 11 = not available.
    pub fn set_rear_pto_mode(&mut self, mode: u8) {
        set_bits(&mut self.data, 4, 4, 2, mode);
    }
    pub fn get_rear_pto_mode(&self) -> u8 {
        get_bits(&self.data, 4, 4, 2)
    }

    /// Rear PTO economy mode (A.20.12), byte 5 bits 4-3.
    /// 00 = disengaged, 01 = engaged, 10 = error, 11 = not available.
    pub fn set_rear_pto_economy_mode(&mut self, mode: u8) {
        set_bits(&mut self.data, 4, 2, 2, mode);
    }
    pub fn get_rear_pto_economy_mode(&self) -> u8 {
        get_bits(&self.data, 4, 2, 2)
    }

    /// Rear PTO engagement request status (A.20.23), byte 5 bits 2-1.
    /// 00 = accepted, 01 = control override, 10 = error, 11 = not available.
    pub fn set_rear_pto_engagement_request_status(&mut self, status: u8) {
        set_bits(&mut self.data, 4, 0, 2, status);
    }
    pub fn get_rear_pto_engagement_request_status(&self) -> u8 {
        get_bits(&self.data, 4, 0, 2)
    }

    /// Rear PTO mode request status (A.20.24), byte 6 bits 8-7.
    pub fn set_rear_pto_mode_request_status(&mut self, status: u8) {
        set_bits(&mut self.data, 5, 6, 2, status);
    }
    pub fn get_rear_pto_mode_request_status(&self) -> u8 {
        get_bits(&self.data, 5, 6, 2)
    }

    /// Rear PTO economy mode request status (A.20.25), byte 6 bits 6-5.
    pub fn set_rear_pto_economy_mode_request_status(&mut self, status: u8) {
        set_bits(&mut self.data, 5, 4, 2, status);
    }
    pub fn get_rear_pto_economy_mode_request_status(&self) -> u8 {
        get_bits(&self.data, 5, 4, 2)
    }

    /// Rear PTO shaft speed limit status (A.20.26), 3-bit code at byte 6 bits 4-2.
    /// 000 = not limited, 001 = operator limited, 010 = limited high,
    /// 011 = limited low, 110 = non-recoverable fault, 111 = not available.
    pub fn set_rear_pto_shaft_speed_limit_status(&mut self, status: u8) {
        set_bits(&mut self.data, 5, 1, 3, status);
    }
    pub fn get_rear_pto_shaft_speed_limit_status(&self) -> u8 {
        get_bits(&self.data, 5, 1, 3)
    }

    /// Rear PTO exit/reason code (A.20.28), 6-bit code at byte 7 bits 6-1.
    pub fn set_rear_pto_exit_reason_code(&mut self, code: u8) {
        set_bits(&mut self.data, 6, 0, 6, code);
    }
    pub fn get_rear_pto_exit_reason_code(&self) -> u8 {
        get_bits(&self.data, 6, 0, 6)
    }

    /// Rear PTO output shaft speed (A.20.2)
    /// 0.125 rpm per bit, 0 offset. Bytes 1-2 (indices 0, 1).
    pub fn set_rear_pto_output_shaft_speed(&mut self, rpm: f64) {
        // Clamp to the data-range max (raw 64255) so an over-range value is
        // transmitted at the maximum, not a reserved code (J1939 clause 5.1.4).
        let bytes = encode_u16(rpm, RPM_PER_BIT);
        self.data[0] = bytes[0];
        self.data[1] = bytes[1];
    }

    pub fn get_rear_pto_output_shaft_speed(&self) -> f64 {
        decode_u16([self.data[0], self.data[1]], RPM_PER_BIT)
    }

    /// Rear PTO output shaft speed set point (A.20.4, SPN 1885)
    /// 0.125 rpm per bit, 0 offset. Bytes 3-4 (indices 2, 3).
    pub fn set_rear_pto_output_shaft_speed_set_point(&mut self, rpm: f64) {
        // Same data range as the measured speed.
        let bytes = encode_u16(rpm, RPM_PER_BIT);
        self.data[2] = bytes[0];
        self.data[3] = bytes[1];
    }

    pub fn get_rear_pto_output_shaft_speed_set_point(&self) -> f64 {
        decode_u16([self.data[2], self.data[3]], RPM_PER_BIT)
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
    fn test_pto_speed_roundtrip() {
        let mut pto = Pto::new();
        let test_rpm = 540.0;
        pto.set_rear_pto_output_shaft_speed(test_rpm);
        let retrieved = pto.get_rear_pto_output_shaft_speed();
        assert!((retrieved - test_rpm).abs() < 0.125);
    }

    #[test]
    fn test_pto_engagement_roundtrip() {
        let mut pto = Pto::new();
        for mode in 0..=3 {
            pto.set_rear_pto_engagement_status(mode);
            assert_eq!(pto.get_rear_pto_engagement_status(), mode);
        }
    }

    // --- Spec-anchored exact-encoding tests (ISO 11783-7 B.9, PGN 65091) ---

    #[test]
    fn speed_encodes_at_bytes_1_2() {
        // A.20.2: 0.125 rpm/bit, little-endian, bytes 1-2.
        let mut p = Pto::new();
        p.set_rear_pto_output_shaft_speed(540.0); // 540 / 0.125 = 4320
        assert_eq!([p.to_bytes()[0], p.to_bytes()[1]], 4320u16.to_le_bytes());
    }

    #[test]
    fn engagement_at_byte_5_bits_7_8() {
        // A.20.8: 2-bit state at byte 5 (index 4) bits 7-8. From the all-1s
        // default, "engaged" (0b01) gives byte 5 = 0b0111_1111 (0x7F); the speed
        // bytes stay "not available".
        let mut p = Pto::new();
        p.set_rear_pto_engagement_status(0b01);
        assert_eq!(p.to_bytes()[4], 0b0111_1111);
        assert_eq!(p.get_rear_pto_engagement_status(), 0b01);
        assert_eq!(p.to_bytes()[0], 0xFF);
        assert_eq!(p.to_bytes()[1], 0xFF);
    }

    #[test]
    fn set_point_encodes_at_bytes_3_4() {
        // A.20.4 (SPN 1885): 0.125 rpm/bit, little-endian, bytes 3-4. It is a
        // distinct field from the measured speed (bytes 1-2), which stays
        // "not available" here.
        let mut p = Pto::new();
        p.set_rear_pto_output_shaft_speed_set_point(1000.0); // 1000 / 0.125 = 8000
        assert_eq!([p.to_bytes()[2], p.to_bytes()[3]], 8000u16.to_le_bytes());
        assert_eq!([p.to_bytes()[0], p.to_bytes()[1]], [0xFF, 0xFF]);
        assert!((p.get_rear_pto_output_shaft_speed_set_point() - 1000.0).abs() < 0.125);
    }

    #[test]
    fn status_fields_pack_into_bytes_5_6_7() {
        let mut p = Pto::new();
        // Byte 5: engagement 8-7, mode 6-5, economy 4-3, eng-req 2-1.
        p.set_rear_pto_engagement_status(0b01);
        p.set_rear_pto_mode(0b01);
        p.set_rear_pto_economy_mode(0b01);
        p.set_rear_pto_engagement_request_status(0b01);
        assert_eq!(p.to_bytes()[4], 0b0101_0101);
        // Byte 6: mode-req 8-7, econ-req 6-5, speed-limit 4-2 (3 bits), bit1 rsvd.
        p.set_rear_pto_mode_request_status(0b01);
        p.set_rear_pto_economy_mode_request_status(0b01);
        p.set_rear_pto_shaft_speed_limit_status(0b011);
        assert_eq!(p.to_bytes()[5], 0b0101_0111);
        assert_eq!(p.get_rear_pto_shaft_speed_limit_status(), 0b011);
        // Byte 7: exit/reason code 6-1 (6 bits), bits 8-7 reserved (stay 1).
        p.set_rear_pto_exit_reason_code(0b00_0101);
        assert_eq!(p.to_bytes()[6], 0b1100_0101);
        assert_eq!(p.get_rear_pto_exit_reason_code(), 0b00_0101);
        // Round-trips independent of the others.
        assert_eq!(p.get_rear_pto_engagement_status(), 0b01);
        assert_eq!(p.get_rear_pto_mode(), 0b01);
        assert_eq!(p.get_rear_pto_economy_mode(), 0b01);
        assert_eq!(p.get_rear_pto_mode_request_status(), 0b01);
    }

    #[test]
    fn speed_clamps_to_data_range() {
        // 9000 rpm > 8031.875 rpm range -> clamp to raw 64255.
        let mut p = Pto::new();
        p.set_rear_pto_output_shaft_speed(9000.0);
        assert_eq!([p.to_bytes()[0], p.to_bytes()[1]], 64_255u16.to_le_bytes());
    }
}
