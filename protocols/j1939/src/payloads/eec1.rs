// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::{copy_fixed, decode_u16, encode_u16};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// SPN 190 engine speed: 0.125 rpm per bit.
const RPM_PER_BIT: f64 = 0.125;

/// SAE J1939 Electronic Engine Controller 1 (EEC1)
/// PGN: 61444
#[derive(Debug, Clone, Copy)]
pub struct Eec1 {
    pub data: [u8; 8],
}

impl Default for Eec1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Eec1 {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 1675: Engine Starter Mode
    /// Bits 0-3 of Byte 7 (index 6)
    pub fn set_engine_starter_mode(&mut self, mode: u8) {
        self.data[6] = (self.data[6] & 0xF0) | (mode & 0x0F);
    }

    /// SPN 190: Engine Speed
    /// 0.125 rpm per bit, 0 offset. Bytes 4-5 (indices 3, 4). Clamped to the data
    /// range max (raw 64255) so an over-range value never lands on a reserved code.
    pub fn set_engine_speed_rpm(&mut self, rpm: f64) {
        let bytes = encode_u16(rpm, RPM_PER_BIT);
        self.data[3] = bytes[0];
        self.data[4] = bytes[1];
    }

    /// SPN 513: Actual Engine - Percent Torque
    /// 1% per bit, -125 offset. Byte 3 (index 2)
    pub fn set_actual_engine_torque(&mut self, percent: i8) {
        let wire_val = (percent as i16 - (-125)) as u8;
        self.data[2] = wire_val;
    }

    /// SPN 190: Engine Speed (getter)
    pub fn get_engine_speed_rpm(&self) -> f64 {
        decode_u16([self.data[3], self.data[4]], RPM_PER_BIT)
    }

    /// SPN 1675: Engine Starter Mode (getter)
    /// Bits 0-3 of Byte 7 (index 6)
    pub fn get_engine_starter_mode(&self) -> u8 {
        self.data[6] & 0x0F
    }

    /// SPN 513: Actual Engine - Percent Torque (getter)
    /// 1% per bit, -125 offset. Byte 3 (index 2)
    pub fn get_actual_engine_torque(&self) -> i8 {
        (self.data[2] as i16 + (-125)) as i8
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
    fn test_engine_speed_roundtrip() {
        let mut eec1 = Eec1::new();
        let test_rpm = 1850.375;
        eec1.set_engine_speed_rpm(test_rpm);
        let retrieved = eec1.get_engine_speed_rpm();
        // Due to 0.125 rpm resolution, expect exact match
        assert!((retrieved - test_rpm).abs() < 0.125);
    }

    #[test]
    fn test_engine_starter_mode_roundtrip() {
        let mut eec1 = Eec1::new();
        for mode in 0..=15 {
            eec1.set_engine_starter_mode(mode);
            assert_eq!(eec1.get_engine_starter_mode(), mode);
        }
    }

    #[test]
    fn test_actual_engine_torque_roundtrip() {
        let mut eec1 = Eec1::new();
        // Test range: -125 to +125 (typical percent torque range)
        for torque in [-125, -100, -50, 0, 25, 50, 100, 125] {
            eec1.set_actual_engine_torque(torque);
            assert_eq!(eec1.get_actual_engine_torque(), torque);
        }
    }

    #[test]
    fn test_from_bytes_roundtrip() {
        let mut eec1 = Eec1::new();
        eec1.set_engine_speed_rpm(2100.0);
        eec1.set_engine_starter_mode(3);
        eec1.set_actual_engine_torque(75);

        let bytes = eec1.to_bytes();
        let parsed = Eec1::from_bytes(&bytes).unwrap();

        assert!((parsed.get_engine_speed_rpm() - 2100.0).abs() < 0.125);
        assert_eq!(parsed.get_engine_starter_mode(), 3);
        assert_eq!(parsed.get_actual_engine_torque(), 75);
    }

    #[test]
    fn test_from_bytes_invalid_length() {
        let short_bytes = [0u8; 7];
        assert!(Eec1::from_bytes(&short_bytes).is_none());
    }
}
