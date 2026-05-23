// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! FFI Boundary Validation Tests
//!
//! These tests validate the correctness of all FFI transitions between safe Rust
//! code and unsafe kernel UAPI structures. Every structure layout, field offset,
//! and constant value is validated against known kernel UAPI values.
//!
//! These tests are critical for memory safety and must pass under Miri.

#[cfg(test)]
mod ffi_validation {
    use std::mem::{align_of, size_of};

    use libc::{AF_CAN, sockaddr_can};

    use crate::j1939_socket::{J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr};

    /// Validate sockaddr_can structure layout matches kernel UAPI
    ///
    /// Reference: include/uapi/linux/can.h
    #[test]
    fn test_sockaddr_can_layout() {
        // Validate overall size and alignment of sockaddr_can
        assert_eq!(
            size_of::<sockaddr_can>(),
            24,
            "sockaddr_can size must be exactly 24 bytes"
        );
        assert_eq!(
            align_of::<sockaddr_can>(),
            8,
            "sockaddr_can alignment must be 8 bytes"
        );
    }

    #[test]
    fn test_j1939_addr_layout() {
        // Validate the J1939 struct inside the can_addr union
        let sa: sockaddr_can = unsafe { std::mem::zeroed() };

        let sa_ptr = std::ptr::addr_of!(sa);
        let family_ptr = std::ptr::addr_of!(sa.can_family);
        let ifindex_ptr = std::ptr::addr_of!(sa.can_ifindex);
        let name_ptr = unsafe { std::ptr::addr_of!(sa.can_addr.j1939.name) };
        let pgn_ptr = unsafe { std::ptr::addr_of!(sa.can_addr.j1939.pgn) };
        let addr_ptr = unsafe { std::ptr::addr_of!(sa.can_addr.j1939.addr) };

        let base_addr = sa_ptr as usize;

        assert_eq!(
            family_ptr as usize - base_addr,
            0,
            "can_family offset must be 0"
        );

        assert_eq!(
            ifindex_ptr as usize - base_addr,
            4,
            "can_ifindex offset must be 4"
        );

        assert_eq!(
            name_ptr as usize - base_addr,
            8,
            "j1939.name offset must be 8"
        );

        assert_eq!(
            pgn_ptr as usize - base_addr,
            16,
            "j1939.pgn offset must be 16"
        );

        assert_eq!(
            addr_ptr as usize - base_addr,
            20,
            "j1939.addr offset must be 20"
        );
    }

    #[test]
    fn test_strict_provenance_sockaddr_cast() {
        // Ensure no strict provenance violations when manipulating sockaddr_can via raw pointers
        let mut sa: sockaddr_can = unsafe { std::mem::zeroed() };
        let sa_ptr = std::ptr::addr_of_mut!(sa);

        // Write values using addr_of_mut to respect strict provenance
        unsafe {
            std::ptr::write(std::ptr::addr_of_mut!((*sa_ptr).can_family), AF_CAN as u16);
            std::ptr::write(std::ptr::addr_of_mut!((*sa_ptr).can_ifindex), 1);
            std::ptr::write(
                std::ptr::addr_of_mut!((*sa_ptr).can_addr.j1939.name),
                0x1122334455667788,
            );
            std::ptr::write(
                std::ptr::addr_of_mut!((*sa_ptr).can_addr.j1939.pgn),
                0x44332211,
            );
            std::ptr::write(std::ptr::addr_of_mut!((*sa_ptr).can_addr.j1939.addr), 0x80);
        }

        // Validate values
        assert_eq!(sa.can_family, AF_CAN as u16);
        assert_eq!(sa.can_ifindex, 1);
        assert_eq!(unsafe { sa.can_addr.j1939.name }, 0x1122334455667788);
        assert_eq!(unsafe { sa.can_addr.j1939.pgn }, 0x44332211);
        assert_eq!(unsafe { sa.can_addr.j1939.addr }, 0x80);
    }

    /// Validate j1939_filter structure layout matches kernel UAPI
    ///
    /// Reference: include/uapi/linux/can/j1939.h
    #[test]
    fn test_j1939_filter_layout() {
        let filter: libc::j1939_filter = unsafe { std::mem::zeroed() };
        let base = std::ptr::addr_of!(filter) as usize;

        // Validate overall size and alignment
        assert_eq!(
            size_of::<libc::j1939_filter>(),
            32,
            "j1939_filter size must be exactly 32 bytes (64-bit alignment with padding)"
        );
        assert_eq!(
            align_of::<libc::j1939_filter>(),
            8,
            "j1939_filter alignment must be 8 bytes"
        );

        // Validate field offsets (from kernel: name, name_mask, pgn, pgn_mask, addr, addr_mask)
        assert_eq!(
            std::ptr::addr_of!(filter.name) as usize - base,
            0,
            "j1939_filter.name offset must be 0"
        );
        assert_eq!(
            std::ptr::addr_of!(filter.name_mask) as usize - base,
            8,
            "j1939_filter.name_mask offset must be 8"
        );
        assert_eq!(
            std::ptr::addr_of!(filter.pgn) as usize - base,
            16,
            "j1939_filter.pgn offset must be 16"
        );
        assert_eq!(
            std::ptr::addr_of!(filter.pgn_mask) as usize - base,
            20,
            "j1939_filter.pgn_mask offset must be 20"
        );
        assert_eq!(
            std::ptr::addr_of!(filter.addr) as usize - base,
            24,
            "j1939_filter.addr offset must be 24"
        );
        assert_eq!(
            std::ptr::addr_of!(filter.addr_mask) as usize - base,
            25,
            "j1939_filter.addr_mask offset must be 25"
        );
    }

