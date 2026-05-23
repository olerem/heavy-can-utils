// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use super::codec::{copy_fixed, get_bits, set_bits};
use crate::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// ISO 11783-7 "Primary or rear hitch status" (B.7), PGN 65093 (0xFE45).
///
/// Byte layout (1-based bytes / 0-based indices), all fields per Annex A:
/// * Byte 1 (idx 0): Rear hitch position (A.19.2, SPN 1873), 0.4 %/bit.
/// * Byte 2 (idx 1): bits 8-7 in-work indication (A.19.6, SPN 1877); bits 6-4 position limit status
///   (A.19.12, SPN 5151); bits 3-1 reserved.
/// * Byte 3 (idx 2): Rear nominal lower link force (A.19.10, SPN 1881), 0.8 %/bit, -100 % offset.
/// * Bytes 4-5 (idx 3-4): Rear draft (A.19.8, SPN 1879), 10 N/bit, -320 000 N offset.
/// * Byte 6 (idx 5): bits 8-7 reserved; bits 6-1 exit/reason code (A.19.14, SPN 5819).
/// * Bytes 7-8 (idx 6-7): reserved.
///
/// Named `Ahr1` here for brevity.
#[derive(Debug, Clone, Copy)]
pub struct Ahr1 {
    pub data: [u8; 8],
}

impl Default for Ahr1 {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl Ahr1 {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 1873: Rear Hitch Position
    /// 0.4 %/bit, 0 offset. Byte 1 (index 0)
    /// Range: 0x00 (0%) to 0xFA (100%)
    pub fn set_rear_hitch_position(&mut self, percent: f64) {
        let mut wire_val = (percent / 0.4) as u8;
        if wire_val > 0xFA {
            wire_val = 0xFA;
        }
        self.data[0] = wire_val;
    }

    pub fn get_rear_hitch_position(&self) -> f64 {
        (self.data[0] as f64) * 0.4
    }

    /// SPN 1877: Rear hitch in-work indication (A.19.6).
    /// Byte 2 (index 1) bits 8-7, i.e. 0-based bit shift 6.
    /// 00 = out-of-work, 01 = in-work, 10 = error, 11 = not available.
    pub fn set_implement_in_work_indication(&mut self, status: u8) {
        set_bits(&mut self.data, 1, 6, 2, status);
    }
    pub fn get_implement_in_work_indication(&self) -> u8 {
        get_bits(&self.data, 1, 6, 2)
    }

    /// SPN 5151: Rear hitch position limit status (A.19.12), 3-bit code at byte 2
    /// bits 6-4. 000 = not limited, 001 = operator limited, 010 = limited high,
    /// 011 = limited low, 110 = non-recoverable fault, 111 = not available.
    pub fn set_rear_hitch_position_limit_status(&mut self, status: u8) {
        set_bits(&mut self.data, 1, 3, 3, status);
    }
    pub fn get_rear_hitch_position_limit_status(&self) -> u8 {
        get_bits(&self.data, 1, 3, 3)
    }

    /// SPN 1881: Rear nominal lower link force (A.19.10), byte 3.
    /// 0.8 %/bit, -100 % offset; data range -100 % to +100 % (raw 0..=250).
    pub fn set_rear_nominal_lower_link_force(&mut self, percent: f64) {
        let wire = ((percent + 100.0) / 0.8).clamp(0.0, 250.0) as u8;
        self.data[2] = wire;
    }
    pub fn get_rear_nominal_lower_link_force(&self) -> f64 {
        (self.data[2] as f64) * 0.8 - 100.0
    }

    /// SPN 1879: Rear draft (A.19.8), bytes 4-5 little-endian.
    /// 10 N/bit, -320 000 N offset; data range -320 000 N to +322 550 N
    /// (raw 0..=64255). Positive opposes the tractor's heading.
    pub fn set_rear_draft(&mut self, newtons: f64) {
        let wire = ((newtons + 320_000.0) / 10.0).clamp(0.0, 64_255.0) as u16;
        let bytes = wire.to_le_bytes();
        self.data[3] = bytes[0];
        self.data[4] = bytes[1];
    }
    pub fn get_rear_draft(&self) -> f64 {
        let wire = u16::from_le_bytes([self.data[3], self.data[4]]);
        (wire as f64) * 10.0 - 320_000.0
    }

