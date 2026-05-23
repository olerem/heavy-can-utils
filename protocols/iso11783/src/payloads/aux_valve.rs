// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Auxiliary valve flow, ISO 11783-7 B.11 (estimated, 65040+N) / B.12 (measured,
//! 65056+N).
//!
//! Both messages share this layout - the extend/retract port flow (bytes 1-2)
//! is the estimated or measured value depending on the PGN. Only the fields the
//! project reports (port flows and valve state) are modelled; the rest stay
//! "not available".

use j1939::codec::{copy_fixed, decode_byte, encode_byte, get_bits, set_bits};
use j1939::spn::SAE_J1939_SPN_BYTE_NOT_AVAILABLE;

/// One auxiliary valve's flow status (8 bytes).
#[derive(Debug, Clone, Copy)]
pub struct AuxValveFlow {
    pub data: [u8; 8],
}

impl Default for AuxValveFlow {
    fn default() -> Self {
        Self {
            data: [SAE_J1939_SPN_BYTE_NOT_AVAILABLE; 8],
        }
    }
}

impl AuxValveFlow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extend-port flow (A.21.4/A.21.2), byte 1, 1 %/bit, -125 % offset,
    /// -125..125 %. `None` for the error/NA codes.
    pub fn set_extend_flow_pct(&mut self, pct: f32) {
        self.data[0] = encode_byte(pct, 1.0, -125.0);
    }
    pub fn get_extend_flow_pct(&self) -> Option<f32> {
        decode_byte(self.data[0], 1.0, -125.0)
    }

    /// Retract-port flow (A.21.5/A.21.3), byte 2, 1 %/bit, -125 % offset.
    pub fn set_retract_flow_pct(&mut self, pct: f32) {
        self.data[1] = encode_byte(pct, 1.0, -125.0);
    }
    pub fn get_retract_flow_pct(&self) -> Option<f32> {
        decode_byte(self.data[1], 1.0, -125.0)
    }

    /// Valve state (A.21.6), byte 3 bits 1-4 (4-bit): 0 blocked, 1 extend,
    /// 2 retract, 3 floating, 14 error, 15 not available.
    pub fn set_valve_state(&mut self, state: u8) {
        set_bits(&mut self.data, 2, 0, 4, state);
    }
    pub fn get_valve_state(&self) -> u8 {
        get_bits(&self.data, 2, 0, 4)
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
    fn flow_roundtrip_with_offset() {
        let mut a = AuxValveFlow::new();
        a.set_extend_flow_pct(40.0);
        a.set_retract_flow_pct(-100.0);
        assert_eq!(a.data[0], 165); // 40 + 125
        assert_eq!(a.data[1], 25); // -100 + 125
        assert_eq!(a.get_extend_flow_pct(), Some(40.0));
        assert_eq!(a.get_retract_flow_pct(), Some(-100.0));
    }

    #[test]
    fn valve_state_at_byte_3_low_nibble() {
        let mut a = AuxValveFlow::new();
        a.set_valve_state(1); // extend
        assert_eq!(a.get_valve_state(), 1);
        assert_eq!(a.data[2] & 0x0F, 1);
        assert_eq!(AuxValveFlow::new().get_valve_state(), 0x0F); // NA default
    }

    #[test]
    fn default_flow_is_not_available() {
        let a = AuxValveFlow::new();
        assert_eq!(a.get_extend_flow_pct(), None);
        assert_eq!(a.get_retract_flow_pct(), None);
    }
}
