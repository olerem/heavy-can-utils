#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `etc2d` - Electronic Transmission Controller 2 (ETC2, PGN 61445) emitter.
//!
//! Unlike `eecd`/`et1d`/`ddd`, this is a **separate Controller Function**: the
//! transmission is its own node with its own NAME and its own address
//! (default SA 0x03, Transmission #1), so it needs its own `hcan-acd` claim - it
//! does not share the engine group. It broadcasts the selected and current gear
//! for the instrument cluster's gear display.
//!
//! Its gears come from the shared [`trans_model::TransModel`] - a *transmission*
//! plant model, distinct from the engine's - through the [`source::GearSource`]
//! seam. Swap in a real transmission ECU or a bridge by providing a different
//! [`source::GearSource`]; the transmit loop and the [`Etc2`] encoder are
//! untouched.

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
use j1939::address::SAE_J1939_ADDR_TRANSMISSION_1;
use j1939::interval::SAE_J1939_INTERVAL_61445_ETC2_MS;
use j1939::payloads::etc2::Etc2;
use j1939::pgn::SAE_J1939_PGN_61445_ETC2;
use j1939::priority::SAE_J1939_PRIO_61445_ETC2;
use source::{GearSource, TelemetryTransmission};
use telemetry::SnapshotSource;

/// Timer id for the ETC2 broadcast cadence.
const TIMER_ETC2: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-etc2d",
    about = "J1939 Electronic Transmission Controller 2 (ETC2) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The ETC2 emulator component: encodes and transmits whatever its
/// [`GearSource`] samples.
struct Etc2d {
    payload: Etc2,
    /// Where the gear values come from (scripted sim today; swappable).
    source: Box<dyn GearSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Etc2d {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_ETC2,
            Duration::from_millis(SAE_J1939_INTERVAL_61445_ETC2_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "ETC2 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_61445_ETC2,
            SAE_J1939_INTERVAL_61445_ETC2_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull the physical values from the source, then let the core encode them.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_selected_gear(s.selected_gear);
        self.payload.set_current_gear(s.current_gear);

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
        "hcan-etc2d",
        SAE_J1939_ADDR_TRANSMISSION_1,
        SAE_J1939_PGN_61445_ETC2,
        SAE_J1939_PRIO_61445_ETC2,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!(
        "hcan-etc2d telemetry source: {}",
        snapshot_source.describe()
    );

    let component = Etc2d {
        payload: Etc2::new(),
        source: Box::new(TelemetryTransmission::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-etc2d", verbosity)).await
}
