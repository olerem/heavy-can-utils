// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 Air Supply Pressure (AIR1), PGN 65198 (0xFEAE).
//!
//! The `air1d` emitter sends the pneumatic supply and the two service-brake
//! circuit pressures; the cluster reads them for its air-pressure gauges (and
//! the supply for the tach's supply-pressure LCD). Other fields stay NA.

use super::codec::{copy_fixed, decode_byte, encode_byte};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// 8 kPa/bit = 0.08 bar/bit (100 kPa = 1 bar), 0 offset.
const BAR_PER_BIT: f32 = 0.08;

/// Air Supply Pressure - the pressures an emitter sends and a cluster shows
/// (all 8 kPa/bit).
#[derive(Debug, Clone, Copy)]
pub struct Air1 {
    pub data: [u8; 8],
}

impl Default for Air1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Air1 {
    /// A fresh AIR1 with every field "not available" (`0xFF`).
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 46: Pneumatic supply pressure, byte 1. Clamped to the 0..20 bar range.
    pub fn set_pneumatic_supply_bar(&mut self, bar: f32) {
        self.data[0] = encode_byte(bar, BAR_PER_BIT, 0.0);
    }

    /// SPN 1087: Service brake air pressure circuit 1, byte 3. Clamped to 0..20 bar.
    pub fn set_service_brake_circuit1_bar(&mut self, bar: f32) {
        self.data[2] = encode_byte(bar, BAR_PER_BIT, 0.0);
    }

    /// SPN 1088: Service brake air pressure circuit 2, byte 4. Clamped to 0..20 bar.
    pub fn set_service_brake_circuit2_bar(&mut self, bar: f32) {
        self.data[3] = encode_byte(bar, BAR_PER_BIT, 0.0);
    }

    /// SPN 46: Pneumatic supply pressure, byte 1. `None` if error/NA.
    pub fn get_pneumatic_supply_bar(&self) -> Option<f32> {
        decode_byte(self.data[0], BAR_PER_BIT, 0.0)
    }

    /// SPN 1087: Service brake air pressure circuit 1, byte 3. `None` if error/NA.
    pub fn get_service_brake_circuit1_bar(&self) -> Option<f32> {
        decode_byte(self.data[2], BAR_PER_BIT, 0.0)
    }

    /// SPN 1088: Service brake air pressure circuit 2, byte 4. `None` if error/NA.
    pub fn get_service_brake_circuit2_bar(&self) -> Option<f32> {
        decode_byte(self.data[3], BAR_PER_BIT, 0.0)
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
    fn circuits_from_captured_frame() {
        // 18FEAE30#FFFF7171FFFFFFFF: both service-brake circuits 0x71 = 113
        // -> 113 * 0.08 = 9.04 bar; supply byte is not available.
        let a = Air1::from_bytes(&[0xFF, 0xFF, 0x71, 0x71, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert!((a.get_service_brake_circuit1_bar().unwrap() - 9.04).abs() < 0.01);
        assert!((a.get_service_brake_circuit2_bar().unwrap() - 9.04).abs() < 0.01);
        assert_eq!(a.get_pneumatic_supply_bar(), None);
    }

    #[test]
    fn low_pressure_frame() {
        // 18FEAE30#FFFF1010FFFFFFFF: 0x10 = 16 -> 1.28 bar (reservoirs low).
        let a = Air1::from_bytes(&[0xFF, 0xFF, 0x10, 0x10, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert!((a.get_service_brake_circuit1_bar().unwrap() - 1.28).abs() < 0.01);
    }

    #[test]
    fn pressure_encode_roundtrip() {
        let mut a = Air1::new();
        a.set_pneumatic_supply_bar(10.0);
        a.set_service_brake_circuit1_bar(9.0);
        a.set_service_brake_circuit2_bar(9.0);
        assert_eq!(a.data[0], 125); // 10.0 / 0.08
        assert_eq!(a.data[2], 112); // 9.0 / 0.08 = 112.5 -> 112
        assert!((a.get_pneumatic_supply_bar().unwrap() - 10.0).abs() < 0.08);
        assert!((a.get_service_brake_circuit1_bar().unwrap() - 9.0).abs() < 0.08);
        // Byte 2 (index 1) stays NA between supply and the circuits.
        assert_eq!(a.data[1], 0xFF);
    }

    #[test]
    fn pressure_clamps_over_range() {
        let mut a = Air1::new();
        a.set_pneumatic_supply_bar(25.0); // over 20 bar -> clamp to raw 250, not NA
        assert_eq!(a.data[0], 250);
        assert!((a.get_pneumatic_supply_bar().unwrap() - 20.0).abs() < 0.01);
    }
}
