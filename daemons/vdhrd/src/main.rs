#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `vdhrd` - High Resolution Vehicle Distance (VDHR, PGN 65217) emitter.
//!
//! Broadcasts the total vehicle distance (odometer) for the cluster. It sits in
//! the **engine Controller Function** (binds the engine NAME, default SA 0x00)
//! next to `ccvsd`, because the odometer and the speedometer are two views of
//! the same vehicle motion: `vdhrd` reads the total distance out of the shared
//! [`vehicle_model::VehicleModel`], which is the time integral of the very road
//! speed `ccvsd` broadcasts - so the odometer can never disagree with the speed.
//!
//! Values flow through the [`source::DistanceSource`] seam, so a real distance
//! sensor or a bridge is a drop-in replacement; the transmit loop and the
//! [`Vdhr`] encoder are untouched.

mod source;

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, TelemetryArgs, setup_broadcast_emitter};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_daemon::{Component, RunConfig, Timer};
use j1939::address::SAE_J1939_ADDR_ENGINE_1;
use j1939::interval::SAE_J1939_INTERVAL_65217_VDHR_MS;
use j1939::payloads::vdhr::Vdhr;
use j1939::pgn::SAE_J1939_PGN_65217_VDHR;
use j1939::priority::SAE_J1939_PRIO_65217_VDHR;
use source::{DistanceSource, TelemetryOdometer};
use telemetry::SnapshotSource;

/// Timer id for the VDHR broadcast cadence.
const TIMER_VDHR: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-vdhrd",
    about = "J1939 High Resolution Vehicle Distance (VDHR) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The VDHR emulator component: encodes and transmits whatever its
/// [`DistanceSource`] samples.
struct Vdhrd {
    payload: Vdhr,
    /// Where the odometer value comes from (scripted sim today; swappable).
    source: Box<dyn DistanceSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Vdhrd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_VDHR,
            Duration::from_millis(SAE_J1939_INTERVAL_65217_VDHR_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "VDHR emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65217_VDHR,
            SAE_J1939_INTERVAL_65217_VDHR_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull the physical value from the source, then let the core encode it.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_total_distance_km(s.total_km);

        let bytes = self.payload.to_bytes();
        // A failed transmit is non-fatal: log and retry on the next tick.
        if let Err(e) = socket.send(&bytes, &self.dest_addr).await {
            log::warn!("Send error: {}. Retrying on next tick.", e);
        }

        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = args.common.verbosity();
    init_logging(verbosity);

    let (socket, dest_addr) = setup_broadcast_emitter(
        &args.common,
        "hcan-vdhrd",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_65217_VDHR,
        SAE_J1939_PRIO_65217_VDHR,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!(
        "hcan-vdhrd telemetry source: {}",
        snapshot_source.describe()
    );

    let component = Vdhrd {
        payload: Vdhr::new(),
        source: Box::new(TelemetryOdometer::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-vdhrd", verbosity)).await
}
