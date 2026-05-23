// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! End-to-end smoke test for `hcan-timedated` over a real vcan interface.
//!
//! **Gated**: if no usable vcan interface is available - the common CI case
//! without the `vcan` kernel module or `CAP_NET_ADMIN` - the test prints a skip
//! notice and passes. Override the interface with `HCAN_TEST_VCAN` (default
//! `vcan0`). To exercise it:
//!
//! ```sh
//! sudo modprobe vcan
//! sudo ip link add vcan0 type vcan && sudo ip link set up vcan0
//! cargo test -p timedated --test vcan_smoke -- --nocapture
//! ```
//!
//! It drives the real server: send a Request (SAE J1939-21, PGN 59904) for the
//! Time/Date PGN (SAE J1939-71, PGN 65254) and observe the Time/Date response.

// This is an integration test crate: unwrap/expect in its setup helpers is the
// intended "fail the test loudly" behaviour (the in-test allowances only cover
// `#[test]` fns, not helper fns).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket,
    interface_name_to_index,
};

const PGN_REQUEST: u32 = 59904;
const PGN_TIME_DATE: u32 = 65254;
const ADDR_GLOBAL: u8 = 255;

fn test_iface() -> String {
    std::env::var("HCAN_TEST_VCAN").unwrap_or_else(|_| "vcan0".to_string())
}

fn usable_iface() -> Option<(String, u32)> {
    let name = test_iface();
    interface_name_to_index(&name).ok().map(|idx| (name, idx))
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `hcan-timedated` must answer a request-for-Time/Date with a Time/Date message
/// (PGN 65254), a well-formed 8-byte payload.
#[test]
fn timedated_answers_time_date_request() {
    let Some((iface, ifindex)) = usable_iface() else {
        eprintln!("SKIP: no usable vcan interface (set HCAN_TEST_VCAN, or create vcan0)");
        return;
    };

    // Server bound to a fixed SA on the bus.
    let _server = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_hcan-timedated"))
            .args(["-i", &iface, "-a", "0xF0", "-q"])
            .spawn()
            .expect("spawn hcan-timedated"),
    );

    // Requester at SA 0x20 - it both sends the request and receives the reply
    // (the server addresses its response back to the requester's SA).
    let requester = J1939Socket::new().expect("requester socket");
    requester.set_broadcast(true).expect("requester broadcast");
    let bind = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(0x20)
        .with_name(J1939_NO_NAME);
    requester.bind(&bind).expect("requester bind");

    let epoll = Epoll::new().expect("epoll");
    epoll
        .add(requester.as_raw_fd(), EPOLLIN)
        .expect("epoll add requester");

    // Request for PGN 65254, sent to the global address so the server sees it.
    let req_dest = J1939Addr::new(ifindex, PGN_REQUEST)
        .with_address(ADDR_GLOBAL)
        .with_name(J1939_NO_NAME);
    let body = [
        (PGN_TIME_DATE & 0xFF) as u8,
        (PGN_TIME_DATE >> 8) as u8,
        (PGN_TIME_DATE >> 16) as u8,
    ];

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut events = vec![EpollEvent::default(); 4];
    let mut buf = [0u8; 64];
    let mut last_send = Instant::now() - Duration::from_secs(1);
    let mut answered = false;

    while Instant::now() < deadline {
        // (Re)send the request periodically in case the server is still binding.
        if last_send.elapsed() >= Duration::from_millis(100) {
            let _ = requester.send(&body, &req_dest);
            last_send = Instant::now();
        }
        match epoll.wait(&mut events, 100) {
            Ok(0) | Err(_) => continue,
            Ok(_) => {}
        }
        let Ok((len, peer)) = requester.recv(&mut buf) else {
            continue;
        };
        if peer.pgn != PGN_TIME_DATE || len < 8 {
            continue;
        }
        // Byte 3 is the month (SAE J1939-71 SPN 963): a light sanity check on the
        // encoding that holds regardless of the exact wall-clock time.
        let month = buf[3];
        assert!((1..=12).contains(&month), "implausible month byte: {month}");
        answered = true;
        break;
    }

    assert!(
        answered,
        "hcan-timedated did not answer a Time/Date request on {iface}"
    );
}
