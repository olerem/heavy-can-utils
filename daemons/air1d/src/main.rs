#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `air1d` - Air Supply Pressure (AIR1, PGN 65198) emitter.
//!
//! A separate **EBS / brake Controller Function**: its own NAME and address
//! (default SA 0x0B, Brakes - System Controller), with its own `hcan-acd` claim.
//! It broadcasts the pneumatic supply and the two service-brake circuit
//! pressures for the cluster's air-pressure gauges and the tach's supply-pressure
//! LCD.
//!
//! Its pressures come from the shared [`brake_model::BrakeModel`] - a *brake*
//! plant model, distinct from the engine's and transmission's - through the
//! [`source::PressureSource`] seam. Swap in a real EBS or a bridge by providing a
//! different [`source::PressureSource`]; the transmit loop and the [`Air1`]
//! encoder are untouched.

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
use j1939::address::SAE_J1939_ADDR_BRAKES;
use j1939::interval::SAE_J1939_INTERVAL_65198_AIR1_MS;
use j1939::payloads::air1::Air1;
use j1939::pgn::SAE_J1939_PGN_65198_AIR1;
use j1939::priority::SAE_J1939_PRIO_65198_AIR1;
use source::{PressureSource, TelemetryBrakes};
use telemetry::SnapshotSource;

/// Timer id for the AIR1 broadcast cadence.
const TIMER_AIR1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-air1d",
    about = "J1939 Air Supply Pressure (AIR1) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The AIR1 emulator component: encodes and transmits whatever its
/// [`PressureSource`] samples.
struct Air1d {
    payload: Air1,
    /// Where the pressure values come from (scripted sim today; swappable).
    source: Box<dyn PressureSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Air1d {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_AIR1,
            Duration::from_millis(SAE_J1939_INTERVAL_65198_AIR1_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "AIR1 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65198_AIR1,
            SAE_J1939_INTERVAL_65198_AIR1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull the physical values from the source, then let the core encode them.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_pneumatic_supply_bar(s.supply_bar);
        self.payload.set_service_brake_circuit1_bar(s.circuit1_bar);
        self.payload.set_service_brake_circuit2_bar(s.circuit2_bar);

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
        "hcan-air1d",
        SAE_J1939_ADDR_BRAKES,
        SAE_J1939_PGN_65198_AIR1,
        SAE_J1939_PRIO_65198_AIR1,
    )
    .await?;

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!(
        "hcan-air1d telemetry source: {}",
        snapshot_source.describe()
    );

    let component = Air1d {
        payload: Air1::new(),
        source: Box::new(TelemetryBrakes::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-air1d", verbosity)).await
}
