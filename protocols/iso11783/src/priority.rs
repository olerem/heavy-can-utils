// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Default message priorities for this crate's PGNs.
//!
//! Each value is the ISO 11783-7:2002 Annex B default priority for that message
//! (and SAE J1939-71 for the shared lighting command, which agrees). The
//! constant name mirrors the matching [`crate::pgn`] constant, with `_PGN_`
//! replaced by `_PRIO_`.

/// Tractor facilities response (65033) default priority. ISO 11783-7 B.24.3.
pub const ISO_11783_PRIO_65033_TRACTOR_FACILITIES: u8 = 3;
/// Language command (65039) default priority. ISO 11783-7 B.21.
pub const ISO_11783_PRIO_65039_LANGUAGE: u8 = 6;
/// Auxiliary valve 0 estimated flow (65040) default priority. ISO 11783-7 B.11.
pub const ISO_11783_PRIO_65040_AUX_VALVE0_ESTIMATED: u8 = 3;
/// Auxiliary valve 0 measured flow (65056) default priority. ISO 11783-7 B.12.
pub const ISO_11783_PRIO_65056_AUX_VALVE0_MEASURED: u8 = 3;
/// Lighting command (65089) default priority. ISO 11783-7 B.18 (= SAE J1939-71).
pub const ISO_11783_PRIO_65089_LIGHTING_CMD: u8 = 3;
/// Maintain power (65095) default priority. ISO 11783-7 B.4.
pub const ISO_11783_PRIO_65095_MAINTAIN_POWER: u8 = 6;
/// Wheel-based speed and distance / WBSD (65096) default priority. ISO 11783-7 B.3.
pub const ISO_11783_PRIO_65096_WBSD: u8 = 3;
/// Ground-based speed and distance / GBSD (65097) default priority. ISO 11783-7 B.2.
pub const ISO_11783_PRIO_65097_GBSD: u8 = 3;
