#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hoursd` - Engine Hours (HOURS, PGN 65253) request responder.
//!
//! Engine Hours is defined "On request" (SAE J1939-71), so `hoursd` does not
//! broadcast on a timer: it answers a Request (PGN 59904) for 65253 with the
//! current total hours of operation (SPN 247). The value comes from the shared
//! [`engine_model::EngineModel`] on the scenario's engine clock through the
//! [`source::HoursSource`] seam, so it accumulates with *engine-running* time.
//! Swap in a real ECU or a bridge by providing a different [`source::HoursSource`];
//! the request handling and the [`Hours`] encoder are untouched.
//!
//! Per SAE J1939-21 5.12.3 a response is due within 0.20 s with no minimum
//! response time, so each request is answered promptly. Engine Hours has no
//! maximum-transmission-rate clause, so no response rate limit applies.

mod source;

use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, setup_request_responder};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_daemon::{Component, RunConfig};
use j1939::address::SAE_J1939_ADDR_ENGINE_1;
use j1939::payloads::hours::Hours;
use j1939::payloads::request::Request;
use j1939::pgn::{SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_65253_HOURS};
use j1939::priority::SAE_J1939_PRIO_65253_HOURS;
use source::{HoursSource, SimEngineHours};

#[derive(Parser, Debug)]
#[command(
    name = "hcan-hoursd",
    about = "J1939 Engine Hours (HOURS) request responder",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
}

/// The HOURS responder: answers Requests for 65253 with whatever its
/// [`HoursSource`] samples.
struct Hoursd {
    payload: Hours,
    source: Box<dyn HoursSource>,
    start: tokio::time::Instant,
}

#[async_trait]
impl Component for Hoursd {
    // A pure responder: no periodic cadence, only inbound requests.
    fn wants_rx(&self) -> bool {
        true
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "HOURS responder started (answers requests for PGN {})",
            SAE_J1939_PGN_65253_HOURS
        );
        Ok(())
    }

    async fn on_rx(
        &mut self,
        peer: &J1939Addr,
        buf: &[u8],
        len: usize,
        socket: &AsyncJ1939Socket,
    ) -> Result<()> {
        if peer.pgn != SAE_J1939_PGN_59904_REQUEST {
            return Ok(());
        }
        let Some(request) = Request::from_bytes(&buf[..len]) else {
            return Ok(());
        };
        if request.get_requested_pgn() != SAE_J1939_PGN_65253_HOURS {
            return Ok(());
        }

        // Answer with the current hours, addressed back to the requester.
        let s = self.source.sample(self.start.elapsed());
        self.payload.set_engine_hours(s.engine_hours);

        let mut dest = *peer;
        dest.pgn = SAE_J1939_PGN_65253_HOURS;
        if let Err(e) = socket.send(&self.payload.to_bytes(), &dest).await {
            log::warn!("HOURS response send error: {}", e);
        }
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = args.common.verbosity();
    init_logging(verbosity);

    let socket = setup_request_responder(
        &args.common,
        "hcan-hoursd",
        SAE_J1939_ADDR_ENGINE_1,
        SAE_J1939_PRIO_65253_HOURS,
    )
    .await?;

    let component = Hoursd {
        payload: Hours::new(),
        source: Box::new(SimEngineHours::new()),
        start: tokio::time::Instant::now(),
    };

    heavy_can_daemon::run(component, socket, RunConfig::new("hcan-hoursd", verbosity)).await
}
