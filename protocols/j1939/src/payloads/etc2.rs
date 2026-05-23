// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71 Electronic Transmission Controller 2 (ETC2), PGN 61445 (0xF005).
//!
//! The `etc2d` emitter sends the selected and current gear; the cluster reads
//! them for its gear display. Other ETC2 fields stay "not available".

use super::codec::copy_fixed;
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// Electronic Transmission Controller 2 - gear fields.
#[derive(Debug, Clone, Copy)]
pub struct Etc2 {
    pub data: [u8; 8],
}

impl Default for Etc2 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Etc2 {
    /// A fresh ETC2 with every field "not available" (`0xFF`).
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 524: Selected gear, byte 1, 1 gear/bit, -125 offset.
    /// 0 = neutral, positive = forward, negative = reverse.
    pub fn set_selected_gear(&mut self, gear: i8) {
        self.data[0] = gear_to_raw(gear);
    }

    /// SPN 523: Current gear, byte 4, 1 gear/bit, -125 offset.
    pub fn set_current_gear(&mut self, gear: i8) {
        self.data[3] = gear_to_raw(gear);
    }

    /// SPN 524: Selected gear, byte 1, 1 gear/bit, -125 offset.
    /// 0 = neutral, positive = forward, negative = reverse. `None` if error/NA.
    pub fn get_selected_gear(&self) -> Option<i8> {
        gear(self.data[0])
    }

    /// SPN 523: Current gear, byte 4, 1 gear/bit, -125 offset. `None` if error/NA.
    pub fn get_current_gear(&self) -> Option<i8> {
        gear(self.data[3])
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

fn gear(raw: u8) -> Option<i8> {
    match raw {
        254 | 255 => None,
        v => Some((v as i16 - 125) as i8),
    }
}

/// Encode a gear at 1 gear/bit, -125 offset, clamped to the 0..250 raw data
/// range so it never lands on the error/NA codes.
fn gear_to_raw(gear: i8) -> u8 {
    (gear as i16 + 125).clamp(0, 250) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gear_from_captured_frame() {
        // 18F00503#7DFFFF7D20202020: selected byte 1 = 0x7D = 125 -> gear 0
        // (neutral); current byte 4 = 0x7D -> 0. Parked in neutral.
        let e = Etc2::from_bytes(&[0x7D, 0xFF, 0xFF, 0x7D, 0x20, 0x20, 0x20, 0x20]).unwrap();
        assert_eq!(e.get_selected_gear(), Some(0));
        assert_eq!(e.get_current_gear(), Some(0));
    }

    #[test]
    fn forward_and_reverse_gears() {
        // raw 126 -> +1 (first forward), raw 124 -> -1 (reverse).
        let fwd = Etc2::from_bytes(&[126, 0, 0, 126, 0, 0, 0, 0]).unwrap();
        assert_eq!(fwd.get_selected_gear(), Some(1));
        let rev = Etc2::from_bytes(&[124, 0, 0, 124, 0, 0, 0, 0]).unwrap();
        assert_eq!(rev.get_current_gear(), Some(-1));
    }

    #[test]
    fn gear_encode_roundtrip() {
        let mut e = Etc2::new();
        e.set_selected_gear(0); // neutral
        e.set_current_gear(3);
        assert_eq!(e.data[0], 125); // 0 + 125
        assert_eq!(e.data[3], 128); // 3 + 125
        assert_eq!(e.get_selected_gear(), Some(0));
        assert_eq!(e.get_current_gear(), Some(3));
        // Reverse encodes below the neutral point.
        e.set_selected_gear(-2);
        assert_eq!(e.data[0], 123);
        assert_eq!(e.get_selected_gear(), Some(-2));
    }
}
