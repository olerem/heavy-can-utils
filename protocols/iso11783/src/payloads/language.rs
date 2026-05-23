// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Language Command, PGN 65039 (0xFE0F) - ISO 11783-7 B.21 / SAE J1939-71.
//!
//! Carries the operator's language and the number/date/time/units preferences
//! that displays and controllers should honour. A tractor with the
//! "language-command storage" facility stores these and serves/broadcasts them.
//!
//! Field confidence: the **language code** (bytes 1-2, two ASCII characters,
//! SPN 2453) is unambiguous. The format/units sub-fields below follow the
//! published B.21 / J1939-71 layout with their SPNs cited; every field defaults
//! to the "no action" code (`0b11` / `0xFF`), which tells a receiver to keep its
//! current setting - the safe default if a position needs bench/spec
//! verification.

use j1939::codec::{copy_fixed, get_bits, set_bits};
use j1939::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// A 2-bit "no action" code: leave the receiver's current setting unchanged.
pub const NO_ACTION: u8 = 0b11;

/// ISO 11783-7 / J1939-71 Language Command (8 bytes).
#[derive(Debug, Clone, Copy)]
pub struct LanguageCommand {
    pub data: [u8; 8],
}

impl Default for LanguageCommand {
    fn default() -> Self {
        // Language "not available", every 2-bit field "no action".
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl LanguageCommand {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPN 2453: language code, two ASCII characters (ISO 639-1, e.g. `b"en"`),
    /// bytes 1-2.
    pub fn set_language_code(&mut self, code: [u8; 2]) {
        self.data[0] = code[0];
        self.data[1] = code[1];
    }

    /// SPN 2453: the two-character language code (bytes 1-2).
    pub fn get_language_code(&self) -> [u8; 2] {
        [self.data[0], self.data[1]]
    }

    /// SPN 2456: decimal symbol - byte 3 bits 7-8. 0 = comma, 1 = point,
    /// 3 = no action.
    pub fn set_decimal_symbol(&mut self, v: u8) {
        set_bits(&mut self.data, 2, 6, 2, v);
    }
    pub fn get_decimal_symbol(&self) -> u8 {
        get_bits(&self.data, 2, 6, 2)
    }

    /// SPN 2551: time format - byte 3 bits 5-6. 0 = 24 h, 1 = 12 h, 3 = no action.
    pub fn set_time_format(&mut self, v: u8) {
        set_bits(&mut self.data, 2, 4, 2, v);
    }
    pub fn get_time_format(&self) -> u8 {
        get_bits(&self.data, 2, 4, 2)
    }

    /// SPN 2465: date format - byte 4, an enumerated whole-byte value
    /// (0 = ddmmyyyy, 1 = ddyyyymm, 2 = mmyyyydd, 3 = mmddyyyy, 4 = yyyymmdd,
    /// 5 = yyyyddmm; 0xFF = no action).
    pub fn set_date_format(&mut self, v: u8) {
        self.data[3] = v;
    }
    pub fn get_date_format(&self) -> u8 {
        self.data[3]
    }

    /// SPN 2554: distance units - byte 5 bits 7-8. 0 = metric, 1 = imperial/US,
    /// 3 = no action.
    pub fn set_distance_units(&mut self, v: u8) {
        set_bits(&mut self.data, 4, 6, 2, v);
    }
    pub fn get_distance_units(&self) -> u8 {
        get_bits(&self.data, 4, 6, 2)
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
    fn language_code_roundtrip_is_ascii() {
        let mut lc = LanguageCommand::new();
        lc.set_language_code(*b"en");
        assert_eq!(lc.get_language_code(), *b"en");
        assert_eq!(&lc.to_bytes()[..2], b"en");
    }

    #[test]
    fn format_fields_pack_without_disturbing_neighbours() {
        let mut lc = LanguageCommand::new();
        lc.set_decimal_symbol(1); // point
        lc.set_time_format(0); // 24 h
        assert_eq!(lc.get_decimal_symbol(), 1);
        assert_eq!(lc.get_time_format(), 0);
        // byte 3: bits 7-8 = 01, bits 5-6 = 00, low nibble untouched (1111).
        assert_eq!(lc.to_bytes()[2], 0b0100_1111);
    }

    #[test]
    fn date_and_distance_units() {
        let mut lc = LanguageCommand::new();
        lc.set_date_format(4); // yyyymmdd
        lc.set_distance_units(0); // metric
        assert_eq!(lc.get_date_format(), 4);
        assert_eq!(lc.get_distance_units(), 0);
    }

    #[test]
    fn default_is_no_action() {
        let lc = LanguageCommand::new();
        assert_eq!(lc.to_bytes(), [0xFF; 8]);
        assert_eq!(lc.get_decimal_symbol(), NO_ACTION);
        assert_eq!(lc.get_time_format(), NO_ACTION);
        assert_eq!(lc.get_distance_units(), NO_ACTION);
    }

    #[test]
    fn from_bytes_invalid_length() {
        assert!(LanguageCommand::from_bytes(&[0u8; 7]).is_none());
    }
}
