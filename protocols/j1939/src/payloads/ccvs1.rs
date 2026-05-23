// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::{copy_fixed, decode_u16, encode_u16, get_bits, set_bits};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// SPN 84 wheel-based vehicle speed: 1/256 km/h per bit.
const KMH_PER_BIT: f64 = 1.0 / 256.0;

/// SAE J1939 Cruise Control/Vehicle Speed (CCVS1)
/// PGN: 65265
#[derive(Debug, Clone, Copy)]
pub struct Ccvs1 {
    pub data: [u8; 8],
}

impl Default for Ccvs1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Ccvs1 {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 70: Parking Brake Switch
    /// Bits 3-4 of Byte 1 (index 0), 0-based bit shift 2.
    /// 00 = Not Set, 01 = Set, 10 = Error, 11 = Unavailable.
    pub fn set_parking_brake_switch(&mut self, state: u8) {
        set_bits(&mut self.data, 0, 2, 2, state);
    }

    /// SPN 70: Parking Brake Switch (getter)
    pub fn get_parking_brake_switch(&self) -> u8 {
        get_bits(&self.data, 0, 2, 2)
    }

    /// SPN 84: Wheel-Based Vehicle Speed
    /// 1/256 km/h per bit, 0 offset. Bytes 2-3 (indices 1, 2). Clamped to the
    /// SPN 84 data range max (raw 64255) so an over-range value is transmitted at
    /// the maximum, not a reserved error/NA code (J1939 clause 5.1.4).
    pub fn set_vehicle_speed_kmh(&mut self, speed: f64) {
        let bytes = encode_u16(speed, KMH_PER_BIT);
        self.data[1] = bytes[0];
        self.data[2] = bytes[1];
    }

    /// SPN 597: Brake Switch
    /// Bits 4-5 of Byte 4 (index 3)
    pub fn set_brake_switch(&mut self, state: u8) {
        set_bits(&mut self.data, 3, 4, 2, state);
    }

    /// SPN 598: Clutch Switch
    /// Bits 6-7 of Byte 4 (index 3)
    pub fn set_clutch_switch(&mut self, state: u8) {
        set_bits(&mut self.data, 3, 6, 2, state);
    }

    /// SPN 84: Wheel-Based Vehicle Speed (getter)
    pub fn get_vehicle_speed_kmh(&self) -> f64 {
        decode_u16([self.data[1], self.data[2]], KMH_PER_BIT)
    }

    /// SPN 597: Brake Switch (getter)
    /// Bits 4-5 of Byte 4 (index 3)
    pub fn get_brake_switch(&self) -> u8 {
        get_bits(&self.data, 3, 4, 2)
    }

