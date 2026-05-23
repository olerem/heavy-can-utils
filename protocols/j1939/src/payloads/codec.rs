// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared wire-encoding helpers for the payload structs: fixed-buffer parsing,
//! bit-field packing, and the SPN scaling codecs (single-byte, 16-bit speed,
//! 32-bit accumulator). Each payload keeps its own typed accessors; these remove
//! the copy-paste in how those accessors touch the wire buffer. Public and
//! re-exported as `j1939::codec` so the `iso11783` payloads share it too.

/// Highest raw value a 16-bit "data range" SPN may carry: raw 0xFB00..=0xFFFF
/// are the reserved/error/not-available codes (J1939 clause 5.1.4), so an
/// over-range physical value clamps here instead of spilling into them.
const DATA16_MAX_RAW: u16 = 64_255;

/// Highest raw count below the 32-bit error/not-available band (0xFB000000).
const ACCUM_MAX_RAW: u32 = 0xFAFF_FFFF;
/// First raw count in the 32-bit error/not-available band.
const ACCUM_NA_FLOOR: u32 = 0xFB00_0000;

/// Copy the first `N` bytes of `bytes` into a fixed array, or `None` if `bytes`
/// is shorter than `N`. The shared body of every fixed-length `from_bytes`.
pub fn copy_fixed<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    if bytes.len() < N {
        return None;
    }
    let mut data = [0u8; N];
    data.copy_from_slice(&bytes[..N]);
    Some(data)
}

/// Write a `width`-bit field at byte `idx`, 0-based bit `shift`, leaving the
/// other bits (their not-available/reserved padding) untouched.
pub fn set_bits(data: &mut [u8], idx: usize, shift: u8, width: u8, val: u8) {
    let field = (1u8 << width) - 1;
    let mask = !(field << shift);
    data[idx] = (data[idx] & mask) | ((val & field) << shift);
}

/// Read a `width`-bit field at byte `idx`, 0-based bit `shift`.
pub fn get_bits(data: &[u8], idx: usize, shift: u8, width: u8) -> u8 {
    let field = (1u8 << width) - 1;
    (data[idx] >> shift) & field
}

/// Decode a single-byte SPN as `raw * scale + offset`, mapping the error/NA raw
/// codes (254/255) to `None`.
pub fn decode_byte(raw: u8, scale: f32, offset: f32) -> Option<f32> {
    match raw {
        254 | 255 => None,
        v => Some(v as f32 * scale + offset),
    }
}

/// Encode a physical value into a single-byte SPN (`(phys - offset) / scale`),
/// clamped to the 0..250 data range so it never lands on the error/NA codes.
pub fn encode_byte(phys: f32, scale: f32, offset: f32) -> u8 {
    ((phys - offset) / scale).clamp(0.0, 250.0) as u8
}

/// Decode a 16-bit little-endian SPN at `per_bit` resolution (no NA handling;
/// the speed fields that use this do not return "not available").
pub fn decode_u16(bytes: [u8; 2], per_bit: f64) -> f64 {
    u16::from_le_bytes(bytes) as f64 * per_bit
}

/// Encode a physical value into a 16-bit little-endian SPN at `per_bit`
/// resolution, clamped to the data range max so it never lands on a reserved code.
pub fn encode_u16(phys: f64, per_bit: f64) -> [u8; 2] {
    ((phys / per_bit).clamp(0.0, DATA16_MAX_RAW as f64) as u16).to_le_bytes()
}

/// Decode a 32-bit little-endian accumulator (`counts_per_unit` raw counts per
/// physical unit), mapping the error/NA band (>= 0xFB000000) to `None`.
pub fn decode_u32(bytes: [u8; 4], counts_per_unit: f64) -> Option<f32> {
    let raw = u32::from_le_bytes(bytes);
    if raw >= ACCUM_NA_FLOOR {
        None
    } else {
        Some((raw as f64 / counts_per_unit) as f32)
    }
}

/// Encode a physical value into a 32-bit little-endian accumulator at
/// `counts_per_unit`, clamped below the error/NA band so it never reads back as
/// not-available. Widened to f64 first: an f32 near the band limit steps by 256
/// and would round up into the NA band.
pub fn encode_u32(phys: f64, counts_per_unit: f64) -> [u8; 4] {
    ((phys * counts_per_unit).clamp(0.0, ACCUM_MAX_RAW as f64) as u32).to_le_bytes()
}
