// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! End-to-end smoke tests for `hcan-acd` over a real vcan interface.
//!
//! **Gated**: if no usable vcan interface is available - the common CI case
//! without the `vcan` kernel module or `CAP_NET_ADMIN` - the tests print a skip
//! notice and pass, so they never break a vcan-less CI. Point them at an
//! interface with `HCAN_TEST_VCAN=<iface>` (default `vcan0`). To exercise them:
//!
//! ```sh
//! sudo modprobe vcan
//! sudo ip link add vcan0 type vcan && sudo ip link set up vcan0
//! cargo test -p acd --test vcan_smoke -- --nocapture
//! ```
//!
//! Scenarios, per ISO 11783-5:2018: happy-flow claim (4.5.1), shutdown release
//! via a cannot-claim (4.4.2.4), the two arbitration outcomes - defend (4.5.4.2)
//! and yield (4.5.3) - and a request-for-address-claimed response (4.5.2 d)).

// This is an integration test crate: unwrap/expect in its setup helpers is the
// intended "fail the test loudly" behaviour (the in-test allowances only cover
// `#[test]` fns, not helper fns).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use heavy_can_core::can_raw::CanRawSocket;
use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket,
    interface_name_to_index,
};

/// All scenarios share one vcan bus, so only one daemon may run at a time. cargo
/// runs a binary's tests in parallel threads, so serialize them here.
fn serialize() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const PGN_ADDRESS_CLAIMED: u32 = 60928;
const PGN_REQUEST: u32 = 59904;
const ADDR_GLOBAL: u8 = 255;
const ADDR_NULL: u8 = 254;

/// Our device-under-test NAME.
const DUT_NAME: u64 = 0x0000_0C00_0000_0055;
/// A NAME numerically greater than the DUT's - lower J1939 priority, so the DUT
/// wins arbitration and defends.
const LOWER_PRIORITY_NAME: u64 = 0xFFFF_FFFF_FFFF_FFFF;
/// A NAME numerically smaller than the DUT's - higher priority, so the DUT loses
/// and yields.
const HIGHER_PRIORITY_NAME: u64 = 0x0000_0000_0000_0001;

/// The vcan interface to test against (`HCAN_TEST_VCAN`, default `vcan0`).
fn test_iface() -> String {
    std::env::var("HCAN_TEST_VCAN").unwrap_or_else(|_| "vcan0".to_string())
}

/// A usable vcan interface `(name, ifindex)`, or `None` when the test should skip.
fn usable_iface() -> Option<(String, u32)> {
    let name = test_iface();
    interface_name_to_index(&name).ok().map(|idx| (name, idx))
}

/// Kill the spawned daemon on drop so a failing assertion never leaks it.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Spawn `hcan-acd` on `iface` with NAME `name` plus the given identity args
/// (`-a`, and optionally `-r`), quietly.
fn spawn_acd(iface: &str, name: u64, extra: &[&str]) -> ChildGuard {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hcan-acd"));
    cmd.args(["-i", iface, "-n", &format!("0x{name:016X}")]);
    cmd.args(extra);
    cmd.arg("-q");
    ChildGuard(cmd.spawn().expect("spawn hcan-acd"))
}

/// Send `SIGINT` to a spawned daemon so it runs its graceful-shutdown path.
fn send_sigint(child: &ChildGuard) {
    let pid = child.0.id() as libc::pid_t;
    // SAFETY: kill(2) with a known pid and a valid signal number.
    unsafe {
        libc::kill(pid, libc::SIGINT);
    }
}

/// A single-PGN observer/injector on one interface.
struct Bus {
    ifindex: u32,
    sock: J1939Socket,
    epoll: Epoll,
    buf: [u8; 64],
}

