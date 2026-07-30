#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Reference template for a `heavy-can-utils` daemon built on the shared
//! [`heavy_can_daemon`] skeleton.
//!
//! `eecd` is currently a one-way EEC1 emitter, but it is structured as a
//! [`Component`]: its state lives in the [`Eecd`] struct, transmission happens
//! in [`Component::on_tick`], and the control loop, signal handling and async
//! CAN I/O are provided by [`heavy_can_daemon::run`]. To grow it into a full
//! engine-controller component (responding to PGN requests, participating in
//! diagnostics, accepting local IPC), implement [`Component::on_rx`] and add
//! more [`Timer`]s - the loop itself does not change.
//!
//! *Where* the emitted values come from is factored out behind the
//! [`source::EngineSource`] seam: `on_tick` samples physical quantities and the
//! [`Eec1`] core encodes them. Today the source is a scripted
//! [`source::SimEngine`]; promoting `eecd` to a real ECU, or bridging it to a
//! game or another bus, means swapping in a different [`source::EngineSource`]
//! - the transmit loop and the encoder are untouched.

mod source;

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, TelemetryArgs, setup_broadcast_emitter};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_core::sys::seed_random;
use heavy_can_daemon::{Component, RunConfig, Timer};
use j1939::address::SAE_J1939_ADDR_ENGINE_1;
use j1939::interval::SAE_J1939_INTERVAL_61444_EEC1_MS;
use j1939::payloads::eec1::Eec1;
use j1939::pgn::SAE_J1939_PGN_61444_EEC1;
use j1939::priority::SAE_J1939_PRIO_61444_EEC1;
use source::{EngineSource, TelemetryEngine};
use telemetry::SnapshotSource;

/// Timer id for the EEC1 broadcast cadence.
const TIMER_EEC1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-eecd",
    about = "J1939 Electronic Engine Controller 1 (EEC1) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
    #[command(flatten)]
    telemetry: TelemetryArgs,
}

/// The EEC1 emulator component: encodes and transmits whatever its
/// [`EngineSource`] samples.
struct Eecd {
    payload: Eec1,
    /// Where the engine values come from (scripted sim today; swappable).
    source: Box<dyn EngineSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Eecd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_EEC1,
            Duration::from_millis(SAE_J1939_INTERVAL_61444_EEC1_MS),
        )]
    }

    // Pure emitter for now: no inbound frames are processed. Set this to
    // `true` (the default) and implement `on_rx` to react to requests.
    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "EEC1 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_61444_EEC1,
            SAE_J1939_INTERVAL_61444_EEC1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        // Pull physical values from the source, then let the core encode them.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_engine_starter_mode(s.starter_mode);
        self.payload.set_engine_speed_rpm(s.rpm);
        self.payload.set_actual_engine_torque(s.torque_pct);

        let bytes = self.payload.to_bytes();
        // A failed transmit is non-fatal: log and retry on the next tick.
        // (The per-frame TX trace is emitted by the socket layer.)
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
        "hcan-eecd",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_61444_EEC1,
        SAE_J1939_PRIO_61444_EEC1,
    )
    .await?;

    seed_random();

    let snapshot_source = SnapshotSource::from_cli(
        &args.telemetry.source,
        &args.telemetry.instance,
        args.telemetry.snapshot_path.as_deref(),
    )?;
    log::info!("hcan-eecd telemetry source: {}", snapshot_source.describe());

    let component = Eecd {
        payload: Eec1::new(),
        source: Box::new(TelemetryEngine::new(snapshot_source)),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-eecd", verbosity)).await
}