    /// SPN 598: Clutch Switch (getter)
    /// Bits 6-7 of Byte 4 (index 3)
    pub fn get_clutch_switch(&self) -> u8 {
        get_bits(&self.data, 3, 6, 2)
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
    fn test_vehicle_speed_roundtrip() {
        let mut ccvs1 = Ccvs1::new();
        let test_speed = 87.5;
        ccvs1.set_vehicle_speed_kmh(test_speed);
        let retrieved = ccvs1.get_vehicle_speed_kmh();
        // Due to 1/256 km/h resolution, expect close match
        assert!((retrieved - test_speed).abs() < (1.0 / 256.0));
    }

    #[test]
    fn test_parking_brake_switch_roundtrip() {
        let mut ccvs1 = Ccvs1::new();
        for state in 0..=3 {
            ccvs1.set_parking_brake_switch(state);
            assert_eq!(ccvs1.get_parking_brake_switch(), state);
        }
    }

    #[test]
    fn test_parking_brake_set_wire_byte() {
        let mut ccvs1 = Ccvs1::new();
        // Asserting "Set" (0b01) while leaving the other discretes in byte 1 at
        // their default (unavailable) must yield 0xF7 (1111_0111).
        ccvs1.set_parking_brake_switch(0b01);
        let bytes = ccvs1.to_bytes();
        assert_eq!(bytes[0], 0xF7);
        assert_eq!(ccvs1.get_parking_brake_switch(), 0b01);
    }

    #[test]
    fn test_parking_brake_independent_of_brake_clutch() {
        let mut ccvs1 = Ccvs1::new();
        ccvs1.set_parking_brake_switch(0b01); // byte 0
        ccvs1.set_brake_switch(0b01); // byte 3
        ccvs1.set_clutch_switch(0b10); // byte 3
        assert_eq!(ccvs1.get_parking_brake_switch(), 0b01);
        assert_eq!(ccvs1.get_brake_switch(), 0b01);
        assert_eq!(ccvs1.get_clutch_switch(), 0b10);
        assert_eq!(ccvs1.to_bytes()[0], 0xF7);
    }

    #[test]
    fn test_brake_switch_roundtrip() {
        let mut ccvs1 = Ccvs1::new();
        for state in 0..=3 {
            ccvs1.set_brake_switch(state);
            assert_eq!(ccvs1.get_brake_switch(), state);
        }
    }

    #[test]
    fn test_clutch_switch_roundtrip() {
        let mut ccvs1 = Ccvs1::new();
        for state in 0..=3 {
            ccvs1.set_clutch_switch(state);
            assert_eq!(ccvs1.get_clutch_switch(), state);
        }
    }

    #[test]
    fn test_brake_and_clutch_independence() {
        let mut ccvs1 = Ccvs1::new();
        ccvs1.set_brake_switch(0b01);
        ccvs1.set_clutch_switch(0b10);
        assert_eq!(ccvs1.get_brake_switch(), 0b01);
        assert_eq!(ccvs1.get_clutch_switch(), 0b10);
    }

    #[test]
    fn test_from_bytes_roundtrip() {
        let mut ccvs1 = Ccvs1::new();
        ccvs1.set_vehicle_speed_kmh(65.25);
        ccvs1.set_brake_switch(0b10);
        ccvs1.set_clutch_switch(0b01);

        let bytes = ccvs1.to_bytes();
        let parsed = Ccvs1::from_bytes(&bytes).unwrap();

        assert!((parsed.get_vehicle_speed_kmh() - 65.25).abs() < (1.0 / 256.0));
        assert_eq!(parsed.get_brake_switch(), 0b10);
        assert_eq!(parsed.get_clutch_switch(), 0b01);
    }

    #[test]
    fn test_from_bytes_invalid_length() {
        let short_bytes = [0u8; 7];
        assert!(Ccvs1::from_bytes(&short_bytes).is_none());
    }

    // --- Spec-anchored exact-encoding tests (SAE J1939-71, PGN 65265) ---

    #[test]
    fn vehicle_speed_encodes_at_1_over_256_kmh_bytes_2_3() {
        // SPN 84: 1/256 km/h per bit, 0 offset, little-endian, bytes 2-3.
        let mut c = Ccvs1::new();
        c.set_vehicle_speed_kmh(1.0); // wire = 256
        assert_eq!([c.to_bytes()[1], c.to_bytes()[2]], 256u16.to_le_bytes()); // [0x00, 0x01]
        c.set_vehicle_speed_kmh(100.0); // wire = 25600
        assert_eq!([c.to_bytes()[1], c.to_bytes()[2]], 25_600u16.to_le_bytes());
    }

    #[test]
    fn vehicle_speed_clamps_to_data_range() {
        // 300 km/h exceeds the SPN 84 range (250.996 km/h); clamp to raw 64255.
        let mut c = Ccvs1::new();
        c.set_vehicle_speed_kmh(300.0);
        assert_eq!([c.to_bytes()[1], c.to_bytes()[2]], 64_255u16.to_le_bytes());
    }

    #[test]
    fn brake_and_clutch_occupy_spec_bit_positions() {
        // SPN 597 Brake at 4.5 (bits 5-6) and SPN 598 Clutch at 4.7 (bits 7-8) of
        // byte 4. Starting from the all-1s default, brake=01 and clutch=10 give
        // byte 4 = 0b1001_1111 (0x9F).
        let mut c = Ccvs1::new();
        c.set_brake_switch(0b01);
        c.set_clutch_switch(0b10);
        assert_eq!(c.to_bytes()[3], 0b1001_1111);
    }
}
