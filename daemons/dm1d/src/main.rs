#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! J1939 Active Diagnostic Trouble Code (DM1) emulator, built on the shared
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
use heavy_can_daemon::{Component, RunConfig, Timer};
use j1939::address::SAE_J1939_ADDR_ENGINE_1;
use j1939::interval::SAE_J1939_INTERVAL_65226_DM1_MS;
use j1939::payloads::dm1::Dm1;
use j1939::pgn::SAE_J1939_PGN_65226_DM1;
use j1939::priority::SAE_J1939_PRIO_65226_DM1;
use j1939::spn::{SAE_J1939_SPN_LAMP_FLASH_FAST, SAE_J1939_SPN_STATE_ON};
use source::{DiagSource, SimDiag};

const TIMER_DM1: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-dm1d",
    about = "J1939 Active Diagnostic Trouble Code (DM1) emulator",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
}

struct Dm1d {
    /// Where the diagnostic state comes from (scripted sim today; swappable).
    source: Box<dyn DiagSource>,
    dest_addr: J1939Addr,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Dm1d {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(
            TIMER_DM1,
            Duration::from_millis(SAE_J1939_INTERVAL_65226_DM1_MS),
        )]
    }

    fn wants_rx(&self) -> bool {
        false
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "DM1 emulator started (PGN {}, {} ms cadence)",
            SAE_J1939_PGN_65226_DM1,
            SAE_J1939_INTERVAL_65226_DM1_MS
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, socket: &AsyncJ1939Socket) -> Result<()> {
        let s = self.source.sample(self.start.elapsed());

        let mut payload = Dm1::new();
        payload.set_all_lamps_off();
        if s.mil_on {
            payload.set_mil_status(SAE_J1939_SPN_STATE_ON);
        }
        if s.mil_flash_fast {
            // The flash field uses lamp-flash semantics (FAST = 0b01 = 2 Hz),
            // not lamp-status semantics; a `*_STATE_*` value here would mean
            // "reserved / do not flash".
            payload.set_mil_flash(SAE_J1939_SPN_LAMP_FLASH_FAST);
        }
        payload.dtcs = s.dtcs;

        let bytes = payload.to_bytes();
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
        "hcan-dm1d",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PGN_65226_DM1,
        SAE_J1939_PRIO_65226_DM1,
    )
    .await?;

    let component = Dm1d {
        source: Box::new(SimDiag::new()),
        dest_addr,
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-dm1d", verbosity)).await
}
