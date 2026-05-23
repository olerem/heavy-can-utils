// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Maintain Power, PGN 65095 (0xFE47) - ISO 11783-7 B.4.
//!
//! Sent by any ECU on the implement bus to ask the Tractor ECU not to switch off
//! ECU/actuator power for 2 s after the key switch goes off (so the implement
//! can finish/park). It also carries the implement's operating state. The TECU
//! receives and honours it; this payload decodes the request.

use j1939::codec::{copy_fixed, get_bits, set_bits};
use j1939::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// A 2-bit maintain-power request value (A.13 / A.14).
///
/// `00` = no further requirement, `01` = requirement for 2 s more, `10` =
/// reserved, `11` = don't care.
pub const MAINTAIN_NONE: u8 = 0b00;
pub const MAINTAIN_2S_MORE: u8 = 0b01;
pub const MAINTAIN_DONT_CARE: u8 = 0b11;

/// ISO 11783-7 B.4 Maintain Power message (8 bytes).
#[derive(Debug, Clone, Copy)]
pub struct MaintainPower {
    pub data: [u8; 8],
}

impl Default for MaintainPower {
    fn default() -> Self {
        // Every 2-bit field "don't care" / not available.
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl MaintainPower {
    pub fn new() -> Self {
        Self::default()
    }

    /// A.13 (SPN 1867): maintain ECU power - byte 1 bits 8-7.
    pub fn set_maintain_ecu_power(&mut self, v: u8) {
        set_bits(&mut self.data, 0, 6, 2, v);
    }
    pub fn get_maintain_ecu_power(&self) -> u8 {
        get_bits(&self.data, 0, 6, 2)
    }

    /// A.14 (SPN 1868): maintain actuator power - byte 1 bits 6-5.
    pub fn set_maintain_actuator_power(&mut self, v: u8) {
        set_bits(&mut self.data, 0, 4, 2, v);
    }
    pub fn get_maintain_actuator_power(&self) -> u8 {
        get_bits(&self.data, 0, 4, 2)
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
    fn ecu_and_actuator_power_at_byte_1() {
        // A.13 byte 1 bits 8-7, A.14 byte 1 bits 6-5.
        let mut m = MaintainPower::new();
        m.set_maintain_ecu_power(MAINTAIN_2S_MORE); // 01
        m.set_maintain_actuator_power(MAINTAIN_NONE); // 00
        assert_eq!(m.get_maintain_ecu_power(), MAINTAIN_2S_MORE);
        assert_eq!(m.get_maintain_actuator_power(), MAINTAIN_NONE);
        // byte 1: bits 8-7 = 01, bits 6-5 = 00, low nibble untouched (1111).
        assert_eq!(m.to_bytes()[0], 0b0100_1111);
    }

    #[test]
    fn default_is_dont_care() {
        let m = MaintainPower::new();
        assert_eq!(m.get_maintain_ecu_power(), MAINTAIN_DONT_CARE);
        assert_eq!(m.get_maintain_actuator_power(), MAINTAIN_DONT_CARE);
    }

    #[test]
    fn from_bytes_invalid_length() {
        assert!(MaintainPower::from_bytes(&[0u8; 7]).is_none());
    }
}
