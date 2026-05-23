// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use crate::spn::{SAE_J1939_SPN_BYTE_NOT_AVAILABLE, SAE_J1939_SPN_STATE_NOT_AVAILABLE};
#[cfg(not(feature = "std"))]
extern crate alloc;
#[cfg(not(feature = "std"))]
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::vec::Vec;

#[derive(Debug, Clone, Copy)]
pub struct Dtc {
    pub spn: u32,
    pub fmi: u8,
    pub occurrence_count: u8,
}

impl Dtc {
    pub fn to_bytes(&self) -> [u8; 4] {
        let mut bytes = [0u8; 4];
        bytes[0] = (self.spn & 0xFF) as u8;
        bytes[1] = ((self.spn >> 8) & 0xFF) as u8;
        // Bits 0-4 are FMI, bits 5-7 are SPN bits 16-18
        bytes[2] = (self.fmi & 0x1F) | (((self.spn >> 16) & 0x07) as u8) << 5;
        // Bit 7 is CM (set to 0), bits 0-6 are Occurrence Count
        bytes[3] = self.occurrence_count & 0x7F;
        bytes
    }
}

/// Decode the 19-bit SPN from the first three DTC bytes, honoring the SPN
/// Conversion Method bit (J1939-73).
///
/// * `cm == 0` - the current method: SPN low byte, mid byte, then the top 3 bits in byte 3 bits
///   5-7.
/// * `cm == 1` - the legacy "version 1" method: 4 MSBs of byte 1, byte 2, and the 3 bits in byte 3
///   bits 5-7. Emitters such as the MAN TGX/TGA instrument cluster still use this (confirmed
///   against that hardware); decoding CM=1 frames with the current method yields nonsense SPNs.
fn decode_spn(b0: u8, b1: u8, b2: u8, cm: u8) -> u32 {
    if cm == 0 {
        (b0 as u32) | ((b1 as u32) << 8) | (((b2 >> 5) as u32) << 16)
    } else {
        (((b0 & 0x0F) as u32) << 11) | ((b1 as u32) << 3) | ((b2 >> 5) as u32)
    }
}

/// SAE J1939 Active Diagnostic Trouble Code (DM1)
/// PGN: 65226
#[derive(Debug, Clone)]
pub struct Dm1 {
    pub lamp_status: u8,
    pub lamp_flash: u8,
    pub dtcs: Vec<Dtc>,
}

impl Default for Dm1 {
    fn default() -> Self {
        let not_avail_lamp = SAE_J1939_SPN_STATE_NOT_AVAILABLE // Protect
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 2) // Amber
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 4) // Stop
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 6); // MIL

        let not_avail_flash = SAE_J1939_SPN_STATE_NOT_AVAILABLE
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 2)
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 4)
            | (SAE_J1939_SPN_STATE_NOT_AVAILABLE << 6);

        Self {
            lamp_status: not_avail_lamp,
            lamp_flash: not_avail_flash,
            dtcs: Vec::new(),
        }
    }
}

impl Dm1 {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set SPN 1213: Malfunction Indicator Lamp Status
    pub fn set_mil_status(&mut self, state: u8) {
        let shift = 6;
        let mask = !(0b11 << shift);
        self.lamp_status = (self.lamp_status & mask) | ((state & 0b11) << shift);
    }

    /// Set SPN 3038: Malfunction Indicator Lamp Flash
    pub fn set_mil_flash(&mut self, state: u8) {
        let shift = 6;
        let mask = !(0b11 << shift);
        self.lamp_flash = (self.lamp_flash & mask) | ((state & 0b11) << shift);
    }

    pub fn set_all_lamps_off(&mut self) {
        let state = 0b00; // Off
        let mask = !(0b11 | (0b11 << 2) | (0b11 << 4) | (0b11 << 6));
        self.lamp_status = (self.lamp_status & mask)
            | (state & 0b11)
            | ((state & 0b11) << 2)
            | ((state & 0b11) << 4)
            | ((state & 0b11) << 6);
    }

    /// Get SPN 1213: Malfunction Indicator Lamp Status
    pub fn get_mil_status(&self) -> u8 {
        (self.lamp_status >> 6) & 0b11
    }

    /// Get SPN 3038: Malfunction Indicator Lamp Flash
    pub fn get_mil_flash(&self) -> u8 {
        (self.lamp_flash >> 6) & 0b11
    }

    /// Get Protect Lamp Status (bits 0-1)
    pub fn get_protect_lamp_status(&self) -> u8 {
        self.lamp_status & 0b11
    }

    /// Get Amber Warning Lamp Status (bits 2-3)
    pub fn get_amber_warning_lamp_status(&self) -> u8 {
        (self.lamp_status >> 2) & 0b11
    }

    /// Get Red Stop Lamp Status (bits 4-5)
    pub fn get_red_stop_lamp_status(&self) -> u8 {
        (self.lamp_status >> 4) & 0b11
    }

