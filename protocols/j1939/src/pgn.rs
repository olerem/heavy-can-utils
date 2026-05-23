// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

pub const SAE_J1939_PGN_61444_EEC1: u32 = 61444;
pub const ISO_11783_PGN_65093_AHR1: u32 = 65093;
/// ISO 11783-7 B.9 "Primary or rear PTO output shaft". (The J1939-71 PGN 65264 is
/// a different message - PTO Info with oil temperature - and is not used here.)
pub const ISO_11783_PGN_65091_REAR_PTO: u32 = 65091;
pub const SAE_J1939_PGN_65265_CCVS1: u32 = 65265;
pub const SAE_J1939_PGN_65253_HOURS: u32 = 65253;
pub const SAE_J1939_PGN_65262_ET1: u32 = 65262;
pub const SAE_J1939_PGN_65276_DD: u32 = 65276;
pub const SAE_J1939_PGN_61445_ETC2: u32 = 61445;
pub const SAE_J1939_PGN_65198_AIR1: u32 = 65198;
pub const SAE_J1939_PGN_65217_VDHR: u32 = 65217;
pub const SAE_J1939_PGN_65271_VEP1: u32 = 65271;
pub const SAE_J1939_PGN_65226_DM1: u32 = 65226;
/// SAE J1939-71 - 5.3 Time/Date (TD). The wire codec lives in
/// [`crate::payloads::timedate`].
pub const SAE_J1939_PGN_65254_TIME_DATE: u32 = 65254;
pub const SAE_J1939_PGN_60928_ADDRESS_CLAIMED: u32 = 60928;
pub const SAE_J1939_PGN_59904_REQUEST: u32 = 59904;
pub const SAE_J1939_PGN_59392_ACK: u32 = 59392;
pub const SAE_J1939_PGN_65240_COMMANDED_ADDRESS: u32 = 65240;
