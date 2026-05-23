// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Default message priorities for this crate's PGNs.
//!
//! Each value is the standard's default priority for that message, verified
//! against SAE J1939-71:2008, -73:2001 and -21:2001 (and ISO 11783-7:2002 for
//! the two implement messages whose PGN lives in this crate). The constant name
//! mirrors the matching [`crate::pgn`] constant, with `_PGN_` replaced by
//! `_PRIO_`, so the defining standard is visible in the name.

/// EEC1 (61444) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_61444_EEC1: u8 = 3;
/// ETC2 (61445) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_61445_ETC2: u8 = 6;
/// Air Supply Pressure / AIR1 (65198) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65198_AIR1: u8 = 6;
/// High Resolution Vehicle Distance / VDHR (65217) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65217_VDHR: u8 = 6;
/// Active Diagnostic Trouble Codes / DM1 (65226) default priority. SAE J1939-73.
pub const SAE_J1939_PRIO_65226_DM1: u8 = 6;
/// Engine Hours (65253) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65253_HOURS: u8 = 6;
/// Time/Date / TD (65254) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65254_TIME_DATE: u8 = 6;
/// Engine Temperature 1 / ET1 (65262) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65262_ET1: u8 = 6;
/// Cruise Control / Vehicle Speed / CCVS1 (65265) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65265_CCVS1: u8 = 6;
/// Vehicle Electrical Power 1 / VEP1 (65271) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65271_VEP1: u8 = 6;
/// Dash Display / DD (65276) default priority. SAE J1939-71.
pub const SAE_J1939_PRIO_65276_DD: u8 = 6;
/// Request PGN (59904) default priority. SAE J1939-21.
pub const SAE_J1939_PRIO_59904_REQUEST: u8 = 6;
/// Acknowledgment (59392) default priority. SAE J1939-21.
pub const SAE_J1939_PRIO_59392_ACK: u8 = 6;

// ISO 11783-7 implement messages whose PGN constant lives in this crate.

/// Primary or rear hitch status / AHR1 (65093) default priority. ISO 11783-7 B.7.
pub const ISO_11783_PRIO_65093_AHR1: u8 = 3;
/// Primary or rear PTO output shaft (65091) default priority. ISO 11783-7 B.9.
pub const ISO_11783_PRIO_65091_REAR_PTO: u8 = 3;
