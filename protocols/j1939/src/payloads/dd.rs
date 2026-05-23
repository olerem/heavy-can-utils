// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 Dash Display (DD), PGN 65276 (0xFEFC).
//!
//! The `ddd` emitter sends the fuel level; the cluster reads it (its fuel gauge)
//! along with the washer-fluid level. Other DD fields stay "not available".

use super::codec::{copy_fixed, decode_byte, encode_byte};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Level fields (washer fluid, fuel) are 0.4 %/bit, 0 offset.
const PCT_PER_BIT: f32 = 0.4;

/// Dash Display - the levels an emitter sends and a cluster shows.
#[derive(Debug, Clone, Copy)]
pub struct Dd {
    pub data: [u8; 8],
}

impl Default for Dd {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Dd {
    /// A fresh DD with every field "not available" (`0xFF`).
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 80: Washer fluid level, byte 1, 0.4 %/bit. Clamped to 0..100 %.
    pub fn set_washer_fluid_pct(&mut self, pct: f32) {
        self.data[0] = encode_byte(pct, PCT_PER_BIT, 0.0);
    }

    /// SPN 96: Fuel level, byte 2, 0.4 %/bit, 0 offset. Clamped to 0..100 %.
    pub fn set_fuel_level_pct(&mut self, pct: f32) {
        self.data[1] = encode_byte(pct, PCT_PER_BIT, 0.0);
    }

    /// SPN 80: Washer fluid level, byte 1, 0.4 %/bit. `None` if error/NA.
    pub fn get_washer_fluid_pct(&self) -> Option<f32> {
        decode_byte(self.data[0], PCT_PER_BIT, 0.0)
    }

    /// SPN 96: Fuel level, byte 2, 0.4 %/bit, 0 offset. `None` if error/NA.
    pub fn get_fuel_level_pct(&self) -> Option<f32> {
        decode_byte(self.data[1], PCT_PER_BIT, 0.0)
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
    fn fuel_level_from_captured_frames() {
        // Fuel level sweeps across the capture (byte 2): 0x00 -> 0 %, 0x73 ->
        // ~46 %, 0xE3 -> ~90.8 %.
        let empty = Dd::from_bytes(&[0xFF, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert_eq!(empty.get_fuel_level_pct(), Some(0.0));
        let mid = Dd::from_bytes(&[0xFF, 0x73, 0xE6, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert!((mid.get_fuel_level_pct().unwrap() - 46.0).abs() < 0.5);
        let high = Dd::from_bytes(&[0xFF, 0xE3, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap();
        assert!((high.get_fuel_level_pct().unwrap() - 90.8).abs() < 0.5);
        // Washer fluid (byte 1) is not available in these frames.
        assert_eq!(high.get_washer_fluid_pct(), None);
    }

    #[test]
    fn fuel_level_encode_roundtrip() {
        let mut d = Dd::new();
        d.set_fuel_level_pct(80.0);
        assert_eq!(d.data[1], 200); // 80 / 0.4
        assert!((d.get_fuel_level_pct().unwrap() - 80.0).abs() < 0.4);
        // Washer stays NA; other bytes untouched.
        assert_eq!(d.data[0], 0xFF);
        assert_eq!(d.get_washer_fluid_pct(), None);
    }

    #[test]
    fn fuel_level_clamps_over_range() {
        let mut d = Dd::new();
        d.set_fuel_level_pct(150.0); // over 100 % -> clamp to raw 250, not NA
        assert_eq!(d.data[1], 250);
        assert!((d.get_fuel_level_pct().unwrap() - 100.0).abs() < 0.4);
    }
}
