// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! End-to-end smoke test for the `hcan-tecud` ISO 11783-9 TECU gateway over two
//! real vcan interfaces.
//!
//! **Gated**: if the two vcan interfaces are not available - the common CI case
//! without the `vcan` module or `CAP_NET_ADMIN` - the test prints a skip notice
//! and passes. Override the interface names with `HCAN_TEST_VCAN_PT` /
//! `HCAN_TEST_VCAN_ISO` (defaults `vcan-pt` / `vcan-iso`). To exercise locally:
//!
//! ```sh
//! sudo modprobe vcan
//! for i in vcan-pt vcan-iso; do
//!   sudo ip link add "$i" type vcan && sudo ip link set up "$i"
//! done
//! cargo test -p tecud --test vcan_smoke -- --nocapture
//! ```
//!
//! It drives the full gateway path: inject CCVS1 (wheel speed) on the powertrain
//! bus, and observe the aggregated WBSD broadcast on the ISOBUS carry that speed.

// This is an integration test crate: unwrap/expect in its setup helpers is the
// intended "fail the test loudly" behaviour (the in-test allowances only cover
// `#[test]` fns, not helper fns).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket,
    interface_name_to_index,
};
use iso11783::payloads::wbsd::Wbsd;
use j1939::payloads::ccvs1::Ccvs1;

const PGN_CCVS1: u32 = 65265;
const PGN_WBSD: u32 = 65096;

fn iface(var: &str, default: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| default.to_string())
}

/// `(name, ifindex)` for a usable interface, or `None` -> skip.
fn usable(name: &str) -> Option<u32> {
    interface_name_to_index(name).ok()
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A broadcast sender bound to `sa` on `ifindex`.
fn open_sender(ifindex: u32, sa: u8) -> J1939Socket {
    let sock = J1939Socket::new().expect("sender socket");
    sock.set_broadcast(true).expect("sender broadcast");
    let bind = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(sa)
        .with_name(J1939_NO_NAME);
    sock.bind(&bind).expect("sender bind");
    sock
}

/// A global observer for one PGN on `ifindex`.
fn open_observer(ifindex: u32, pgn: u32) -> J1939Socket {
    let sock = J1939Socket::new().expect("observer socket");
    sock.set_broadcast(true).expect("observer broadcast");
    let filter = [libc::j1939_filter {
        name: 0,
        name_mask: 0,
        pgn,
        pgn_mask: 0x3FFFF,
        addr: 0,
        addr_mask: 0,
    }];
    sock.set_filter(&filter).expect("observer filter");
    let bind = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(J1939_NO_ADDR)
        .with_name(J1939_NO_NAME);
    sock.bind(&bind).expect("observer bind");
    sock
}

/// The TECU gateway must fold a powertrain CCVS1 wheel speed into its aggregated
/// model and re-broadcast it as WBSD on the ISOBUS.
#[test]
fn tecud_aggregates_pt_speed_into_iso_wbsd() {
    let pt = iface("HCAN_TEST_VCAN_PT", "vcan-pt");
    let iso = iface("HCAN_TEST_VCAN_ISO", "vcan-iso");
    let (Some(pt_idx), Some(iso_idx)) = (usable(&pt), usable(&iso)) else {
        eprintln!(
            "SKIP tecud vcan smoke test: need interfaces '{pt}' and '{iso}' \
             (set HCAN_TEST_VCAN_PT / HCAN_TEST_VCAN_ISO, or create them)"
        );
        return;
    };

    // Minimal translate-only config; the tx identity comes from --bind.
    let mut cfg = tempfile_toml();
    write!(
        cfg,
        "[[translate.plugin]]\nmodule = \"iso11783_9\"\nrx_if = \"{pt}\"\ntx_if = \"{iso}\"\n"
    )
    .expect("write config");
    let cfg_path = cfg.into_temp_path();

    let child = Command::new(env!("CARGO_BIN_EXE_hcan-tecud"))
        .args([
            "-c",
            cfg_path.to_str().expect("cfg path"),
            "--bind",
            &format!("{iso}:80"), // static SA 0x80 on the ISOBUS
            "-q",
        ])
        .spawn()
        .expect("spawn hcan-tecud");
    let _guard = ChildGuard(child);

    let sender = open_sender(pt_idx, 0x10);
    let observer = open_observer(iso_idx, PGN_WBSD);
    let epoll = Epoll::new().expect("epoll");
    epoll
        .add(observer.as_raw_fd(), EPOLLIN)
        .expect("epoll add observer");

    // A distinctive speed, well clear of the 255.996 km/h "not available" default.
    let target_kmh = 20.0_f32;
    let mut ccvs1 = Ccvs1::new();
    ccvs1.set_vehicle_speed_kmh(target_kmh as f64);
    let ccvs1_bytes = ccvs1.to_bytes();
    let pt_dest = J1939Addr::new(pt_idx, PGN_CCVS1)
        .with_address(J1939_NO_ADDR)
        .with_name(J1939_NO_NAME);

    // Keep injecting CCVS1 (tecud broadcasts every 100 ms from its current state)
    // until a WBSD reflects our speed, or we time out.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut events = vec![EpollEvent::default(); 4];
    let mut buf = [0u8; 64];
    let mut last_send = Instant::now() - Duration::from_secs(1);
    let mut saw_speed = false;

    while Instant::now() < deadline {
        if last_send.elapsed() >= Duration::from_millis(50) {
            let _ = sender.send(&ccvs1_bytes, &pt_dest);
            last_send = Instant::now();
        }

        match epoll.wait(&mut events, 50) {
            Ok(0) | Err(_) => continue,
            Ok(_) => {}
        }
        let Ok((len, peer)) = observer.recv(&mut buf) else {
            continue;
        };
        if peer.pgn != PGN_WBSD || len < 8 {
            continue;
        }
        let Some(wbsd) = Wbsd::from_bytes(&buf[..8]) else {
            continue;
        };
        if (wbsd.get_speed_kmh() - target_kmh).abs() < 0.5 {
            saw_speed = true;
            break;
        }
    }

    assert!(
        saw_speed,
        "tecud did not broadcast a WBSD reflecting the injected {target_kmh} km/h on {iso}"
    );
}

/// A tiny temp-file helper (no external crate): a uniquely-named file in the
/// system temp dir, removed on drop.
fn tempfile_toml() -> TempToml {
    // Uniqueness without rand/time: the OS pid plus this test's fixed name.
    let path = std::env::temp_dir().join(format!("hcan-tecud-smoke-{}.toml", std::process::id()));
    let file = std::fs::File::create(&path).expect("create temp config");
    TempToml { file, path }
}

struct TempToml {
    file: std::fs::File,
    path: std::path::PathBuf,
}

impl TempToml {
    fn into_temp_path(self) -> TempPath {
        TempPath(self.path)
    }
}

impl Write for TempToml {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

struct TempPath(std::path::PathBuf);

impl TempPath {
    fn to_str(&self) -> Option<&str> {
        self.0.to_str()
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
