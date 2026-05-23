// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 High Resolution Vehicle Distance (VDHR), PGN 65217 (0xFEC1).
//!
//! The `vdhrd` emitter sends the total vehicle distance; the cluster reads it as
//! its odometer.

use super::codec::{copy_fixed, decode_u32, encode_u32};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Raw counts per kilometre: 5 m/bit = 200 counts/km.
const COUNTS_PER_KM: f64 = 200.0;

/// High Resolution Vehicle Distance.
#[derive(Debug, Clone, Copy)]
pub struct Vdhr {
    pub data: [u8; 8],
}

impl Default for Vdhr {
    fn default() -> Self {
        // Both distance fields "not available".
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Vdhr {
    /// A fresh VDHR with both distance fields "not available".
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 917: High-resolution total vehicle distance, bytes 1-4 (LE), 5 m/bit.
    /// Clamped below the error/NA band so a large odometer never reads as NA.
    pub fn set_total_distance_km(&mut self, km: f32) {
        self.data[..4].copy_from_slice(&encode_u32(km as f64, COUNTS_PER_KM));
    }

    /// SPN 918: High-resolution trip distance, bytes 5-8 (LE), 5 m/bit.
    pub fn set_trip_distance_km(&mut self, km: f32) {
        self.data[4..].copy_from_slice(&encode_u32(km as f64, COUNTS_PER_KM));
    }

    /// SPN 917: High-resolution total vehicle distance, bytes 1-4 (LE),
    /// 5 m/bit. Returned in kilometres. `None` for the error/NA range.
    pub fn get_total_distance_km(&self) -> Option<f32> {
        decode_u32(
            [self.data[0], self.data[1], self.data[2], self.data[3]],
            COUNTS_PER_KM,
        )
    }

    /// SPN 918: High-resolution trip distance, bytes 5-8 (LE), 5 m/bit (km).
    pub fn get_trip_distance_km(&self) -> Option<f32> {
        decode_u32(
            [self.data[4], self.data[5], self.data[6], self.data[7]],
            COUNTS_PER_KM,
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
    fn odometer_from_captured_frame() {
        // 18FEC1EE#53FAF20000000000: total = 0x00F2FA53 = 15_923_795
        // -> * 5 m = 79_618_975 m = 79_619.0 km; trip 0.
        let v = Vdhr::from_bytes(&[0x53, 0xFA, 0xF2, 0x00, 0x00, 0x00, 0x00, 0x00]).unwrap();
        assert!((v.get_total_distance_km().unwrap() - 79_619.0).abs() < 1.0);
        assert_eq!(v.get_trip_distance_km(), Some(0.0));
    }

    #[test]
    fn not_available_is_none() {
        let v = Vdhr::from_bytes(&[0xFF; 8]).unwrap();
        assert_eq!(v.get_total_distance_km(), None);
    }

    #[test]
    fn total_distance_encode_roundtrip() {
        let mut v = Vdhr::new();
        v.set_total_distance_km(79_619.0);
        // 79_619 km * 200 = 15_923_800 = 0x00F2FA58.
        assert_eq!(&v.to_bytes()[..4], &[0x58, 0xFA, 0xF2, 0x00]);
        assert!((v.get_total_distance_km().unwrap() - 79_619.0).abs() < 0.005);
        // Trip field stays NA.
        assert_eq!(v.get_trip_distance_km(), None);
    }

    #[test]
    fn over_range_clamps_below_the_na_band() {
        let mut v = Vdhr::new();
        v.set_total_distance_km(f32::MAX);
        // Clamped below the NA band, so it still decodes (not NA).
        assert!(v.get_total_distance_km().is_some());
    }
}