    /// SPN 5819: Rear hitch exit/reason code (A.19.14), 6-bit code at byte 6
    /// bits 6-1. 000000 = no reason/all clear ... 111111 = not available.
    pub fn set_rear_hitch_exit_reason_code(&mut self, code: u8) {
        set_bits(&mut self.data, 5, 0, 6, code);
    }
    pub fn get_rear_hitch_exit_reason_code(&self) -> u8 {
        get_bits(&self.data, 5, 0, 6)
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
    fn test_hitch_position_roundtrip() {
        let mut ahr1 = Ahr1::new();
        let test_percent = 75.2; // 75.2 / 0.4 = 188
        ahr1.set_rear_hitch_position(test_percent);
        let retrieved = ahr1.get_rear_hitch_position();
        assert!((retrieved - test_percent).abs() < 0.4);
    }

    #[test]
    fn test_in_work_indication_roundtrip() {
        let mut ahr1 = Ahr1::new();
        for status in 0..=3 {
            ahr1.set_implement_in_work_indication(status);
            assert_eq!(ahr1.get_implement_in_work_indication(), status);
            // Ensure the non-field bits (1-6) are padded with 1s.
            assert_eq!(ahr1.data[1] & 0x3F, 0x3F);
        }
    }

    #[test]
    fn test_in_work_indication_wire_bytes() {
        // B.7: in-work is byte 2 bits 8-7 (SPN 1877). Only those two bits carry
        // data; everything else is not-available (1).
        let cases = [(0b00u8, 0x3Fu8), (0b01, 0x7F), (0b10, 0xBF), (0b11, 0xFF)];
        for (status, expected) in cases {
            let mut ahr1 = Ahr1::new();
            ahr1.set_implement_in_work_indication(status);
            assert_eq!(ahr1.data[1], expected, "status {status:#04b}");
        }
    }

    #[test]
    fn nominal_lower_link_force_scales_and_endpoints() {
        // A.19.10: 0.8 %/bit, -100 % offset, range -100..+100 % (raw 0..250).
        let mut a = Ahr1::new();
        a.set_rear_nominal_lower_link_force(-100.0);
        assert_eq!(a.data[2], 0x00);
        a.set_rear_nominal_lower_link_force(0.0);
        assert_eq!(a.data[2], 125); // (0+100)/0.8
        assert!((a.get_rear_nominal_lower_link_force() - 0.0).abs() < 0.8);
        a.set_rear_nominal_lower_link_force(100.0);
        assert_eq!(a.data[2], 0xFA); // 250
    }

    #[test]
    fn rear_draft_scales_and_endpoints() {
        // A.19.8: 10 N/bit, -320000 N offset, range -320000..+322550 N.
        let mut a = Ahr1::new();
        a.set_rear_draft(-320_000.0);
        assert_eq!([a.data[3], a.data[4]], 0u16.to_le_bytes());
        a.set_rear_draft(0.0);
        assert_eq!([a.data[3], a.data[4]], 32_000u16.to_le_bytes());
        assert!((a.get_rear_draft() - 0.0).abs() < 10.0);
        a.set_rear_draft(322_550.0);
        assert_eq!([a.data[3], a.data[4]], 64_255u16.to_le_bytes());
    }

    #[test]
    fn byte_2_status_fields_and_exit_code_pack() {
        let mut a = Ahr1::new();
        // Byte 2: in-work 8-7, position limit status 6-4 (3 bits), 3-1 reserved.
        a.set_implement_in_work_indication(0b01);
        a.set_rear_hitch_position_limit_status(0b011);
        assert_eq!(a.data[1], 0b0101_1111);
        assert_eq!(a.get_implement_in_work_indication(), 0b01);
        assert_eq!(a.get_rear_hitch_position_limit_status(), 0b011);
        // Byte 6: exit/reason code 6-1 (6 bits), bits 8-7 reserved (stay 1).
        a.set_rear_hitch_exit_reason_code(0b00_0101);
        assert_eq!(a.data[5], 0b1100_0101);
        assert_eq!(a.get_rear_hitch_exit_reason_code(), 0b00_0101);
    }

    #[test]
    fn test_hitch_position_endpoints() {
        let mut ahr1 = Ahr1::new();
        // 0% -> raw 0x00 (fully lowered/grounded).
        ahr1.set_rear_hitch_position(0.0);
        assert_eq!(ahr1.data[0], 0x00);
        // 100% -> raw 0xFA (fully raised/transport).
        ahr1.set_rear_hitch_position(100.0);
        assert_eq!(ahr1.data[0], 0xFA);
    }
}
