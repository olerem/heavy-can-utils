// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::copy_fixed;
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Resolution of the VEP1 voltage parameters: 0.05 V per bit (SAE J1939-71).
const VEP1_VOLTAGE_RESOLUTION: f64 = 0.05;

/// Largest valid *measured* raw value for a 16-bit J1939 parameter. Raw values
/// 0xFB00..=0xFFFF are reserved/error/not-available, so a real measurement must
/// not exceed 0xFAFF (= 3212.75 V at 0.05 V/bit).
const VEP1_VOLTAGE_RAW_MAX: u16 = 0xFAFF;

/// SAE J1939 Vehicle Electrical Power 1 (VEP1)
/// PGN: 65271
///
/// Byte layout (1-based bytes / 0-based indices):
/// * Byte 1 (idx 0): SPN 114 Net Battery Current.
/// * Byte 2 (idx 1): SPN 115 Alternator Current.
/// * Bytes 3-4 (idx 2-3): SPN 167 Charging System Potential.
/// * Bytes 5-6 (idx 4-5): SPN 168 Battery Potential / Power Input 1.
/// * Bytes 7-8 (idx 6-7): SPN 158 Keyswitch Battery Potential.
///
/// Voltages are 16-bit little-endian at 0.05 V/bit. (VEP1 has no key-switch
/// field - that is ISO 11783-7 WBSD byte 8.)
#[derive(Debug, Clone, Copy)]
pub struct Vep1 {
    pub data: [u8; 8],
}

impl Default for Vep1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Vep1 {
    pub fn new() -> Self {
        Self::default()
    }

    /// Encode `volts` as a 16-bit little-endian voltage (0.05 V/bit) into the
    /// two bytes starting at `idx`, clamped to the valid measured range.
    fn set_voltage_at(&mut self, idx: usize, volts: f64) {
        let raw = volts_to_raw(volts);
        self.data[idx] = (raw & 0xFF) as u8;
        self.data[idx + 1] = (raw >> 8) as u8;
    }

    /// Decode a 16-bit little-endian voltage (0.05 V/bit) at `idx`. Returns
    /// `None` for reserved/error/not-available raw values (>= 0xFB00).
    fn get_voltage_at(&self, idx: usize) -> Option<f64> {
        let raw = u16::from_le_bytes([self.data[idx], self.data[idx + 1]]);
        raw_to_volts(raw)
    }

    /// Set SPN 168: Battery Potential / Power Input 1 (bytes 5-6, idx 4-5).
    pub fn set_battery_potential(&mut self, volts: f64) {
        self.set_voltage_at(4, volts);
    }

    /// Get SPN 168: Battery Potential / Power Input 1.
    pub fn get_battery_potential(&self) -> Option<f64> {
        self.get_voltage_at(4)
    }

    /// Set SPN 158: Keyswitch Battery Potential (bytes 7-8, idx 6-7).
    pub fn set_keyswitch_battery_potential(&mut self, volts: f64) {
        self.set_voltage_at(6, volts);
    }

    /// Get SPN 158: Keyswitch Battery Potential.
    pub fn get_keyswitch_battery_potential(&self) -> Option<f64> {
        self.get_voltage_at(6)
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

/// Convert volts to the 16-bit raw value (0.05 V/bit), clamped to the valid
/// measured range so a real value never lands in the reserved/error/NA block.
fn volts_to_raw(volts: f64) -> u16 {
    if volts <= 0.0 {
        return 0;
    }
    let raw = (volts / VEP1_VOLTAGE_RESOLUTION).round();
    if raw >= VEP1_VOLTAGE_RAW_MAX as f64 {
        VEP1_VOLTAGE_RAW_MAX
    } else {
        raw as u16
    }
}

/// Convert a raw 16-bit value to volts, or `None` if it is in the
/// reserved/error/not-available block (>= 0xFB00).
fn raw_to_volts(raw: u16) -> Option<f64> {
    if raw > VEP1_VOLTAGE_RAW_MAX {
        None
    } else {
        Some(raw as f64 * VEP1_VOLTAGE_RESOLUTION)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_battery_potential_wire_bytes() {
        let mut vep1 = Vep1::new();
        // 12.6 V / 0.05 = 252 = 0x00FC -> little-endian [FC, 00] at bytes 5-6.
        vep1.set_battery_potential(12.6);
        let bytes = vep1.to_bytes();
        assert_eq!(bytes[4], 0xFC);
        assert_eq!(bytes[5], 0x00);
        // The 16-bit word must read as 0x00FC, well below the 0xFE00 error block.
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 0x00FC);
        // Key switch byte and the SPN 158 bytes are untouched (default 0xFF).
        assert_eq!(bytes[6], 0xFF);
        assert_eq!(bytes[7], 0xFF);

        let v = vep1.get_battery_potential().unwrap();
        assert!((v - 12.6).abs() < 1e-9);
    }

    #[test]
    fn test_keyswitch_battery_potential_offset() {
        let mut vep1 = Vep1::new();
        vep1.set_keyswitch_battery_potential(13.8); // 276 = 0x0114
        let bytes = vep1.to_bytes();
        assert_eq!(bytes[6], 0x14);
        assert_eq!(bytes[7], 0x01);
        // SPN 168 region remains default.
        assert_eq!(bytes[4], 0xFF);
        assert_eq!(bytes[5], 0xFF);
    }

    #[test]
    fn test_voltage_clamped_below_error_block() {
        let mut vep1 = Vep1::new();
        // An absurdly high voltage must clamp to 0xFAFF, never into 0xFB00..,
        // so it is still parsed as a valid measurement.
        vep1.set_battery_potential(100_000.0);
        let bytes = vep1.to_bytes();
        let raw = u16::from_le_bytes([bytes[4], bytes[5]]);
        assert_eq!(raw, 0xFAFF);
        assert!(vep1.get_battery_potential().is_some());
    }

    #[test]
    fn test_voltage_zero_and_negative() {
        let mut vep1 = Vep1::new();
        vep1.set_battery_potential(0.0);
        assert_eq!(vep1.get_battery_potential(), Some(0.0));
        vep1.set_battery_potential(-5.0);
        assert_eq!(vep1.get_battery_potential(), Some(0.0));
    }

    #[test]
    fn test_default_voltage_reads_as_unavailable() {
        let vep1 = Vep1::new();
        // Default 0xFFFF is in the not-available block.
        assert_eq!(vep1.get_battery_potential(), None);
        assert_eq!(vep1.get_keyswitch_battery_potential(), None);
    }
}
