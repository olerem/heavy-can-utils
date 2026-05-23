// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

// Unlike the daemons (which `#![forbid(unsafe_code)]`), this core crate wraps the
// CAN/J1939 kernel UAPI and so needs `unsafe` for its FFI.
#![allow(unsafe_code)]

pub mod can_raw;
pub mod diag;
pub mod j1939;
#[cfg(feature = "async")]
pub mod j1939_async;
pub mod j1939_socket;
pub mod stats;
pub mod sys;
pub mod watchdog;

#[cfg(test)]
pub mod tests;

#[cfg(feature = "uapi-validation")]
mod uapi_validation;
