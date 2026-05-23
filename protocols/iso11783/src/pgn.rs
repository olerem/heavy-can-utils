// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

pub const ISO_11783_PGN_46080_WSM: u32 = 46080;
pub const ISO_11783_PGN_59904_ACK: u32 = 59904;
pub const ISO_11783_PGN_60928_ADDRESS_CLAIMED: u32 = 60928;
/// ISO 11783-7 B.24.3 Tractor facility response. (The J1939/ISOBUS PGN 65089 is
/// the Lighting command; the facility response is 65033.)
pub const ISO_11783_PGN_65033_TRACTOR_FACILITIES: u32 = 65033;
/// Auxiliary valve 0 estimated flow (B.11); valve N is 65040+N.
pub const ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED: u32 = 65040;
/// Auxiliary valve 0 measured flow (B.12); valve N is 65056+N.
pub const ISO_11783_PGN_65056_AUX_VALVE0_MEASURED: u32 = 65056;
pub const ISO_11783_PGN_65088_LIGHTING_DATA: u32 = 65088;
/// ISO 11783-7 B.18 Lighting command. (The J1939-71 PGN 64931 is EEC6, a
/// different message.)
pub const ISO_11783_PGN_65089_LIGHTING_CMD: u32 = 65089;
pub const ISO_11783_PGN_65039_LANGUAGE: u32 = 65039;
pub const ISO_11783_PGN_65095_MAINTAIN_POWER: u32 = 65095;
pub const ISO_11783_PGN_65096_WBSD: u32 = 65096;
pub const ISO_11783_PGN_65097_GBSD: u32 = 65097;
