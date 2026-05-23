// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! The wheel-based (WBSD, B.3) and ground-based (GBSD, B.2) speed/distance
//! messages share an identical layout: bytes 1-2 speed at 0.001 m/s per bit,
//! bytes 3-6 distance at 0.001 m per bit. These helpers hold that shared
//! encoding so `Wbsd` and `Gbsd` do not each repeat it.

/// Encode a km/h speed into bytes 1-2 (0.001 m/s per bit, little-endian). Clamped
/// to the data range max (raw 64255) so an over-range value is transmitted at the
/// maximum, not a reserved error/NA code (J1939 clause 5.1.4).
pub(crate) fn encode_speed_kmh(speed: f32) -> [u8; 2] {
    // 1 km/h = 1000 / 3.6 mm/s.
    ((speed as f64 * 1000.0 / 3.6).clamp(0.0, 64_255.0) as u16).to_le_bytes()
}

/// Decode bytes 1-2 (0.001 m/s per bit) back to km/h.
pub(crate) fn decode_speed_kmh(bytes: [u8; 2]) -> f32 {
    // mm/s -> km/h: mm/s * 3.6 / 1000.
    u16::from_le_bytes(bytes) as f32 * 3.6 / 1000.0
}

/// Encode a distance in metres into bytes 3-6 (0.001 m per bit, little-endian).
/// The 4-byte field holds up to 4 211 081.215 m; beyond that it wraps. The
/// float->int cast saturates (negatives to 0), then the modulo keeps the value
/// inside the field range.
pub(crate) fn encode_distance_m(distance: f32) -> [u8; 4] {
    let mm = (distance as f64 * 1000.0) as u64;
    ((mm % 4_211_081_216) as u32).to_le_bytes()
}

/// Decode bytes 3-6 (0.001 m per bit) back to metres.
pub(crate) fn decode_distance_m(bytes: [u8; 4]) -> f32 {
    u32::from_le_bytes(bytes) as f32 / 1000.0
}
