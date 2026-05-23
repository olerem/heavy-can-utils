// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! UAPI Validation Module (only compiled with uapi-validation feature)
//!
//! This module provides compile-time and test-time validation that our libc-based
//! FFI definitions match the actual kernel UAPI headers.
//!
//! ## For Kernel Maintainers
//!
//! When you modify kernel UAPI headers, drop the new headers into `uapi/` and run:
//! ```bash
//! HEAVY_CAN_VALIDATE_UAPI=1 cargo test --features uapi-validation
//! ```
//!
//! Any mismatches will cause test failures, allowing you to update the safe wrappers.

#![cfg(feature = "uapi-validation")]

// Include bindgen-generated bindings
#[allow(non_upper_case_globals)]
#[allow(non_camel_case_types)]
#[allow(non_snake_case)]
#[allow(dead_code)]
#[allow(clippy::all)]
mod kernel_uapi {
    include!(concat!(env!("OUT_DIR"), "/uapi_bindings.rs"));
}

#[cfg(test)]
mod tests {
    use std::mem::{align_of, size_of};

    use super::kernel_uapi;

    /// Validate j1939_filter: libc vs kernel UAPI
    #[test]
    fn test_j1939_filter_matches_kernel() {
        // Size and alignment
        assert_eq!(
            size_of::<libc::j1939_filter>(),
            size_of::<kernel_uapi::j1939_filter>(),
            "j1939_filter size mismatch: libc={}, kernel={}",
            size_of::<libc::j1939_filter>(),
            size_of::<kernel_uapi::j1939_filter>()
        );
        assert_eq!(
            align_of::<libc::j1939_filter>(),
            align_of::<kernel_uapi::j1939_filter>(),
            "j1939_filter alignment mismatch"
        );

        // Field offsets
        let libc_filter: libc::j1939_filter = unsafe { std::mem::zeroed() };
        let kernel_filter: kernel_uapi::j1939_filter = unsafe { std::mem::zeroed() };

        let libc_base = std::ptr::addr_of!(libc_filter) as usize;
        let kernel_base = std::ptr::addr_of!(kernel_filter) as usize;

        assert_eq!(
            std::ptr::addr_of!(libc_filter.name) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.name) as usize - kernel_base,
            "j1939_filter.name offset mismatch"
        );

        assert_eq!(
            std::ptr::addr_of!(libc_filter.name_mask) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.name_mask) as usize - kernel_base,
            "j1939_filter.name_mask offset mismatch"
        );

        assert_eq!(
            std::ptr::addr_of!(libc_filter.pgn) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.pgn) as usize - kernel_base,
            "j1939_filter.pgn offset mismatch"
        );

        assert_eq!(
            std::ptr::addr_of!(libc_filter.pgn_mask) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.pgn_mask) as usize - kernel_base,
            "j1939_filter.pgn_mask offset mismatch"
        );

        assert_eq!(
            std::ptr::addr_of!(libc_filter.addr) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.addr) as usize - kernel_base,
            "j1939_filter.addr offset mismatch"
        );

        assert_eq!(
            std::ptr::addr_of!(libc_filter.addr_mask) as usize - libc_base,
            std::ptr::addr_of!(kernel_filter.addr_mask) as usize - kernel_base,
            "j1939_filter.addr_mask offset mismatch"
        );
    }

    /// Validate sockaddr_can: libc vs kernel UAPI
    #[test]
    fn test_sockaddr_can_matches_kernel() {
        assert_eq!(
            size_of::<libc::sockaddr_can>(),
            size_of::<kernel_uapi::sockaddr_can>(),
            "sockaddr_can size mismatch: libc={}, kernel={}",
            size_of::<libc::sockaddr_can>(),
            size_of::<kernel_uapi::sockaddr_can>()
        );
        assert_eq!(
            align_of::<libc::sockaddr_can>(),
            align_of::<kernel_uapi::sockaddr_can>(),
            "sockaddr_can alignment mismatch"
        );
    }

    /// Validate J1939 constants: libc vs kernel UAPI
    #[test]
    fn test_j1939_constants_match_kernel() {
        // Note: bindgen generates u32 for #define constants, libc uses typed constants
        assert_eq!(
            libc::J1939_NO_ADDR,
            kernel_uapi::J1939_NO_ADDR as u8,
            "J1939_NO_ADDR constant mismatch"
        );

        assert_eq!(
            libc::J1939_NO_NAME,
            kernel_uapi::J1939_NO_NAME as u64,
            "J1939_NO_NAME constant mismatch"
        );

        assert_eq!(
            libc::J1939_NO_PGN,
            kernel_uapi::J1939_NO_PGN as u32,
            "J1939_NO_PGN constant mismatch"
        );

        assert_eq!(
            libc::J1939_MAX_UNICAST_ADDR,
            kernel_uapi::J1939_MAX_UNICAST_ADDR as u8,
            "J1939_MAX_UNICAST_ADDR constant mismatch"
        );

        assert_eq!(
            libc::J1939_IDLE_ADDR,
            kernel_uapi::J1939_IDLE_ADDR as u8,
            "J1939_IDLE_ADDR constant mismatch"
        );
    }

    /// Validate socket options: libc vs kernel UAPI
    #[test]
    fn test_socket_options_match_kernel() {
        assert_eq!(
            libc::SOL_CAN_J1939,
            kernel_uapi::SOL_CAN_J1939 as i32,
            "SOL_CAN_J1939 constant mismatch"
        );

        assert_eq!(
            libc::SO_J1939_FILTER,
            kernel_uapi::SO_J1939_FILTER as i32,
            "SO_J1939_FILTER constant mismatch"
        );

        assert_eq!(
            libc::SO_J1939_SEND_PRIO,
            kernel_uapi::SO_J1939_SEND_PRIO as i32,
            "SO_J1939_SEND_PRIO constant mismatch"
        );

        assert_eq!(
            libc::CAN_J1939,
            kernel_uapi::CAN_J1939 as i32,
            "CAN_J1939 protocol constant mismatch"
        );
    }

    /// Cross-validate: Our tests should match kernel reality
    #[test]
    fn test_kernel_uapi_known_values() {
        // These are the actual kernel UAPI values
        assert_eq!(kernel_uapi::J1939_NO_ADDR, 0xFF);
        assert_eq!(kernel_uapi::J1939_NO_NAME, 0);
        assert_eq!(kernel_uapi::J1939_NO_PGN, 0x40000);
        assert_eq!(kernel_uapi::J1939_IDLE_ADDR, 0xFE);
        assert_eq!(kernel_uapi::J1939_MAX_UNICAST_ADDR, 0xFD);

        // Socket options
        assert_eq!(kernel_uapi::SO_J1939_FILTER, 1);
        assert_eq!(kernel_uapi::SO_J1939_SEND_PRIO, 3);
    }
}