impl Bus {
    /// Open an Address-Claimed (PGN 60928) observer, bound globally.
    fn observe_claims(ifindex: u32) -> Self {
        let sock = J1939Socket::new().expect("observer socket");
        sock.set_broadcast(true).expect("observer broadcast");
        let filter = [libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: PGN_ADDRESS_CLAIMED,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        }];
        sock.set_filter(&filter).expect("observer filter");
        let bind = J1939Addr::new(ifindex, J1939_NO_PGN)
            .with_address(ADDR_GLOBAL)
            .with_name(J1939_NO_NAME);
        sock.bind(&bind).expect("observer bind");
        let epoll = Epoll::new().expect("epoll");
        epoll
            .add(sock.as_raw_fd(), EPOLLIN)
            .expect("epoll add observer");
        Self {
            ifindex,
            sock,
            epoll,
            buf: [0u8; 64],
        }
    }

    /// Wait until an Address-Claimed frame satisfying `pred(source_sa, name)`
    /// arrives, or `timeout` elapses. Returns whether it was seen.
    fn wait_for_claim(&mut self, timeout: Duration, mut pred: impl FnMut(u8, u64) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let mut events = vec![EpollEvent::default(); 4];
        while Instant::now() < deadline {
            let ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(i32::MAX as u128) as i32;
            match self.epoll.wait(&mut events, ms) {
                Ok(0) | Err(_) => continue,
                Ok(_) => {}
            }
            let Ok((len, peer)) = self.sock.recv(&mut self.buf) else {
                continue;
            };
            if peer.pgn != PGN_ADDRESS_CLAIMED || len < 8 {
                continue;
            }
            let mut name_bytes = [0u8; 8];
            name_bytes.copy_from_slice(&self.buf[..8]);
            if pred(peer.addr, u64::from_le_bytes(name_bytes)) {
                return true;
            }
        }
        false
    }
}

/// Impersonate another CF claiming `sa` with NAME `name` (an Address-Claimed from
/// source address `sa`). Injected as a raw CAN frame because the J1939 stack
/// refuses to *send* an address-claimed from an SA it considers claimed by
/// another NAME, so we craft the frame on the wire directly.
fn inject_claim(ifindex: u32, sa: u8, name: u64) {
    let sock = CanRawSocket::new().expect("raw can socket");
    sock.bind(ifindex).expect("raw can bind");

    // 29-bit J1939 id: priority 6, PGN 60928 (PF 0xEE, PS 0xFF broadcast), SA=sa.
    // 0x18EEFF00 | sa, with the extended-frame flag for `struct can_frame`.
    let can_id: u32 = 0x18EE_FF00 | u32::from(sa) | 0x8000_0000;
    let mut frame = [0u8; 16];
    frame[0..4].copy_from_slice(&can_id.to_le_bytes());
    frame[4] = 8; // DLC
    frame[8..16].copy_from_slice(&name.to_le_bytes());
    sock.send(&frame).expect("inject claim frame");
}

/// Send a request-for-address-claimed (a Request for PGN 60928) from `from_sa`.
fn inject_request_for_claim(ifindex: u32, from_sa: u8) {
    let sock = J1939Socket::new().expect("requester socket");
    sock.set_broadcast(true).expect("requester broadcast");
    let src = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(from_sa)
        .with_name(J1939_NO_NAME);
    sock.bind(&src).expect("requester bind");
    let dest = J1939Addr::new(ifindex, PGN_REQUEST)
        .with_address(ADDR_GLOBAL)
        .with_name(J1939_NO_NAME);
    // 3-byte requested PGN, little-endian: 60928 = 0x00EE00.
    let pgn = PGN_ADDRESS_CLAIMED;
    let body = [(pgn & 0xFF) as u8, (pgn >> 8) as u8, (pgn >> 16) as u8];
    sock.send(&body, &dest).expect("inject request");
}

const CLAIM_TIMEOUT: Duration = Duration::from_secs(3);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Common preamble: skip if no vcan, else start observing and spawn acd, waiting
/// for its initial claim of `pref_sa`. Returns the running bus + daemon guard.
fn claim_or_skip(extra: &[&str], pref_sa: u8) -> Option<(String, Bus, ChildGuard)> {
    let (iface, ifindex) = usable_iface()?;
    let mut bus = Bus::observe_claims(ifindex);
    let daemon = spawn_acd(&iface, DUT_NAME, extra);
    let claimed = bus.wait_for_claim(CLAIM_TIMEOUT, |sa, name| sa == pref_sa && name == DUT_NAME);
    assert!(
        claimed,
        "hcan-acd did not claim preferred SA 0x{pref_sa:02X} on {iface}"
    );
    Some((iface, bus, daemon))
}

