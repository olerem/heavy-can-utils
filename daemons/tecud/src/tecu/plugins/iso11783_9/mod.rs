// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

/*
 * Why the gateway maintains aggregated tractor state.
 *
 * An ISO 11783-9 TECU must autonomously answer Tractor Facilities requests
 * (PGN 65033) and manage ISOBUS-specific fail-safe states. That needs an
 * active, aggregated model of the tractor (`TractorState`) that the gateway
 * re-derives the ISOBUS frames from; a Source-NAT proxy that just forwards
 * `vcan-pt` frames to `vcan-iso` cannot answer those requests or hold
 * fail-safe state.
 *
 * The RX loop (reading the internal bus) is decoupled from the TX loop
 * (cyclically broadcasting to the ISOBUS) for timing isolation.
 *
 * Module layout (split by concern so no one file owns the whole gateway):
 *   - aggregate:  powertrain frames -> TractorState (pure state folding)
 *   - facilities: the PROVIDED table -> 65033 declaration + request classify
 *   - broadcast:  TractorState -> the cyclic ISOBUS frame set (pure, no IO)
 *   - io:         the sockets, inbound-request dispatch, and all transmits
 *   - mod (here): the daemon entry point and the single-threaded select! loop
 *
 * The inbound-command path (Class 3: ISOBUS command -> validate -> emit on the
 * PT bus) is the mirror of `aggregate`/`broadcast` and will land as a `command`
 * module; see docs/tecu-class-roadmap.md for the command-sink seam.
 */

mod aggregate;
mod broadcast;
mod facilities;
mod io;

use anyhow::{Context, Result};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{J1939Addr, interface_name_to_index};
use j1939::address::Identity;

use crate::tecu::state::TractorState;

pub async fn run_tecu_plugin(
    pt_if: &str,
    iso_if: &str,
    identity: Identity,
    listen_pgns: Option<Vec<u32>>,
    tractor_class: u8,
    language_code: [u8; 2],
    max_power_time_min: u8,
) -> Result<()> {
    let pt_ifindex = interface_name_to_index(pt_if)?;
    let iso_ifindex = interface_name_to_index(iso_if)?;

    let pt_sock = AsyncJ1939Socket::new(
        format!("tecu-pt:{pt_if}"),
        io::init_pt_sock(pt_ifindex, listen_pgns)?,
    )
    .context("Failed to register PT socket with reactor")?;
    let iso_sock = AsyncJ1939Socket::new(
        format!("tecu-iso:{iso_if}"),
        io::init_iso_sock(iso_ifindex, identity)?,
    )
    .context("Failed to register ISO socket with reactor")?;

    // Tier-2: observe per-transfer delivery status on the ISO socket, which
    // does the consequential transmits (addressed Tractor Facilities responses
    // and the multi-PGN broadcasts). The PT socket stays Tier-0 (RX-only
    // aggregator, no consequential TX).
    iso_sock
        .get_ref()
        .set_errqueue(true)
        .context("Failed to enable error queue on ISO socket")?;

    log::info!(
        "iso11783_9 TECU: aggregating {pt_if} -> broadcasting on {iso_if} (transfer status enabled)"
    );

    // Single-threaded ownership of the aggregated tractor model: the RX, ISO-RX
    // and TX-cadence arms are serviced from one select! loop, so no lock is
    // needed (the previous Arc<RwLock<TractorState>> was only required because
    // RX and TX ran on separate threads).
    let mut state = TractorState {
        language: broadcast::build_language(language_code),
        max_power_time_min,
        ..Default::default()
    };

    let mut pt_buf = [0u8; 128];
    let mut iso_buf = [0u8; 128];

    // Per-PGN last-transmit times, shared by the cyclic broadcast and the request
    // responder so no PGN exceeds its transmission rate under a request flood.
    let mut sent = io::SentTimes::default();

    let mut tx_interval =
        tokio::time::interval(std::time::Duration::from_millis(io::BROADCAST_INTERVAL_MS));
    tx_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        // `biased` so the 100 ms broadcast cadence and the (rare) ISOBUS
        // request handling are checked before the high-rate powertrain RX
        // stream, which is almost always ready and would otherwise starve them.
        tokio::select! {
            biased;

            // 100 ms broadcast cadence of the aggregated state to the ISOBUS.
            _ = tx_interval.tick() => {
                io::broadcast_tractor_state(&state, &iso_sock, iso_ifindex, &mut sent).await;
            }

            // ISOBUS -> answer requests, and honour Maintain Power requests.
            res = iso_sock.recv(&mut iso_buf) => {
                on_iso_rx(res, &iso_buf, &iso_sock, iso_ifindex, iso_if, &mut state, tractor_class, &mut sent).await;
            }

            // ISOBUS transfer-status (TX ack/abort) from the error queue.
            ev = iso_sock.recv_transfer_event() => {
                match ev {
                    Ok(event) => io::handle_iso_transfer_event(iso_if, event),
                    Err(e) => log::warn!("errqueue error on {iso_if}: {e}"),
                }
            }

            // Internal powertrain bus -> update aggregated state.
            res = pt_sock.recv(&mut pt_buf) => {
                on_pt_rx(res, &pt_buf, &mut state, pt_if);
            }
        }
    }
}

/// Handle an ISOBUS recv result: dispatch the frame or log the RX error.
#[allow(clippy::too_many_arguments)]
async fn on_iso_rx(
    res: std::io::Result<(usize, J1939Addr)>,
    buf: &[u8],
    iso_sock: &AsyncJ1939Socket,
    iso_ifindex: u32,
    iso_if: &str,
    state: &mut TractorState,
    class: u8,
    sent: &mut io::SentTimes,
) {
    match res {
        Ok((n, addr)) => {
            io::dispatch_iso_bus_frame(&addr, buf, n, iso_sock, iso_ifindex, state, class, sent)
                .await
        }
        Err(e) => log::warn!("RX error on {iso_if}: {e}"),
    }
}

/// Handle a powertrain-bus recv result: fold the frame into the aggregated
/// state or log the RX error.
fn on_pt_rx(
    res: std::io::Result<(usize, J1939Addr)>,
    buf: &[u8],
    state: &mut TractorState,
    pt_if: &str,
) {
    match res {
        Ok((n, addr)) => aggregate::dispatch_pt_bus_frame(&addr, buf, n, state),
        Err(e) => log::warn!("RX error on {pt_if}: {e}"),
    }
}
