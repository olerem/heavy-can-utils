// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Diagnostic: decode and print the live SCS telemetry shared-memory file through
//! the real [`telemetry::scs`] reader, then the mapped [`telemetry::TelemetrySnapshot`].
//!
//! Usage: `cargo run -p telemetry --example scs-dump -- [path]`
//! (path defaults to the autodetected snap/native shared-memory location).

use std::path::PathBuf;

use telemetry::TelemetrySnapshot;
use telemetry::scs::{DEFAULT_NATIVE_PATH, DEFAULT_SNAP_PATH, ScsReader};

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let snap = PathBuf::from(DEFAULT_SNAP_PATH);
            if snap.exists() {
                snap
            } else {
                PathBuf::from(DEFAULT_NATIVE_PATH)
            }
        });
    println!("reading: {}", path.display());

    match ScsReader::new(&path).read() {
        Ok(Some(raw)) => {
            println!("live={}\n{raw:#?}", raw.is_live());
            println!(
                "\n--- mapped snapshot ---\n{:#?}",
                TelemetrySnapshot::from_scs(&raw)
            );
        }
        Ok(None) => println!("file present but too short to decode a frame"),
        Err(e) => println!("read error: {e}"),
    }
}
