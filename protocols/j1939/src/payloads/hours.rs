// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 Engine Hours / Revolutions (HOURS), PGN 65253 (0xFEE5).
//!
//! Carries the engine total hours of operation (SPN 247) and total revolutions
//! (SPN 249). Only the hours field is modelled here - an odometer-like
//! accumulator that advances with engine-running time.

use super::codec::{copy_fixed, decode_u32, encode_u32};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Raw counts per hour: 1 / 0.05 h/bit.
const COUNTS_PER_HOUR: f64 = 20.0;

/// Engine Hours / Revolutions.
#[derive(Debug, Clone, Copy)]
pub struct Hours {
    pub data: [u8; 8],
}

impl Default for Hours {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Hours {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 247: Engine total hours of operation, bytes 1-4 (LE), 0.05 h/bit.
    /// Clamped below the error/NA band so a large accumulator never reads as NA.
    pub fn set_engine_hours(&mut self, hours: f32) {
        self.data[..4].copy_from_slice(&encode_u32(hours as f64, COUNTS_PER_HOUR));
    }

    /// SPN 247: Engine total hours of operation. `None` for the error/NA range.
    pub fn get_engine_hours(&self) -> Option<f32> {
        decode_u32(
            [self.data[0], self.data[1], self.data[2], self.data[3]],
            COUNTS_PER_HOUR,
        )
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
    fn engine_hours_encode_roundtrip() {
        let mut h = Hours::new();
        h.set_engine_hours(3185.0);
        // 3185 h / 0.05 = 63700 = 0x0000F8D4.
        assert_eq!(&h.to_bytes()[..4], &[0xD4, 0xF8, 0x00, 0x00]);
        assert!((h.get_engine_hours().unwrap() - 3185.0).abs() < 0.05);
        // Revolutions field stays NA.
        assert_eq!(&h.to_bytes()[4..], &[0xFF; 4]);
    }

    #[test]
    fn default_is_not_available() {
        assert_eq!(Hours::new().get_engine_hours(), None);
    }

    #[test]
    fn from_bytes_invalid_length() {
        assert!(Hours::from_bytes(&[0u8; 7]).is_none());
    }
}
