#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! J1939 Power Take-Off (PTO) emulator, built on the shared
//! [`heavy_can_daemon`] skeleton.

mod source;

use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, setup_broadcast_emitter};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_core::sys::seed_random;
use heavy_can_daemon::{Component, RunConfig, Timer};
use j1939::interval::ISO_11783_INTERVAL_65091_REAR_PTO_MS;
use j1939::payloads::pto::Pto;
use j1939::pgn::ISO_11783_PGN_65091_REAR_PTO;
use j1939::priority::ISO_11783_PRIO_65091_REAR_PTO;
use source::{PtoSource, SimPto};

const TIMER_PTO: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-ptod",
    about = "J1939 Power Take-Off (PTO) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
}

struct Ptod {
    payload: Pto,
    /// Where the PTO values come from (scripted sim today; swappable).
    source: Box<dyn PtoSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Ptod {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_PTO,
            Duration::from_millis(ISO_11783_INTERVAL_65091_REAR_PTO_MS),
        )]
    }

    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "PTO emulator started (PGN {}, {} ms cadence)",
            ISO_11783_PGN_65091_REAR_PTO,
            ISO_11783_INTERVAL_65091_REAR_PTO_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        let s = self.source.sample(self.start.elapsed());

        // The mode selector reads the same whether or not the shaft is engaged,
        // so report it on every frame (A.20.10 / A.20.12).
        self.payload.set_rear_pto_mode(s.mode);
        self.payload.set_rear_pto_economy_mode(s.economy_mode);
        self.payload
            .set_rear_pto_engagement_status(s.engagement_status);
        self.payload
            .set_rear_pto_output_shaft_speed(s.output_shaft_speed_rpm);

        let bytes = self.payload.to_bytes();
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
        "hcan-ptod",
        0x00,
        ISO_11783_PGN_65091_REAR_PTO,
        ISO_11783_PRIO_65091_REAR_PTO,
    )
    .await?;

    seed_random();

    let component = Ptod {
        payload: Pto::new(),
        source: Box::new(SimPto::new()),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-ptod", verbosity)).await
}
