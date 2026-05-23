// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 Engine Temperature 1 (ET1), PGN 65262 (0xFEEE).
//!
//! Coolant temperature (SPN 110) is both encoded (by the `et1d` emitter) and
//! decoded (by the cluster's temperature gauge); the other ET1 fields stay at
//! their "not available" default.

use super::codec::{copy_fixed, decode_byte, encode_byte};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// SPN 110 coolant temperature: 1 degC/bit, -40 degC offset.
const COOLANT_OFFSET_C: f32 = -40.0;

/// Engine Temperature 1 - the coolant temperature an emitter sends and a
/// cluster reads for its temperature gauge.
#[derive(Debug, Clone, Copy)]
pub struct Et1 {
    pub data: [u8; 8],
}

impl Default for Et1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Et1 {
    /// A fresh ET1 with every field "not available" (`0xFF`).
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 110: Engine coolant temperature, byte 1, 1 degC/bit, -40 degC offset.
    /// The physical value is clamped to the -40..210 degC data range (raw 0..250)
    /// so an over-range reading never spills into the error/NA codes.
    pub fn set_coolant_temp_c(&mut self, celsius: f32) {
        self.data[0] = encode_byte(celsius, 1.0, COOLANT_OFFSET_C);
    }

    /// SPN 110: Engine coolant temperature, byte 1, 1 degC/bit, -40 degC offset.
    /// Returns `None` for the error/not-available raw codes (254/255).
    pub fn get_coolant_temp_c(&self) -> Option<f32> {
        decode_byte(self.data[0], 1.0, COOLANT_OFFSET_C)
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
    fn coolant_temp_from_captured_frame() {
        // 18FEEE00#28FF1F22FFFFFFFF: byte 1 = 0x28 = 40 -> 0 degC (cold engine).
        let e = Et1::from_bytes(&[0x28, 0xFF, 0x1F, 0x22, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert_eq!(e.get_coolant_temp_c(), Some(0.0));
    }

    #[test]
    fn not_available_is_none() {
        let e = Et1::from_bytes(&[0xFF; 8]).unwrap();
        assert_eq!(e.get_coolant_temp_c(), None);
    }

    #[test]
    fn coolant_temp_encode_roundtrip() {
        let mut e = Et1::new();
        e.set_coolant_temp_c(88.0);
        assert_eq!(e.data[0], 128); // 88 + 40
        assert_eq!(e.get_coolant_temp_c(), Some(88.0));
        // Other fields untouched at NA.
        assert_eq!(&e.to_bytes()[1..], &[0xFF; 7]);
    }

    #[test]
    fn coolant_temp_clamps_over_range() {
        let mut e = Et1::new();
        e.set_coolant_temp_c(400.0); // over 210 degC -> clamp to raw 250, not NA
        assert_eq!(e.data[0], 250);
        assert_eq!(e.get_coolant_temp_c(), Some(210.0));
    }
}
