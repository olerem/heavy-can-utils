// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Decoders for the MAN proprietary tell-tale messages (see crate docs for
//! provenance). Every field is a J1939 two-bit status packed little-endian
//! (bit 1 = LSB), so a field at "byte N bits a,a+1" is read at 0-based
//! `shift = a-1`. Layout re-verified against captured frames - see the tests.

/// A two-bit J1939 lamp/indicator status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lamp {
    Off,
    On,
    Error,
    NotAvailable,
}

impl Lamp {
    fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0b00 => Lamp::Off,
            0b01 => Lamp::On,
            0b10 => Lamp::Error,
            _ => Lamp::NotAvailable,
        }
    }

    /// True only when the lamp is explicitly commanded on (not error/NA).
    pub fn is_on(self) -> bool {
        self == Lamp::On
    }

    /// The 2-bit J1939 status code for this lamp.
    fn to_bits(self) -> u8 {
        match self {
            Lamp::Off => 0b00,
            Lamp::On => 0b01,
            Lamp::Error => 0b10,
            Lamp::NotAvailable => 0b11,
        }
    }
}

impl Default for Lamp {
    /// An undriven field reads as "not available" (the all-ones fill seen in
    /// captured frames), so that is the encode default.
    fn default() -> Self {
        Lamp::NotAvailable
    }
}

/// Read the 2-bit field at byte `idx`, 0-based bit `shift`.
fn field2(data: &[u8], idx: usize, shift: u8) -> Lamp {
    Lamp::from_bits(data[idx] >> shift)
}

/// Write the 2-bit field at byte `idx`, 0-based bit `shift`. The inverse of
/// [`field2`]: buffers start as all-ones (the captured "not available" fill) and
/// each known field is cleared and rewritten in place.
fn set_field2(data: &mut [u8; 8], idx: usize, shift: u8, lamp: Lamp) {
    data[idx] = (data[idx] & !(0b11 << shift)) | (lamp.to_bits() << shift);
}

/// PGN 65441 (0xFFA1) - auxiliary/body-controller status 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AuxStat1 {
    /// Fuel level low in the current tank.
    pub fuel_low: Lamp,
    /// Reverse gear engaged (manual gearbox).
    pub reverse_gear: Lamp,
    /// Emergency-off active.
    pub emergency_off: Lamp,
}

impl AuxStat1 {
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        Some(Self {
            fuel_low: field2(data, 0, 4),      // byte 1 bits 5-6
            reverse_gear: field2(data, 0, 6),  // byte 1 bits 7-8
            emergency_off: field2(data, 1, 0), // byte 2 bits 1-2
        })
    }

    /// Encode to an 8-byte frame. Fields left at their `Default` (not available)
    /// keep the all-ones fill, matching how a real body controller leaves
    /// undriven indicators.
    pub fn to_bytes(&self) -> [u8; 8] {
        let mut d = [0xFFu8; 8];
        set_field2(&mut d, 0, 4, self.fuel_low);
        set_field2(&mut d, 0, 6, self.reverse_gear);
        set_field2(&mut d, 1, 0, self.emergency_off);
        d
    }
}

/// PGN 65442 (0xFFA2) - indicator lamps 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Indicators2 {
    pub parking_brake: Lamp,
    /// Engine brake in vehicles without a retarder.
    pub engine_brake: Lamp,
    /// Engine brake in vehicles with a retarder.
    pub engine_brake_retarder: Lamp,
    pub abs_tractor: Lamp,
    pub abs_trailer: Lamp,
    /// ABS lamp flashing.
    pub abs_flash: Lamp,
    pub washer_fluid_low: Lamp,
    pub steering_oil_low: Lamp,
    pub central_lube_fault: Lamp,
    pub black_ice_warning: Lamp,
    /// Auto ride-level lamp with no valid level set.
    pub ride_level_invalid: Lamp,
    pub pto1: Lamp,
    pub pto2: Lamp,
    pub pto3: Lamp,
    /// Displayed retarder level, 0..=6.
    pub retarder_level: u8,
}

