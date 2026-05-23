#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! ISO 11783 Automotive Hitch Rear 1 (AHR1) emulator, built on the shared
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
use j1939::interval::ISO_11783_INTERVAL_65093_AHR1_MS;
use j1939::payloads::ahr1::Ahr1;
use j1939::pgn::ISO_11783_PGN_65093_AHR1;
use j1939::priority::ISO_11783_PRIO_65093_AHR1;
use source::{HitchSource, SimHitch};

const TIMER_AHR1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-hitchd",
    about = "ISO 11783 Automotive Hitch Rear 1 (AHR1) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
}

struct Hitchd {
    payload: Ahr1,
    /// Where the hitch values come from (scripted sim today; swappable).
    source: Box<dyn HitchSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Hitchd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_AHR1,
            Duration::from_millis(ISO_11783_INTERVAL_65093_AHR1_MS),
        )]
    }

    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "AHR1 hitch emulator started (PGN {}, {} ms cadence)",
            ISO_11783_PGN_65093_AHR1,
            ISO_11783_INTERVAL_65093_AHR1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        let s = self.source.sample(self.start.elapsed());

        self.payload
            .set_rear_hitch_position(s.rear_hitch_position_pct);
        self.payload
            .set_implement_in_work_indication(s.implement_in_work);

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
        "hcan-hitchd",
        0x00,
        ISO_11783_PGN_65093_AHR1,
        ISO_11783_PRIO_65093_AHR1,
    )
    .await?;

    seed_random();

    let component = Hitchd {
        payload: Ahr1::new(),
        source: Box::new(SimHitch::new()),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-hitchd", verbosity)).await
}
