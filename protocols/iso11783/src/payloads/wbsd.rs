// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use j1939::codec::{copy_fixed, get_bits, set_bits};
use j1939::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

use super::speed_distance::{
    decode_distance_m, decode_speed_kmh, encode_distance_m, encode_speed_kmh,
};

/// Wheel-Based Speed and Distance (WBSD), PGN 65096 (0xFE48).
///
/// Defined in ISO 11783-7:2002 B.3 (used by the ISO 11783-9 tractor ECU):
/// bytes 1-2 wheel-based speed (A.8, 0.001 m/s per bit), bytes 3-6 wheel-based
/// distance (A.9, 0.001 m per bit), default priority 3.
#[derive(Debug, Clone, Copy)]
pub struct Wbsd {
    pub data: [u8; 8],
}

impl Default for Wbsd {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Wbsd {
    pub fn new() -> Self {
        Self::default()
    }

    /// Wheel-Based Machine Speed
    /// 1 mm/s per bit, 0 offset. Bytes 1-2 (indices 0, 1)
    pub fn set_speed_kmh(&mut self, speed: f32) {
        self.data[..2].copy_from_slice(&encode_speed_kmh(speed));
    }

    /// Wheel-Based Machine Distance
    /// 1 mm per bit, 0 offset. Bytes 3-6 (indices 2, 3, 4, 5)
    pub fn set_distance_m(&mut self, distance: f32) {
        self.data[2..6].copy_from_slice(&encode_distance_m(distance));
    }

    /// Wheel-Based Machine Speed (getter)
    /// 1 mm/s per bit, 0 offset. Bytes 1-2 (indices 0, 1)
    pub fn get_speed_kmh(&self) -> f32 {
        decode_speed_kmh([self.data[0], self.data[1]])
    }

    /// Wheel-Based Machine Distance (getter)
    /// 1 mm per bit, 0 offset. Bytes 3-6 (indices 2, 3, 4, 5)
    pub fn get_distance_m(&self) -> f32 {
        decode_distance_m([self.data[2], self.data[3], self.data[4], self.data[5]])
    }

    /// Key switch state (ISO 11783-7 A.11), 2-bit field at byte 8 (index 7),
    /// bits 3-4. 00 = off, 01 = not off, 10 = error, 11 = not available.
    pub fn set_key_switch_state(&mut self, state: u8) {
        set_bits(&mut self.data, 7, 2, 2, state);
    }

    pub fn get_key_switch_state(&self) -> u8 {
        get_bits(&self.data, 7, 2, 2)
    }

    /// Maximum time of tractor power (ISO 11783-7 A.12, SPN 1866), byte 7,
    /// 1 min/bit, 0 offset, range 0..250 minutes. The tractor advertises how
    /// long it will keep power available to implements after key-off.
    pub fn set_max_time_of_tractor_power_min(&mut self, minutes: u8) {
        self.data[6] = minutes.min(250);
    }

    /// Maximum time of tractor power (byte 7). `None` for the error/NA codes.
    pub fn get_max_time_of_tractor_power_min(&self) -> Option<u8> {
        match self.data[6] {
            254 | 255 => None,
            v => Some(v),
        }
    }

    /// Wheel-based machine direction (A.10, SPN 1864), byte 8 bits 1-2.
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
    fn test_speed_roundtrip() {
        let mut wbsd = Wbsd::new();
        let test_speed = 45.5;
        wbsd.set_speed_kmh(test_speed);
        let retrieved = wbsd.get_speed_kmh();
        // Due to 1 mm/s resolution (0.0036 km/h), expect close match
        assert!((retrieved - test_speed).abs() < 0.01);
    }

    #[test]
    fn test_distance_roundtrip() {
        let mut wbsd = Wbsd::new();
        let test_distance = 12345.678;
        wbsd.set_distance_m(test_distance);
        let retrieved = wbsd.get_distance_m();
        // Due to 1 mm resolution (0.001 m), expect close match
        assert!((retrieved - test_distance).abs() < 0.001);
    }

    #[test]
    fn test_from_bytes_roundtrip() {
        let mut wbsd = Wbsd::new();
        wbsd.set_speed_kmh(80.0);
        wbsd.set_distance_m(5000.5);

        let bytes = wbsd.to_bytes();
        let parsed = Wbsd::from_bytes(&bytes).unwrap();

        assert!((parsed.get_speed_kmh() - 80.0).abs() < 0.01);
        assert!((parsed.get_distance_m() - 5000.5).abs() < 0.001);
    }

    #[test]
    fn test_from_bytes_invalid_length() {
        let short_bytes = [0u8; 7];
        assert!(Wbsd::from_bytes(&short_bytes).is_none());
    }