/// Happy flow: on a quiet bus, acd claims its preferred address.
#[test]
fn acd_claims_configured_address() {
    let _serial = serialize();
    let pref = 0x50;
    let Some((_iface, _bus, _daemon)) = claim_or_skip(&["-a", "80"], pref) else {
        eprintln!("SKIP: no usable vcan interface (set HCAN_TEST_VCAN, or create vcan0)");
        return;
    };
}

/// Won arbitration: a lower-priority (numerically greater NAME) challenger claims
/// our SA, so acd must defend by re-announcing the same address.
#[test]
fn acd_defends_against_lower_priority_challenger() {
    let _serial = serialize();
    let pref = 0x50;
    let Some((_iface, mut bus, _daemon)) = claim_or_skip(&["-a", "80"], pref) else {
        eprintln!("SKIP: no usable vcan interface");
        return;
    };

    inject_claim(bus.ifindex, pref, LOWER_PRIORITY_NAME);

    let defended = bus.wait_for_claim(RESPONSE_TIMEOUT, |sa, name| sa == pref && name == DUT_NAME);
    assert!(
        defended,
        "acd did not defend SA 0x{pref:02X} against a lower-priority challenger"
    );
}

/// Lost arbitration: a higher-priority (numerically smaller NAME) challenger
/// claims our SA, so acd must yield and claim the next address in range.
#[test]
fn acd_yields_to_higher_priority_challenger() {
    let _serial = serialize();
    let pref = 0x50;
    let next = 0x51;
    // Range 0x50..=0x60 (decimal 80..=96) gives acd somewhere to move.
    let Some((_iface, mut bus, _daemon)) = claim_or_skip(&["-a", "80", "-r", "80-96"], pref) else {
        eprintln!("SKIP: no usable vcan interface");
        return;
    };

    inject_claim(bus.ifindex, pref, HIGHER_PRIORITY_NAME);

    let yielded = bus.wait_for_claim(RESPONSE_TIMEOUT, |sa, name| sa == next && name == DUT_NAME);
    assert!(
        yielded,
        "acd did not yield 0x{pref:02X} and claim the next address 0x{next:02X}"
    );
}

/// A request-for-address-claimed while holding an address must be answered with
/// our address-claim.
#[test]
fn acd_responds_to_request_for_address_claimed() {
    let _serial = serialize();
    let pref = 0x50;
    let Some((_iface, mut bus, _daemon)) = claim_or_skip(&["-a", "80"], pref) else {
        eprintln!("SKIP: no usable vcan interface");
        return;
    };

    inject_request_for_claim(bus.ifindex, 0x20);

    let responded = bus.wait_for_claim(RESPONSE_TIMEOUT, |sa, name| sa == pref && name == DUT_NAME);
    assert!(
        responded,
        "acd did not answer a request-for-address-claimed with its claim"
    );
}

/// On SIGINT, acd must yield its address with a cannot-claim (NULL SA) so the bus
/// learns the address is free.
#[test]
fn acd_releases_address_on_shutdown() {
    let _serial = serialize();
    let pref = 0x50;
    let Some((_iface, mut bus, daemon)) = claim_or_skip(&["-a", "80"], pref) else {
        eprintln!("SKIP: no usable vcan interface");
        return;
    };

    send_sigint(&daemon);

    let released = bus.wait_for_claim(RESPONSE_TIMEOUT, |sa, name| {
        sa == ADDR_NULL && name == DUT_NAME
    });
    assert!(
        released,
        "acd did not release its address (cannot-claim, SA 0x{ADDR_NULL:02X}) on shutdown"
    );
}