    /// Decode a received DM1: the two lamp bytes plus any DTCs (4 bytes each,
    /// conversion-method 1). A single-frame DM1 carries at most one DTC; a
    /// multi-DTC DM1 arrives via transport protocol (kernel-reassembled) as a
    /// longer buffer, which this handles. The "no active DTC" padding
    /// (`00 00 00 00` or `FF FF FF FF`) is skipped.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 2 {
            return None;
        }
        let mut dtcs = Vec::new();
        let mut i = 2;
        while i + 4 <= bytes.len() {
            let c = &bytes[i..i + 4];
            if c != [0xFF, 0xFF, 0xFF, 0xFF] && c != [0x00, 0x00, 0x00, 0x00] {
                // Bit 7 of byte 4 is the SPN Conversion Method; FMI (byte 3
                // bits 0-4) and OC (byte 4 bits 0-6) are the same either way.
                let cm = c[3] >> 7;
                dtcs.push(Dtc {
                    spn: decode_spn(c[0], c[1], c[2], cm),
                    fmi: c[2] & 0x1F,
                    occurrence_count: c[3] & 0x7F,
                });
            }
            i += 4;
        }
        Some(Self {
            lamp_status: bytes[0],
            lamp_flash: bytes[1],
            dtcs,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.push(self.lamp_status);
        payload.push(self.lamp_flash);

        if self.dtcs.is_empty() {
            payload.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
            payload.extend_from_slice(&[
                SAE_J1939_SPN_BYTE_NOT_AVAILABLE,
                SAE_J1939_SPN_BYTE_NOT_AVAILABLE,
            ]);
        } else {
            for dtc in &self.dtcs {
                payload.extend_from_slice(&dtc.to_bytes());
            }
            while payload.len() < 8 {
                payload.push(SAE_J1939_SPN_BYTE_NOT_AVAILABLE);
            }
        }

        payload
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_bytes_healthy_captured_frame() {
        // 18FECA00#00FF000000000000 (real, from every ECU in the capture):
        // all warning lamps off, no active DTC.
        let dm1 = Dm1::from_bytes(&[0x00, 0xFF, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(dm1.get_red_stop_lamp_status(), 0);
        assert_eq!(dm1.get_amber_warning_lamp_status(), 0);
        assert!(dm1.dtcs.is_empty());
    }

    #[test]
    fn from_bytes_decodes_real_man_cluster_dm1_cm1() {
        // A real DM1 from the MAN cluster (SA 0x17), reassembled from its BAM
        // (github.com/mihai-demian/truck): 6 packets, 42 bytes, 10 DTCs, each
        // using SPN conversion method 1 (CM bit set). Method-4 decoding would
        // give scattered nonsense SPNs; method 1 gives the clustered real ones.
        let payload = [
            0xC0, 0xFF, // lamp status / flash
            0x13, 0xF8, 0x24, 0xFE, // DTC1
            0x23, 0xF7, 0x64, 0xFE, // DTC2
            0x23, 0xF7, 0x24, 0xFE, // DTC3
            0x53, 0xF5, 0x24, 0xFE, // DTC4
            0x53, 0xF7, 0x44, 0xFE, // DTC5
            0x53, 0xF7, 0x84, 0xFE, // DTC6
            0x44, 0x01, 0x24, 0x81, // DTC7
            0x43, 0xF5, 0xC4, 0xFE, // DTC8
            0x43, 0xF5, 0xE4, 0xFE, // DTC9
            0x43, 0xF8, 0x64, 0x81, // DTC10
        ];
        let dm1 = Dm1::from_bytes(&payload).unwrap();
        assert_eq!(dm1.dtcs.len(), 10);
        // CM=1 (method 1) SPNs land in a tight, sensible band; FMI 4 throughout.
        assert_eq!(dm1.dtcs[0].spn, 8129);
        assert_eq!(dm1.dtcs[0].fmi, 4);
        assert_eq!(dm1.dtcs[0].occurrence_count, 126);
        assert_eq!(dm1.dtcs[6].spn, 8201);
        assert_eq!(dm1.dtcs[6].occurrence_count, 1);
        assert!(dm1.dtcs.iter().all(|d| d.fmi == 4));
        assert!(dm1.dtcs.iter().all(|d| (8100..8210).contains(&d.spn)));
    }

    #[test]
    fn from_bytes_decodes_lamp_and_single_dtc() {
        // Red-stop lamp on (byte0 bits5-6 = 01 -> 0x10) + one DTC round-trips.
        let dtc = Dtc {
            spn: 1234,
            fmi: 5,
            occurrence_count: 3,
        };
        let mut bytes = [0x10u8, 0xFF, 0, 0, 0, 0];
        bytes[2..6].copy_from_slice(&dtc.to_bytes());
        let dm1 = Dm1::from_bytes(&bytes).unwrap();
        assert_eq!(dm1.get_red_stop_lamp_status(), 0b01);
        assert_eq!(dm1.dtcs.len(), 1);
        assert_eq!(dm1.dtcs[0].spn, 1234);
        assert_eq!(dm1.dtcs[0].fmi, 5);
        assert_eq!(dm1.dtcs[0].occurrence_count, 3);
    }

    #[test]
    fn test_mil_status_roundtrip() {
        let mut dm1 = Dm1::new();
        for state in 0..=3 {
            dm1.set_mil_status(state);
            assert_eq!(dm1.get_mil_status(), state);
        }
    }

    #[test]
    fn test_mil_flash_roundtrip() {
        let mut dm1 = Dm1::new();
        for state in 0..=3 {
            dm1.set_mil_flash(state);
            assert_eq!(dm1.get_mil_flash(), state);
        }
    }

    #[test]
    fn test_all_lamps_off() {
        let mut dm1 = Dm1::new();
        dm1.set_all_lamps_off();
        assert_eq!(dm1.get_protect_lamp_status(), 0b00);
        assert_eq!(dm1.get_amber_warning_lamp_status(), 0b00);
        assert_eq!(dm1.get_red_stop_lamp_status(), 0b00);
        assert_eq!(dm1.get_mil_status(), 0b00);
    }

    #[test]
    fn test_dtc_encoding() {
        let dtc = Dtc {
            spn: 1234,
            fmi: 5,
            occurrence_count: 10,
        };
        let bytes = dtc.to_bytes();
        // Byte 0: SPN[0:7] = 1234 & 0xFF = 0xD2
        assert_eq!(bytes[0], 0xD2);
        // Byte 1: SPN[8:15] = (1234 >> 8) & 0xFF = 0x04
        assert_eq!(bytes[1], 0x04);
        // Byte 2: FMI[0:4] | SPN[16:18] << 5 = 5 | 0 = 0x05
        assert_eq!(bytes[2], 0x05);
        // Byte 3: OC[0:6] | CM << 7 = 10 & 0x7F = 0x0A
        assert_eq!(bytes[3], 0x0A);
    }

    #[test]
    fn test_dm1_no_dtcs_serialization() {
        let dm1 = Dm1::new();
        let bytes = dm1.to_bytes();
        // Should have 8 bytes minimum (lamp_status, lamp_flash, 4 zero bytes, 2 N/A bytes)
        assert_eq!(bytes.len(), 8);
        assert_eq!(bytes[2..6], [0x00, 0x00, 0x00, 0x00]);
        assert_eq!(bytes[6], SAE_J1939_SPN_BYTE_NOT_AVAILABLE);
        assert_eq!(bytes[7], SAE_J1939_SPN_BYTE_NOT_AVAILABLE);
    }

    #[test]
    fn test_dm1_with_dtcs_serialization() {
        let mut dm1 = Dm1::new();
        dm1.set_mil_status(0b10);
        dm1.dtcs.push(Dtc {
            spn: 110,
            fmi: 3,
            occurrence_count: 1,
        });

        let bytes = dm1.to_bytes();
        assert!(bytes.len() >= 6); // 2 lamp bytes + 4 DTC bytes
        assert_eq!(dm1.get_mil_status(), 0b10);
    }

    /// Regression test for the DM1 flash-byte semantics. Reproduces the
    /// `hcan-dm1d` "MIL on, fast-flashing" scenario and asserts the on-the-wire
    /// flash byte commands flashing (top two bits 0b01 = 2 Hz), not the
    /// reserved/"do not flash" code 0b10.
    #[test]
    fn test_mil_fast_flash_wire_byte() {
        use crate::spn::{
            SAE_J1939_SPN_LAMP_FLASH_FAST, SAE_J1939_SPN_LAMP_FLASH_SLOW, SAE_J1939_SPN_STATE_ON,
        };

        let mut dm1 = Dm1::new();
        dm1.set_all_lamps_off();
        dm1.set_mil_status(SAE_J1939_SPN_STATE_ON);
        dm1.set_mil_flash(SAE_J1939_SPN_LAMP_FLASH_FAST);

        let bytes = dm1.to_bytes();
        // Byte 0 (status): MIL on -> top two bits 0b01.
        assert_eq!(bytes[0] >> 6, 0b01, "MIL status should be ON");
        // Byte 1 (flash): fast flash -> top two bits 0b01, lower lamps untouched
        // (default not-available 0b11). 0b01_11_11_11 = 0x7F.
        assert_eq!(bytes[1] >> 6, 0b01, "MIL flash should be FAST (2 Hz)");
        assert_eq!(bytes[1], 0x7F);

        // And slow flash maps to 0b00 -> 0x3F.
        dm1.set_mil_flash(SAE_J1939_SPN_LAMP_FLASH_SLOW);
        assert_eq!(dm1.to_bytes()[1], 0x3F);
    }
}
