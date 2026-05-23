// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use j1939::codec::{copy_fixed, get_bits, set_bits};
use j1939::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

use super::speed_distance::{
    decode_distance_m, decode_speed_kmh, encode_distance_m, encode_speed_kmh,
};

/// Ground-Based Speed and Distance (GBSD), PGN 65097 (0xFE49).
///
/// Defined in ISO 11783-7:2002 B.2 (used by the ISO 11783-9 tractor ECU). The
/// speed/distance layout mirrors WBSD (65096): bytes 1-2 ground-based speed
/// (A.5, 0.001 m/s per bit), bytes 3-6 ground-based distance (A.6, 0.001 m per
/// bit), default priority 3. Unlike WBSD there is no key-switch field; byte 8
/// bits 1-2 carry the ground-based direction (A.7, SPN 1861), used for the
/// Class 2 direction facility.
#[derive(Debug, Clone, Copy)]
pub struct Gbsd {
    pub data: [u8; 8],
}

impl Default for Gbsd {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Gbsd {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ground-Based Machine Speed (SPN 1037).
    /// 1 mm/s per bit, 0 offset. Bytes 1-2 (indices 0, 1).
    pub fn set_speed_kmh(&mut self, speed: f32) {
        self.data[..2].copy_from_slice(&encode_speed_kmh(speed));
    }

    /// Ground-Based Machine Distance (SPN 1038).
    /// 1 mm per bit, 0 offset. Bytes 3-6 (indices 2, 3, 4, 5).
    pub fn set_distance_m(&mut self, distance: f32) {
        self.data[2..6].copy_from_slice(&encode_distance_m(distance));
    }

    /// Ground-Based Machine Speed (getter), km/h.
    pub fn get_speed_kmh(&self) -> f32 {
        decode_speed_kmh([self.data[0], self.data[1]])
    }

    /// Ground-Based Machine Distance (getter), m.
    pub fn get_distance_m(&self) -> f32 {
        decode_distance_m([self.data[2], self.data[3], self.data[4], self.data[5]])
    }

    /// Ground-based machine direction (A.7, SPN 1861), byte 8 bits 1-2.
    /// 00 = reverse, 01 = forward, 10 = error, 11 = not available.
    pub fn set_direction(&mut self, dir: u8) {
        set_bits(&mut self.data, 7, 0, 2, dir);
    }

    pub fn get_direction(&self) -> u8 {
        get_bits(&self.data, 7, 0, 2)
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
    fn speed_roundtrip() {
        let mut g = Gbsd::new();
        g.set_speed_kmh(45.5);
        assert!((g.get_speed_kmh() - 45.5).abs() < 0.01);
    }

    #[test]
    fn distance_roundtrip() {
        let mut g = Gbsd::new();
        g.set_distance_m(12345.678);
        assert!((g.get_distance_m() - 12345.678).abs() < 0.001);
    }

    #[test]
    fn speed_encodes_at_1_mm_per_s_bytes_1_2() {
        // A.5: 0.001 m/s (1 mm/s) per bit, little-endian, bytes 1-2.
        let mut g = Gbsd::new();
        g.set_speed_kmh(36.0); // 36 km/h = 10 m/s = 10000 mm/s
        let b = g.to_bytes();
        assert_eq!([b[0], b[1]], 10_000u16.to_le_bytes());
    }

    #[test]
    fn distance_encodes_at_1_mm_bytes_3_6() {
        let mut g = Gbsd::new();
        g.set_distance_m(1000.0); // 1 000 000 mm
        assert_eq!(
            [
                g.to_bytes()[2],
                g.to_bytes()[3],
                g.to_bytes()[4],
                g.to_bytes()[5]
            ],
            1_000_000u32.to_le_bytes()
        );
    }

    #[test]
    fn default_is_all_not_available() {
        assert_eq!(Gbsd::new().to_bytes(), [0xFF; 8]);
    }

    #[test]
    fn speed_clamps_to_data_range() {
        let mut g = Gbsd::new();
        g.set_speed_kmh(300.0); // over the 64.255 m/s range
        assert_eq!([g.to_bytes()[0], g.to_bytes()[1]], 64_255u16.to_le_bytes());
    }

    #[test]
    fn direction_at_byte_8_bits_1_2() {
        // A.7: 2-bit direction at byte 8 bits 1-2.
        let mut g = Gbsd::new();
        g.set_direction(0b00); // reverse
        assert_eq!(g.get_direction(), 0b00);
        assert_eq!(g.to_bytes()[7] & 0b11, 0b00);
        assert_eq!(Gbsd::new().get_direction(), 0b11); // NA default
    }

    #[test]
    fn from_bytes_invalid_length() {
        assert!(Gbsd::from_bytes(&[0u8; 7]).is_none());
    }
}
