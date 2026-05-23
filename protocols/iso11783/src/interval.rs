// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Default transmit cadences (transmission repetition rate) for this crate's
//! PGNs, in milliseconds. Verified against ISO 11783-7:2002. The name mirrors
//! the matching [`crate::pgn`] constant, with `_PGN_` replaced by `_INTERVAL_`
//! and an `_MS` unit suffix.

/// Lighting command (65089) transmit cadence, ms. ISO 11783-7 B.18: on change of
/// lamp state, max 1 s between messages and no more than 10 messages per second;
/// 100 ms is that maximum rate.
pub const ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS: u64 = 100;
