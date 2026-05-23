// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Default transmit cadences (transmission repetition rate) for this crate's
//! PGNs, in milliseconds.
//!
//! Values are the standard's repetition rate, verified against SAE J1939-71:2008
//! / -73:2001 and ISO 11783-7:2002 (for the two implement messages whose PGN
//! lives in this crate). Where the standard's rate is variable, the constant is
//! the periodic cadence a broadcasting node uses and the doc notes the spec text.
//! The name mirrors the matching [`crate::pgn`] constant, with `_PGN_` replaced
//! by `_INTERVAL_` and an `_MS` unit suffix.

/// EEC1 (61444) transmit cadence, ms. SAE J1939-71 lists it as "engine speed
/// dependent"; 50 ms is the nominal periodic cadence.
pub const SAE_J1939_INTERVAL_61444_EEC1_MS: u64 = 50;
/// ETC2 (61445) transmit cadence, ms. SAE J1939-71: 100 ms.
pub const SAE_J1939_INTERVAL_61445_ETC2_MS: u64 = 100;
/// AIR1 (65198) transmit cadence, ms. SAE J1939-71: 1 s.
pub const SAE_J1939_INTERVAL_65198_AIR1_MS: u64 = 1000;
/// High Resolution Vehicle Distance / VDHR (65217) transmit cadence, ms. SAE J1939-71: 1 s.
pub const SAE_J1939_INTERVAL_65217_VDHR_MS: u64 = 1000;
/// Active Diagnostic Trouble Codes / DM1 (65226) transmit cadence, ms. SAE J1939-73: 1 s while
/// active.
pub const SAE_J1939_INTERVAL_65226_DM1_MS: u64 = 1000;
/// Engine Temperature 1 / ET1 (65262) transmit cadence, ms. SAE J1939-71: 1 s.
pub const SAE_J1939_INTERVAL_65262_ET1_MS: u64 = 1000;
/// Cruise Control / Vehicle Speed / CCVS1 (65265) transmit cadence, ms. SAE J1939-71: 100 ms.
pub const SAE_J1939_INTERVAL_65265_CCVS1_MS: u64 = 100;
/// Vehicle Electrical Power 1 / VEP1 (65271) transmit cadence, ms. SAE J1939-71: 1 s.
pub const SAE_J1939_INTERVAL_65271_VEP1_MS: u64 = 1000;
/// Dash Display / DD (65276) transmit cadence, ms. SAE J1939-71: 1 s.
pub const SAE_J1939_INTERVAL_65276_DD_MS: u64 = 1000;

// ISO 11783-7 implement messages whose PGN constant lives in this crate.

/// Rear PTO (65091) transmit cadence, ms. ISO 11783-7 B.9: 100 ms when engaged
/// (otherwise on request).
pub const ISO_11783_INTERVAL_65091_REAR_PTO_MS: u64 = 100;
/// Primary or rear hitch status / AHR1 (65093) transmit cadence, ms. ISO 11783-7 B.7: 100 ms.
pub const ISO_11783_INTERVAL_65093_AHR1_MS: u64 = 100;