    #[test]
    fn test_zero_values() {
        let mut wbsd = Wbsd::new();
        wbsd.set_speed_kmh(0.0);
        wbsd.set_distance_m(0.0);
        assert_eq!(wbsd.get_speed_kmh(), 0.0);
        assert_eq!(wbsd.get_distance_m(), 0.0);
    }

    // --- Spec-anchored exact-encoding tests (ISO 11783-7:2002) ---

    #[test]
    fn speed_encodes_at_1_mm_per_s_bytes_1_2() {
        // A.8: 0.001 m/s (1 mm/s) per bit, little-endian, bytes 1-2.
        let mut w = Wbsd::new();
        w.set_speed_kmh(36.0); // 36 km/h = 10 m/s = 10000 mm/s
        let b = w.to_bytes();
        assert_eq!([b[0], b[1]], 10_000u16.to_le_bytes()); // [0x10, 0x27]
        // The direction/state byte (8) and time-of-power byte (7) are untouched,
        // i.e. left "not available".
        assert_eq!(b[6], 0xFF);
        assert_eq!(b[7], 0xFF);
    }

    #[test]
    fn distance_encodes_at_1_mm_bytes_3_6() {
        // A.9: 0.001 m (1 mm) per bit, little-endian, bytes 3-6.
        let mut w = Wbsd::new();
        w.set_distance_m(1000.0); // 1 000 000 mm
        let b = w.to_bytes();
        assert_eq!([b[2], b[3], b[4], b[5]], 1_000_000u32.to_le_bytes());
    }

    #[test]
    fn default_is_all_not_available() {
        assert_eq!(Wbsd::new().to_bytes(), [0xFF; 8]);
    }

    #[test]
    fn key_switch_at_byte_8_bits_3_4() {
        // ISO 11783-7 A.11: 2-bit state in byte 8 bits 3-4. From the all-1s
        // default, "not off" (0b01) gives byte 8 = 0b1111_0111 (0xF7); the
        // speed/distance bytes stay untouched.
        let mut w = Wbsd::new();
        w.set_key_switch_state(0b01);
        assert_eq!(w.to_bytes()[7], 0b1111_0111);
        assert_eq!(w.get_key_switch_state(), 0b01);
        assert_eq!(w.to_bytes()[0], 0xFF);
    }

    #[test]
    fn max_time_of_tractor_power_at_byte_7() {
        // A.12: byte 7 (index 6), 1 min/bit. 2 minutes -> raw 2.
        let mut w = Wbsd::new();
        w.set_max_time_of_tractor_power_min(2);
        assert_eq!(w.to_bytes()[6], 2);
        assert_eq!(w.get_max_time_of_tractor_power_min(), Some(2));
        // The 0xFF default reads as not available.
        assert_eq!(Wbsd::new().get_max_time_of_tractor_power_min(), None);
        // Over-range clamps to 250, never a reserved code.
        w.set_max_time_of_tractor_power_min(255);
        assert_eq!(w.to_bytes()[6], 250);
    }

    #[test]
    fn direction_at_byte_8_bits_1_2() {
        // A.10: 2-bit direction at byte 8 bits 1-2.
        let mut w = Wbsd::new();
        w.set_direction(0b01); // forward
        assert_eq!(w.get_direction(), 0b01);
        assert_eq!(w.to_bytes()[7] & 0b11, 0b01);
        assert_eq!(Wbsd::new().get_direction(), 0b11); // NA default
        // Direction and key switch (bits 3-4) don't disturb each other.
        let mut w2 = Wbsd::new();
        w2.set_key_switch_state(0b01);
        w2.set_direction(0b00);
        assert_eq!(w2.get_key_switch_state(), 0b01);
        assert_eq!(w2.get_direction(), 0b00);
    }

    #[test]
    fn speed_clamps_to_data_range_not_reserved_codes() {
        // 300 km/h = 83.3 m/s exceeds the A.8 range (64.255 m/s); clamp to the max
        // valid raw 64255 (0xFAFF), not a reserved/NA code.
        let mut w = Wbsd::new();
        w.set_speed_kmh(300.0);
        assert_eq!([w.to_bytes()[0], w.to_bytes()[1]], 64_255u16.to_le_bytes());
    }

    #[test]
    fn distance_wraps_within_the_field_range() {
        // 5 000 000 m is past the 4 211 081.215 m field limit (A.9); it must wrap
        // to a valid value, never a reserved code.
        let mut w = Wbsd::new();
        w.set_distance_m(5_000_000.0);
        let b = w.to_bytes();
        let raw = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
        assert!(
            raw <= 4_211_081_215,
            "distance {raw} spilled into reserved codes"
        );
        assert_eq!(u64::from(raw), 5_000_000_000u64 % 4_211_081_216u64);
    }
}
