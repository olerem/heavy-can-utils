// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-21 Acknowledgment (ACK/NACK), PGN 59392 (0xE800).
//!
//! Sent in response to a Request (PGN 59904) that a node handles at the
//! group-function level: a positive acknowledgment, a negative acknowledgment
//! (the request is understood but cannot be satisfied), access-denied, or
//! cannot-respond. A TECU NACKs a request for a PGN it does not provide.

use super::codec::copy_fixed;

/// Acknowledgment control byte (J1939-21 clause 5.4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckControl {
    /// Positive acknowledgment.
    Ack = 0,
    /// Negative acknowledgment: understood, but not satisfiable.
    Nack = 1,
    /// Access denied.
    AccessDenied = 2,
    /// Cannot respond (busy).
    CannotRespond = 3,
}

impl AckControl {
    fn from_raw(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(AckControl::Ack),
            1 => Some(AckControl::Nack),
            2 => Some(AckControl::AccessDenied),
            3 => Some(AckControl::CannotRespond),
            _ => None,
        }
    }
}

/// J1939-21 Acknowledgment message (8 bytes).
///
/// Byte 1 control byte, byte 2 group-function value (`0xFF` = unused), bytes 3-4
/// reserved (`0xFF`), byte 5 the address being acknowledged (the requester),
/// bytes 6-8 the PGN of the requested information (little-endian).
#[derive(Debug, Clone, Copy)]
pub struct Acknowledgment {
    pub data: [u8; 8],
}

impl Acknowledgment {
    /// Build an acknowledgment for `pgn` addressed to `address` (the requester).
    pub fn new(control: AckControl, address: u8, pgn: u32) -> Self {
        let mut data = [0xFF; 8];
        data[0] = control as u8;
        // byte 2 (group function) and bytes 3-4 (reserved) stay 0xFF.
        data[4] = address;
        let p = pgn.to_le_bytes();
        data[5] = p[0];
        data[6] = p[1];
        data[7] = p[2];
        Self { data }
    }

    /// A negative acknowledgment for a PGN the node does not provide.
    pub fn nack(address: u8, pgn: u32) -> Self {
        Self::new(AckControl::Nack, address, pgn)
    }

    /// The control byte, or `None` for a reserved value.
    pub fn get_control(&self) -> Option<AckControl> {
        AckControl::from_raw(self.data[0])
    }

    /// The acknowledged address (byte 5).
    pub fn get_address(&self) -> u8 {
        self.data[4]
    }

    /// The PGN of the requested information (bytes 6-8, little-endian).
    pub fn get_pgn(&self) -> u32 {
        u32::from_le_bytes([self.data[5], self.data[6], self.data[7], 0])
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
    fn nack_roundtrip() {
        let a = Acknowledgment::nack(0x80, 65033);
        assert_eq!(a.get_control(), Some(AckControl::Nack));
        assert_eq!(a.get_address(), 0x80);
        assert_eq!(a.get_pgn(), 65033);
    }

    #[test]
    fn byte_layout_matches_j1939_21() {
        let a = Acknowledgment::nack(0x80, 65033); // 65033 = 0x00FE09
        let b = a.to_bytes();
        assert_eq!(b[0], 1); // NACK control byte
        assert_eq!([b[1], b[2], b[3]], [0xFF, 0xFF, 0xFF]); // group fn + reserved
        assert_eq!(b[4], 0x80); // address
        assert_eq!([b[5], b[6], b[7]], [0x09, 0xFE, 0x00]); // PGN LE
    }

    #[test]
    fn positive_ack_control() {
        let a = Acknowledgment::new(AckControl::Ack, 0x21, 61444);
        assert_eq!(a.get_control(), Some(AckControl::Ack));
        assert_eq!(a.get_pgn(), 61444);
    }
}
