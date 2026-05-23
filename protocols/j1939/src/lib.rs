// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

#![no_std]
#[cfg(not(feature = "std"))]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

pub mod address;
pub mod interval;
pub mod payloads;
pub mod pgn;
pub mod priority;
pub mod spn;

/// Shared wire-encoding helpers, re-exported from `payloads::codec` so consumers
/// (and the sibling `iso11783` crate) can use `j1939::codec`.
pub use payloads::codec;
