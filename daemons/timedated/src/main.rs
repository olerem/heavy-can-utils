#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hcan-timedated` - J1939 Time/Date (PGN 65254) request responder.
//!
//! Time/Date is a request/response service, so this daemon does not broadcast on
//! a timer: it answers a Request (PGN 59904) for 65254 with the current system
//! time (from `heavy_can_core::j1939::timedate_from_system_time`), addressed back
//! to the requester. Built on the shared Component responder model
//! (`heavy_can_cli::setup_request_responder` + `heavy_can_daemon::run`), which
//! provides the async loop, systemd readiness/watchdog and graceful shutdown.
//!
//! Per SAE J1939-21 5.12.3 a response is due within 0.20 s with no minimum
//! response time; Time/Date has no maximum-transmission-rate clause, so each
//! request is answered promptly.

use anyhow::{Result, bail};
use async_trait::async_trait;
use clap::Parser;
use heavy_can_cli::{CommonArgs, setup_request_responder};
use heavy_can_core::diag::init_logging;
use heavy_can_core::j1939::timedate_from_system_time;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::J1939Addr;
use heavy_can_daemon::{Component, RunConfig};
use j1939::payloads::request::Request;
use j1939::pgn::{SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_65254_TIME_DATE};
use j1939::priority::SAE_J1939_PRIO_65254_TIME_DATE;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-timedated",
    about = "J1939 Time/Date Server (PGN 65254) request responder",
    long_about = "Answers J1939 Time/Date requests (PGN 65254) with the system time.\n\n\
                  Local address and local name are mutually exclusive and one must be provided.",
    arg_required_else_help = true
)]
struct Args {
    #[command(flatten)]
    common: CommonArgs,
}

/// The Time/Date responder: answers Requests for 65254 with the current system
/// time. Stateless.
struct TimeDated;

#[async_trait]
impl Component for TimeDated {
    // A pure responder: no periodic cadence, only inbound requests.
    fn wants_rx(&self) -> bool {
        true
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "Time/Date responder started (answers requests for PGN {})",
            SAE_J1939_PGN_65254_TIME_DATE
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
        if peer.pgn != SAE_J1939_PGN_59904_REQUEST || !is_time_date_request(&buf[..len]) {
            return Ok(());
        }

        // Answer with the current system time, addressed back to the requester.
        let tdp = timedate_from_system_time();
        let mut dest = *peer;
        dest.pgn = SAE_J1939_PGN_65254_TIME_DATE;
        if let Err(e) = socket.send(&tdp.to_bytes(), &dest).await {
            log::warn!("Time/Date response send error: {}", e);
        }
        Ok(())
    }
}

/// True when `buf` is a Request (SAE J1939-21, PGN 59904) asking for the Time/Date
/// PGN (SAE J1939-71 clause 5.3, PGN 65254) - the only request this server answers.
fn is_time_date_request(buf: &[u8]) -> bool {
    Request::from_bytes(buf).is_some_and(|r| r.get_requested_pgn() == SAE_J1939_PGN_65254_TIME_DATE)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = args.common.verbosity();
    init_logging(verbosity);

    // A time server's address is deployment-specific; require an explicit
    // identity rather than defaulting to a controller-function address.
    if args.common.local_address.is_none() && args.common.local_name.is_none() {
        bail!("hcan-timedated requires --local-address or --local-name");
    }

    let socket = setup_request_responder(
        &args.common,
        "hcan-timedated",
        // Unused: an identity is required above, so the default is never applied.
        0x00,
        SAE_J1939_PRIO_65254_TIME_DATE,
    )
    .await?;

    heavy_can_daemon::run(
        TimeDated,
        socket,
        RunConfig::new("hcan-timedated", verbosity),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3-byte Request payload (J1939-21) asking for `pgn`, little-endian.
    fn request_for(pgn: u32) -> [u8; 3] {
        [(pgn & 0xFF) as u8, (pgn >> 8) as u8, (pgn >> 16) as u8]
    }

    #[test]
    fn matches_a_request_for_time_date() {
        assert!(is_time_date_request(&request_for(
            SAE_J1939_PGN_65254_TIME_DATE
        )));
    }

    #[test]
    fn ignores_requests_for_other_pgns() {
        assert!(!is_time_date_request(&request_for(0x00_1234)));
        assert!(!is_time_date_request(&request_for(
            SAE_J1939_PGN_59904_REQUEST
        )));
    }

    #[test]
    fn ignores_short_or_empty_requests() {
        assert!(!is_time_date_request(&[]));
        assert!(!is_time_date_request(&[0xE6, 0xFE]));
    }
}
