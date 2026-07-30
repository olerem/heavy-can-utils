#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `et1d` - Engine Temperature 1 (ET1, PGN 65262) emitter.
//!
//! A sibling of `eecd` in the **engine Controller Function**: it shares the
//! engine NAME (bind with `--local-name`, or the default SA 0x00) so the group's
//! `hcan-acd` claims one address for both, and it broadcasts coolant temperature
//! for the instrument cluster's temperature gauge.
//!
//! Its values come from the shared [`engine_model::EngineModel`] - the same
//! model `eecd` reads for rpm - through the [`source::TempSource`] seam, so the
//! coolant it sends is coherent with the engine speed `eecd` sends. Swap in a
//! real sensor or a bridge by providing a different [`source::TempSource`]; the
//! transmit loop and the [`Et1`] encoder are untouched.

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
use j1939::interval::SAE_J1939_INTERVAL_65262_ET1_MS;
use j1939::payloads::et1::Et1;
use j1939::pgn::SAE_J1939_PGN_65262_ET1;
use j1939::priority::SAE_J1939_PRIO_65262_ET1;
use source::{TelemetryEngineTemp, TempSource};
use telemetry::SnapshotSource;

/// Timer id for the ET1 broadcast cadence.
const TIMER_ET1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-et1d",
    about = "J1939 Engine Temperature 1 (ET1) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The ET1 emulator component: encodes and transmits whatever its
/// [`TempSource`] samples.
struct Et1d {
    payload: Et1,
    /// Where the coolant value comes from (scripted sim today; swappable).
    source: Box<dyn TempSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Et1d {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_ET1,
            Duration::from_millis(SAE_J1939_INTERVAL_65262_ET1_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "ET1 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65262_ET1,
            SAE_J1939_INTERVAL_65262_ET1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull the physical value from the source, then let the core encode it.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_coolant_temp_c(s.coolant_c);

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
        "hcan-et1d",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_65262_ET1,
        SAE_J1939_PRIO_65262_ET1,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!("hcan-et1d telemetry source: {}", snapshot_source.describe());

    let component = Et1d {
        payload: Et1::new(),
        source: Box::new(TelemetryEngineTemp::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-et1d", verbosity)).await
}