impl Indicators2 {
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        Some(Self {
            abs_flash: field2(data, 0, 2),             // byte 1 bits 3-4
            abs_tractor: field2(data, 0, 6),           // byte 1 bits 7-8
            parking_brake: field2(data, 2, 0),         // byte 3 bits 1-2
            engine_brake_retarder: field2(data, 2, 4), // byte 3 bits 5-6
            engine_brake: field2(data, 2, 6),          // byte 3 bits 7-8
            ride_level_invalid: field2(data, 3, 6),    // byte 4 bits 7-8
            washer_fluid_low: field2(data, 4, 0),      // byte 5 bits 1-2
            steering_oil_low: field2(data, 4, 2),      // byte 5 bits 3-4
            central_lube_fault: field2(data, 4, 4),    // byte 5 bits 5-6
            black_ice_warning: field2(data, 5, 0),     // byte 6 bits 1-2
            pto1: field2(data, 6, 0),                  // byte 7 bits 1-2
            pto2: field2(data, 6, 2),                  // byte 7 bits 3-4
            abs_trailer: field2(data, 6, 4),           // byte 7 bits 5-6
            pto3: field2(data, 6, 6),                  // byte 7 bits 7-8
            retarder_level: data[7] & 0x0F,            // byte 8 low nibble
        })
    }

    /// Encode to an 8-byte frame (inverse of [`from_bytes`](Self::from_bytes)).
    pub fn to_bytes(&self) -> [u8; 8] {
        let mut d = [0xFFu8; 8];
        set_field2(&mut d, 0, 2, self.abs_flash);
        set_field2(&mut d, 0, 6, self.abs_tractor);
        set_field2(&mut d, 2, 0, self.parking_brake);
        set_field2(&mut d, 2, 4, self.engine_brake_retarder);
        set_field2(&mut d, 2, 6, self.engine_brake);
        set_field2(&mut d, 3, 6, self.ride_level_invalid);
        set_field2(&mut d, 4, 0, self.washer_fluid_low);
        set_field2(&mut d, 4, 2, self.steering_oil_low);
        set_field2(&mut d, 4, 4, self.central_lube_fault);
        set_field2(&mut d, 5, 0, self.black_ice_warning);
        set_field2(&mut d, 6, 0, self.pto1);
        set_field2(&mut d, 6, 2, self.pto2);
        set_field2(&mut d, 6, 4, self.abs_trailer);
        set_field2(&mut d, 6, 6, self.pto3);
        d[7] = (d[7] & 0xF0) | (self.retarder_level & 0x0F); // byte 8 low nibble
        d
    }
}

/// PGN 65443 (0xFFA3) - indicator lamps 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Indicators3 {
    pub turn_left: Lamp,
    pub turn_right: Lamp,
    /// Turn-signal click sound active.
    pub turn_click: Lamp,
    pub high_beam: Lamp,
    pub low_beam: Lamp,
}

impl Indicators3 {
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        Some(Self {
            turn_left: field2(data, 0, 0),  // byte 1 bits 1-2
            turn_right: field2(data, 0, 2), // byte 1 bits 3-4
            turn_click: field2(data, 1, 4), // byte 2 bits 5-6
            high_beam: field2(data, 2, 0),  // byte 3 bits 1-2
            low_beam: field2(data, 2, 2),   // byte 3 bits 3-4
        })
    }

    /// Encode to an 8-byte frame (inverse of [`from_bytes`](Self::from_bytes)).
    pub fn to_bytes(&self) -> [u8; 8] {
        let mut d = [0xFFu8; 8];
        set_field2(&mut d, 0, 0, self.turn_left);
        set_field2(&mut d, 0, 2, self.turn_right);
        set_field2(&mut d, 1, 4, self.turn_click);
        set_field2(&mut d, 2, 0, self.high_beam);
        set_field2(&mut d, 2, 2, self.low_beam);
        d
    }
}

/// PGN 65444 (0xFFA4) - fault indicators 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Faults4 {
    pub esp_failure: Lamp,
}

