// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

/// SAE J1939 Request (REQUEST)
/// PGN: 59904 (0xEA00)
///
/// This is a special message used to request transmission of a specific PGN
/// from another node. The payload contains the requested PGN in little-endian
/// format (3 bytes).
use super::codec::copy_fixed;

#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub data: [u8; 3],
}

impl Default for Request {
    fn default() -> Self {
        Self { data: [0xFF; 3] }
    }
}

impl Request {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a REQUEST message for a specific PGN
    pub fn for_pgn(pgn: u32) -> Self {
        let mut req = Self::new();
        req.set_requested_pgn(pgn);
        req
    }

    /// Set the requested PGN (3 bytes, little-endian)
    /// SAE J1939-21: PGN is encoded in bytes 1-3 of the data field
    pub fn set_requested_pgn(&mut self, pgn: u32) {
        self.data[0] = (pgn & 0xFF) as u8;
        self.data[1] = ((pgn >> 8) & 0xFF) as u8;
        self.data[2] = ((pgn >> 16) & 0xFF) as u8;
    }

    /// Get the requested PGN from the message
    /// Returns the 18-bit PGN value
    pub fn get_requested_pgn(&self) -> u32 {
        u32::from(self.data[0]) | (u32::from(self.data[1]) << 8) | (u32::from(self.data[2]) << 16)
    }

    pub fn to_bytes(&self) -> [u8; 3] {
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
    fn test_request_pgn_roundtrip() {
        let mut req = Request::new();

        // Test with PGN 60928 (Address Claimed)
        req.set_requested_pgn(60928);
        assert_eq!(req.get_requested_pgn(), 60928);

        // Test with PGN 65089 (Tractor Facilities)
        req.set_requested_pgn(65089);
        assert_eq!(req.get_requested_pgn(), 65089);

        // Test with PGN 0
        req.set_requested_pgn(0);
        assert_eq!(req.get_requested_pgn(), 0);
    }

    #[test]
    fn test_request_for_pgn() {
        let req = Request::for_pgn(60928);
        assert_eq!(req.get_requested_pgn(), 60928);
    }

    #[test]
    fn test_request_to_bytes() {
        let req = Request::for_pgn(60928); // 0xEE00 in hex
        let bytes = req.to_bytes();

        // 60928 = 0xEE00 in little-endian: [0x00, 0xEE, 0x00]
        assert_eq!(bytes[0], 0x00);
        assert_eq!(bytes[1], 0xEE);
        assert_eq!(bytes[2], 0x00);
    }

    #[test]
    fn test_request_from_bytes() {
        // PGN 65089 = 0xFE41 in hex = [0x41, 0xFE, 0x00] in little-endian
        let bytes = [0x41, 0xFE, 0x00];
        let req = Request::from_bytes(&bytes).unwrap();

        assert_eq!(req.get_requested_pgn(), 65089);
    }

    #[test]
    fn test_request_from_bytes_too_short() {
        let bytes = [0x41, 0xFE]; // Only 2 bytes
        assert!(Request::from_bytes(&bytes).is_none());
    }

    #[test]
    fn test_request_max_pgn() {
        let mut req = Request::new();

        // Maximum 18-bit PGN value
        let max_pgn = 0x3FFFF; // 262143
        req.set_requested_pgn(max_pgn);
        assert_eq!(req.get_requested_pgn(), max_pgn);
    }
}
