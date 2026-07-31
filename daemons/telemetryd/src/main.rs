#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hcan-telemetryd` - the telemetry provider daemon.
//!
//! One provider daemon reads the selected telemetry source (the scripted working
//! day, or a live SCS game feed such as Euro Truck Simulator 2) and republishes a
//! single normalized [`telemetry::TelemetrySnapshot`] to a small tmpfs file. The
//! CAN emitter daemons read that one snapshot, so they all sample the *same*
//! frame - coherent by construction - and none of them needs to know about any
//! game format. Selecting the source is a run-time choice here (`--telemetry`);
//! the daemons only choose whether to follow this snapshot (`--source`).
//!
//! This is **not** a CAN function daemon: it binds no J1939 identity and is not
//! part of the `hcan-topology` node model. It is deployed as its own per-instance
//! service alongside a truck's CAN daemons.
//!
//! # Publishing
//!
//! The snapshot is written atomically (temp file + `rename`), so a reader never
//! sees a torn record. On shutdown the file is removed, which makes consumers in
//! `auto`/`provider` mode fall back to their scripted day - the provider going
//! away degrades gracefully instead of freezing the cluster on a stale frame.
//!
//! # Instances
//!
//! `--instance <name>` scopes the snapshot path so several emulations coexist on
//! one host. With stock ETS2 only one *live* feed is possible per machine (the
//! plugin uses a fixed shared-memory path), but any number of scripted instances
//! can run alongside it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use heavy_can_core::diag::{Verbosity, init_logging};
use telemetry::{Provider, SnapshotWriter, default_snapshot_path};
use tokio::signal::unix::{SignalKind, signal};

#[derive(Parser, Debug)]
#[command(
    name = "hcan-telemetryd",
    about = "Telemetry provider daemon: republish one coherent vehicle snapshot from a scripted or live source"
)]
struct Args {
    /// Telemetry source: `scripted` (the working-day timeline), `ets2`/`ats`/`scs`
    /// (a live game feed at the autodetected shared-memory path), or an explicit
    /// path / `scs:<path>`.
    #[arg(long, env = "HCAN_TELEMETRY", default_value = "scripted")]
    telemetry: String,

    /// Instance name; scopes the snapshot path so multiple emulations coexist.
    #[arg(long, env = "HCAN_INSTANCE", default_value = "default")]
    instance: String,

    /// Explicit snapshot file to publish (overrides the instance-derived path).
    #[arg(long, env = "HCAN_SNAPSHOT_PATH")]
    snapshot_path: Option<String>,

    /// Publish period, milliseconds.
    #[arg(long, default_value_t = 50)]
    rate_ms: u64,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long, conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long, action = clap::ArgAction::Count)]
    verbose: u8,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    init_logging(Verbosity::from_flags(args.quiet, args.verbose));

    let mut provider = Provider::from_spec(&args.telemetry)
        .with_context(|| format!("invalid --telemetry source '{}'", args.telemetry))?;
    let path = args
        .snapshot_path
        .map(PathBuf::from)
        .unwrap_or_else(|| default_snapshot_path(&args.instance));
    let mut writer = SnapshotWriter::new(&path);

    log::info!(
        "hcan-telemetryd: instance '{}', source {}, publishing to {} every {} ms",
        args.instance,
        provider.describe(),
        path.display(),
        args.rate_ms
    );

    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(args.rate_ms.max(1)));
    let mut sigint = signal(SignalKind::interrupt()).context("install SIGINT handler")?;
    let mut sigterm = signal(SignalKind::terminate()).context("install SIGTERM handler")?;
    let mut last_source = None;

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let snap = provider.snapshot(start.elapsed());
                if last_source != Some(snap.source) {
                    log::info!("telemetry source is now: {}", snap.source.label());
                    last_source = Some(snap.source);
                }
                if let Err(e) = writer.publish(&snap) {
                    log::warn!("publish to {} failed: {e}", path.display());
                }
            }
            _ = sigint.recv() => { log::info!("SIGINT: shutting down"); break; }
            _ = sigterm.recv() => { log::info!("SIGTERM: shutting down"); break; }
        }
    }

    // Remove the snapshot so consumers fall back to their scripted day rather than
    // reading a frozen last frame.
    if let Err(e) = std::fs::remove_file(&path) {
        log::debug!("could not remove {}: {e}", path.display());
    }
    Ok(())
}