impl Faults4 {
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        Some(Self {
            esp_failure: field2(data, 0, 6), // byte 1 bits 7-8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse a "AABBCC..." hex byte string into 8 bytes.
    fn hex8(s: &str) -> [u8; 8] {
        let mut out = [0u8; 8];
        let b = s.as_bytes();
        let mut i = 0;
        while i < 8 {
            let hi = (b[i * 2] as char).to_digit(16).unwrap() as u8;
            let lo = (b[i * 2 + 1] as char).to_digit(16).unwrap() as u8;
            out[i] = (hi << 4) | lo;
            i += 1;
        }
        out
    }

    // --- Anchored to real captured frames (github.com/mihai-demian/truck) ---

    #[test]
    fn aux_stat_1_matches_captured_frame() {
        // 18FFA121#CFFFFFFFFFFFFFFF (parked truck): no fuel-low, reverse and
        // emergency-off "not available".
        let f = AuxStat1::from_bytes(&hex8("CFFFFFFFFFFFFFFF")).unwrap();
        assert_eq!(f.fuel_low, Lamp::Off);
        assert_eq!(f.reverse_gear, Lamp::NotAvailable);
        assert_eq!(f.emergency_off, Lamp::NotAvailable);
    }

    #[test]
    fn indicators_3_matches_captured_frame() {
        // 18FFA321#F0CFF4FFFFFFFFFF: turns off, low beam on, high beam off.
        let f = Indicators3::from_bytes(&hex8("F0CFF4FFFFFFFFFF")).unwrap();
        assert_eq!(f.turn_left, Lamp::Off);
        assert_eq!(f.turn_right, Lamp::Off);
        assert_eq!(f.low_beam, Lamp::On);
        assert_eq!(f.high_beam, Lamp::Off);
    }

    #[test]
    fn indicators_2_matches_captured_frame() {
        // 18FFA221#FFFFCCFFFFFFFFF0: parking brake off in this capture,
        // retarder level 0.
        let f = Indicators2::from_bytes(&hex8("FFFFCCFFFFFFFFF0")).unwrap();
        assert_eq!(f.parking_brake, Lamp::Off);
        assert_eq!(f.retarder_level, 0);
    }

    #[test]
    fn synthetic_bits_round_trip_positions() {
        // Turn-left on (byte1 bits1-2 = 01) in isolation.
        let mut d = [0u8; 8];
        d[0] = 0b01;
        assert_eq!(Indicators3::from_bytes(&d).unwrap().turn_left, Lamp::On);
        // High beam on (byte3 bits1-2 = 01).
        let mut d = [0u8; 8];
        d[2] = 0b01;
        assert_eq!(Indicators3::from_bytes(&d).unwrap().high_beam, Lamp::On);
        // Retarder level 6 (byte8 low nibble).
        let mut d = [0u8; 8];
        d[7] = 0x06;
        assert_eq!(Indicators2::from_bytes(&d).unwrap().retarder_level, 6);
    }

    #[test]
    fn short_frame_rejected() {
        assert!(AuxStat1::from_bytes(&[0u8; 7]).is_none());
    }

    // --- Encoders (to_bytes) ---

    #[test]
    fn indicators_3_encodes_the_captured_low_beam_frame() {
        // The inverse of `indicators_3_matches_captured_frame`: a body controller
        // with turns and high beam off, low beam on, click off, reproduces the
        // real 18FFA321#F0CFF4FFFFFFFFFF frame byte-for-byte.
        let i = Indicators3 {
            turn_left: Lamp::Off,
            turn_right: Lamp::Off,
            turn_click: Lamp::Off,
            high_beam: Lamp::Off,
            low_beam: Lamp::On,
        };
        assert_eq!(i.to_bytes(), hex8("F0CFF4FFFFFFFFFF"));
    }

    #[test]
    fn undriven_fields_stay_not_available() {
        // Default = every field "not available", which is the all-ones fill.
        assert_eq!(Indicators3::default().to_bytes(), [0xFF; 8]);
        assert_eq!(AuxStat1::default().to_bytes(), [0xFF; 8]);
        // Indicators2 default has retarder level 0 in the byte-8 low nibble.
        assert_eq!(Indicators2::default().to_bytes(), hex8("FFFFFFFFFFFFFFF0"));
    }

    #[test]
    fn encode_decode_round_trips() {
        let i3 = Indicators3 {
            turn_left: Lamp::On,
            turn_right: Lamp::Off,
            turn_click: Lamp::On,
            high_beam: Lamp::On,
            low_beam: Lamp::Off,
        };
        assert_eq!(Indicators3::from_bytes(&i3.to_bytes()).unwrap(), i3);

        let mut i2 = Indicators2 {
            parking_brake: Lamp::On,
            pto1: Lamp::On,
            abs_tractor: Lamp::Off,
            retarder_level: 4,
            ..Default::default()
        };
        assert_eq!(Indicators2::from_bytes(&i2.to_bytes()).unwrap(), i2);
        // Retarder level survives the byte-8 nibble round trip.
        i2.retarder_level = 6;
        assert_eq!(
            Indicators2::from_bytes(&i2.to_bytes())
                .unwrap()
                .retarder_level,
            6
        );

        let aux = AuxStat1 {
            fuel_low: Lamp::On,
            reverse_gear: Lamp::Off,
            emergency_off: Lamp::On,
        };
        assert_eq!(AuxStat1::from_bytes(&aux.to_bytes()).unwrap(), aux);
    }
}