    /// Validate J1939 socket option constants match kernel UAPI
    ///
    /// Reference: include/uapi/linux/can/j1939.h
    #[test]
    fn test_j1939_socket_constants() {
        // Socket level for J1939 (SOL_CAN_J1939)
        assert_eq!(
            libc::SOL_CAN_J1939,
            107,
            "SOL_CAN_J1939 must be 107 (CAN_J1939 + SOL_CAN_BASE)"
        );

        // Socket options
        assert_eq!(libc::SO_J1939_FILTER, 1, "SO_J1939_FILTER must be 1");
        // Note: SO_J1939_PROMISC is not defined in libc, it's value 2
        assert_eq!(libc::SO_J1939_SEND_PRIO, 3, "SO_J1939_SEND_PRIO must be 3");

        // Protocol constant
        assert_eq!(libc::CAN_J1939, 7, "CAN_J1939 protocol must be 7");

        // Special address values
        assert_eq!(libc::J1939_NO_ADDR, 0xFF, "J1939_NO_ADDR must be 0xFF");
        assert_eq!(libc::J1939_NO_NAME, 0, "J1939_NO_NAME must be 0");
        assert_eq!(libc::J1939_NO_PGN, 0x40000, "J1939_NO_PGN must be 0x40000");
    }

    /// Validate safe wrapper constants match libc constants
    #[test]
    fn test_j1939_wrapper_constants() {
        assert_eq!(
            J1939_NO_ADDR,
            libc::J1939_NO_ADDR,
            "Wrapper J1939_NO_ADDR must match libc"
        );
        assert_eq!(
            J1939_NO_NAME,
            libc::J1939_NO_NAME,
            "Wrapper J1939_NO_NAME must match libc"
        );
        assert_eq!(
            J1939_NO_PGN,
            libc::J1939_NO_PGN,
            "Wrapper J1939_NO_PGN must match libc"
        );
    }

    /// Validate J1939Addr to/from sockaddr_can roundtrip conversion
    #[test]
    fn test_j1939addr_roundtrip_conversion() {
        let original = J1939Addr::new(3, 0xEF00)
            .with_name(0x1234567890ABCDEF)
            .with_address(0x42);

        // Convert to sockaddr_can and back
        let sockaddr = original.to_sockaddr_can();
        let reconstructed = J1939Addr::from_sockaddr_can(&sockaddr, 3);

        // Verify all fields preserved
        assert_eq!(
            reconstructed.interface_index, original.interface_index,
            "Interface index must be preserved"
        );
        assert_eq!(reconstructed.name, original.name, "NAME must be preserved");
        assert_eq!(reconstructed.pgn, original.pgn, "PGN must be preserved");
        assert_eq!(
            reconstructed.addr, original.addr,
            "Address must be preserved"
        );

        // Verify sockaddr_can fields
        assert_eq!(
            sockaddr.can_family, AF_CAN as u16,
            "can_family must be AF_CAN"
        );
        assert_eq!(
            sockaddr.can_ifindex, 3,
            "can_ifindex must match interface_index"
        );
        assert_eq!(
            unsafe { sockaddr.can_addr.j1939.name },
            0x1234567890ABCDEF,
            "j1939.name must be preserved"
        );
        assert_eq!(
            unsafe { sockaddr.can_addr.j1939.pgn },
            0xEF00,
            "j1939.pgn must be preserved"
        );
        assert_eq!(
            unsafe { sockaddr.can_addr.j1939.addr },
            0x42,
            "j1939.addr must be preserved"
        );
    }

    /// Validate filter construction used by daemons
    #[test]
    fn test_filter_construction_safety() {
        // This pattern is used throughout the daemons
        let filter = libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: 0xEF00,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        };

        // Verify no UB when reading the struct (Miri will catch padding issues)
        let bytes = unsafe {
            std::slice::from_raw_parts(
                &filter as *const _ as *const u8,
                size_of::<libc::j1939_filter>(),
            )
        };
        assert_eq!(bytes.len(), 32, "Filter must be 32 bytes");

        // Verify filter values
        assert_eq!(filter.pgn, 0xEF00);
        assert_eq!(filter.pgn_mask, 0x3FFFF);
    }

    /// Validate filter array construction for setsockopt
    #[test]
    fn test_filter_array_construction() {
        // Pattern used in daemons: multiple filters in an array
        let filters = [
            libc::j1939_filter {
                name: 0,
                name_mask: 0,
                pgn: 60928, // ADDRESS_CLAIMED
                pgn_mask: 0x3FFFF,
                addr: 0,
                addr_mask: 0,
            },
            libc::j1939_filter {
                name: 0,
                name_mask: 0,
                pgn: 59904, // REQUEST
                pgn_mask: 0x3FFFF,
                addr: 0,
                addr_mask: 0,
            },
        ];

        // Verify array layout is contiguous
        assert_eq!(filters.len(), 2);
        let ptr = filters.as_ptr();
        let size = size_of::<libc::j1939_filter>();

        unsafe {
            let first = *ptr;
            let second = *ptr.add(1);

            assert_eq!(first.pgn, 60928);
            assert_eq!(second.pgn, 59904);

            // Verify pointer arithmetic is correct
            assert_eq!(
                ptr.add(1) as usize - ptr as usize,
                size,
                "Filter elements must be contiguous"
            );
        }
    }
}
