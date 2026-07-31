#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `ddd` - Dash Display (DD, PGN 65276) emitter.
//!
//! Another sibling of `eecd`/`et1d` in the **engine Controller Function**: it
//! shares the engine NAME (bind with `--local-name`, or the default SA 0x00) so
//! the group's `hcan-acd` claims one address for all three, and it broadcasts
//! the fuel level for the instrument cluster's fuel gauge.
//!
//! Its fuel value comes from the shared [`engine_model::EngineModel`] - the same
//! model `eecd` reads for rpm - through the [`source::FuelSource`] seam, so the
//! fuel only falls while the engine runs. Swap in a real sender or a bridge by
//! providing a different [`source::FuelSource`]; the transmit loop and the
//! [`Dd`] encoder are untouched. (Washer-fluid level, the DD's other cluster
//! field, is not engine physics and is left "not available" here.)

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
use j1939::interval::SAE_J1939_INTERVAL_65276_DD_MS;
use j1939::payloads::dd::Dd;
use j1939::pgn::SAE_J1939_PGN_65276_DD;
use j1939::priority::SAE_J1939_PRIO_65276_DD;
use source::{FuelSource, TelemetryFuel};
use telemetry::SnapshotSource;

/// Timer id for the DD broadcast cadence.
const TIMER_DD: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-ddd",
    about = "J1939 Dash Display (DD) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The DD emulator component: encodes and transmits whatever its
/// [`FuelSource`] samples.
struct Ddd {
    payload: Dd,
    /// Where the fuel value comes from (scripted sim today; swappable).
    source: Box<dyn FuelSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Ddd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_DD,
            Duration::from_millis(SAE_J1939_INTERVAL_65276_DD_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "DD emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65276_DD,
            SAE_J1939_INTERVAL_65276_DD_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull the physical value from the source, then let the core encode it.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_fuel_level_pct(s.fuel_pct);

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
        "hcan-ddd",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_65276_DD,
        SAE_J1939_PRIO_65276_DD,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!("hcan-ddd telemetry source: {}", snapshot_source.describe());

    let component = Ddd {
        payload: Dd::new(),
        source: Box::new(TelemetryFuel::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-ddd", verbosity)).await
}
