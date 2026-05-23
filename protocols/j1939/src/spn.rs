// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

pub const SAE_J1939_SPN_STATE_OFF: u8 = 0b00;
pub const SAE_J1939_SPN_STATE_ON: u8 = 0b01;
pub const SAE_J1939_SPN_STATE_ERROR: u8 = 0b10;
pub const SAE_J1939_SPN_STATE_NOT_AVAILABLE: u8 = 0b11;

// J1939-73 diagnostic lamp *flash* states (e.g. DM1/DM2 byte 2). These two-bit
// codes have DIFFERENT semantics from the lamp *status* states above: here the
// code selects a flash rate rather than on/off. Using a `*_STATE_*` constant
// for a flash field is a bug (e.g. `STATE_ERROR` == 0b10 == "reserved / do not
// flash", which suppresses flashing instead of enabling it).
pub const SAE_J1939_SPN_LAMP_FLASH_SLOW: u8 = 0b00; // 1 Hz
pub const SAE_J1939_SPN_LAMP_FLASH_FAST: u8 = 0b01; // 2 Hz
pub const SAE_J1939_SPN_LAMP_FLASH_RESERVED: u8 = 0b10; // do not flash
pub const SAE_J1939_SPN_LAMP_FLASH_NONE: u8 = 0b11; // not flashing / unavailable

pub const SAE_J1939_SPN_BYTE_ERROR: u8 = 254;
pub const SAE_J1939_SPN_BYTE_NOT_AVAILABLE: u8 = 255;
