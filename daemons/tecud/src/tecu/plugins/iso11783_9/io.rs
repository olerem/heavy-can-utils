// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! The socket layer: build the powertrain (RX aggregator) and ISOBUS sockets,
//! dispatch inbound ISOBUS frames (requests to answer, Maintain Power to honour),
//! and transmit - the cyclic broadcast and addressed request responses. This is
//! the only module that does IO; the decisions it acts on come from the pure
//! [`super::facilities`] / [`super::broadcast`] / [`super::aggregate`] helpers.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, J1939TransferEvent,
};
use iso11783::interval::ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS;
use iso11783::pgn::{
    ISO_11783_PGN_65033_TRACTOR_FACILITIES, ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
    ISO_11783_PGN_65056_AUX_VALVE0_MEASURED, ISO_11783_PGN_65089_LIGHTING_CMD,
    ISO_11783_PGN_65095_MAINTAIN_POWER, ISO_11783_PGN_65096_WBSD, ISO_11783_PGN_65097_GBSD,
};
use iso11783::priority::ISO_11783_PRIO_65033_TRACTOR_FACILITIES;
use j1939::address::Identity;
use j1939::interval::{
    ISO_11783_INTERVAL_65091_REAR_PTO_MS, ISO_11783_INTERVAL_65093_AHR1_MS,
    SAE_J1939_INTERVAL_61444_EEC1_MS,
};
use j1939::payloads::ack::Acknowledgment;
use j1939::payloads::request::Request;
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_59392_ACK,
    SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_61444_EEC1, SAE_J1939_PGN_65265_CCVS1,
};
use j1939::priority::SAE_J1939_PRIO_59392_ACK;

use super::aggregate::apply_maintain_power;
use super::broadcast::{build_broadcast_frames, now_time_date};
use super::facilities::{RequestOutcome, classify_request, declare_facilities};
use crate::tecu::state::TractorState;

/// The TECU cyclic broadcast cadence, also the default minimum interval used to
/// keep any PGN from being answered on request faster than it is broadcast.
pub(super) const BROADCAST_INTERVAL_MS: u64 = 100;

/// Per-PGN last-transmit times, shared by the cyclic broadcast and the request
/// responder so no PGN is put on the ISOBUS faster than its transmission rate.
///
/// SAE J1939-21 5.12.3 permits any response latency (no minimum), but a PGN with
/// a maximum transmission rate (e.g. LightingCommand, ISO 11783-7 B.18, at 10
/// messages/s) must not be exceeded, and a flood of requests must not amplify the
/// bus. Since the TECU already broadcasts these PGNs cyclically, a request for a
/// recently-sent PGN is satisfied by that broadcast and the extra response is
/// suppressed.
#[derive(Default)]
pub(super) struct SentTimes(HashMap<u32, Instant>);

impl SentTimes {
    /// Record that `pgn` was just put on the ISOBUS.
    fn record(&mut self, pgn: u32) {
        self.0.insert(pgn, Instant::now());
    }

    /// True if `pgn` was sent within its minimum interval, so sending it again now
    /// would exceed the message's transmission rate.
    fn too_soon(&self, pgn: u32) -> bool {
        self.0
            .get(&pgn)
            .is_some_and(|t| t.elapsed() < Duration::from_millis(min_interval_ms(pgn)))
    }
}

/// Minimum interval (ms) between transmissions of `pgn`: the message's standard
/// cadence where one is defined, otherwise the broadcast cadence so nothing is
/// answered faster than it is already broadcast.
fn min_interval_ms(pgn: u32) -> u64 {
    match pgn {
        SAE_J1939_PGN_61444_EEC1 => SAE_J1939_INTERVAL_61444_EEC1_MS,
        ISO_11783_PGN_65093_AHR1 => ISO_11783_INTERVAL_65093_AHR1_MS,
        ISO_11783_PGN_65091_REAR_PTO => ISO_11783_INTERVAL_65091_REAR_PTO_MS,
        ISO_11783_PGN_65089_LIGHTING_CMD => ISO_11783_INTERVAL_65089_LIGHTING_CMD_MS,
        _ => BROADCAST_INTERVAL_MS,
    }
}

pub(super) fn init_pt_sock(pt_ifindex: u32, listen_pgns: Option<Vec<u32>>) -> Result<J1939Socket> {
    let pt_sock = J1939Socket::new_nonblocking().context("Failed to create rx socket")?;
    pt_sock
        .set_promisc(true)
        .context("Failed to set promisc mode on rx socket")?;

    let pt_bind_addr = J1939Addr::new(pt_ifindex, J1939_NO_PGN)
        .with_name(J1939_NO_NAME)
        .with_address(J1939_NO_ADDR);
    pt_sock
        .bind(&pt_bind_addr)
        .context("Failed to bind rx socket")?;

    let pt_pgns = listen_pgns.unwrap_or_else(|| {
        vec![
            SAE_J1939_PGN_61444_EEC1,
            SAE_J1939_PGN_65265_CCVS1,
            ISO_11783_PGN_65091_REAR_PTO,
            ISO_11783_PGN_65093_AHR1,
            ISO_11783_PGN_65096_WBSD,
            ISO_11783_PGN_65097_GBSD,
            ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
            ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
            ISO_11783_PGN_65089_LIGHTING_CMD,
        ]
    });

    let mut pt_filters = Vec::with_capacity(pt_pgns.len());
    for p in pt_pgns {
        pt_filters.push(libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: p,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        });
    }
    pt_sock
        .set_filter(&pt_filters)
        .context("Failed to set SO_J1939_FILTER on rx socket")?;

    Ok(pt_sock)
}

pub(super) fn init_iso_sock(iso_ifindex: u32, identity: Identity) -> Result<J1939Socket> {
    let iso_sock = J1939Socket::new_nonblocking().context("Failed to create ISO socket")?;
    iso_sock
        .set_promisc(true)
        .context("Failed to set promisc mode on ISO socket")?;
    iso_sock
        .set_broadcast(true)
        .context("Failed to set broadcast on ISO socket")?;

    // Receive REQUESTs (to answer) and Maintain Power (65095) requests from
    // implements (to honour); never our own broadcast frames.
    let iso_filters = [
        libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: SAE_J1939_PGN_59904_REQUEST,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        },
        libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: ISO_11783_PGN_65095_MAINTAIN_POWER,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        },
    ];
    iso_sock
        .set_filter(&iso_filters)
        .context("Failed to set SO_J1939_FILTER on ISO socket")?;

    // Bind by identity: a NAME (dynamic - the kernel supplies the address that
    // hcan-acd claimed) OR a fixed source address. Never both: binding a
    // specific address for a NAME this daemon has not claimed is incorrect.
    let iso_bind_addr = match identity {
        Identity::Name(name) => J1939Addr::new(iso_ifindex, J1939_NO_PGN).with_name(name),
        Identity::Address(addr) => J1939Addr::new(iso_ifindex, J1939_NO_PGN).with_address(addr),
    };
    iso_sock
        .bind(&iso_bind_addr)
        .context("Failed to bind ISO socket")?;

    Ok(iso_sock)
}

/// Route an inbound ISOBUS frame: answer Requests, honour Maintain Power. The
/// socket filter should keep anything else off the bus; an unexpected PGN is
/// logged rather than acted on.
#[allow(clippy::too_many_arguments)]
pub(super) async fn dispatch_iso_bus_frame(
    addr: &J1939Addr,
    buf: &[u8],
    n: usize,
    iso_sock: &AsyncJ1939Socket,
    iso_ifindex: u32,
    state: &mut TractorState,
    class: u8,
    sent: &mut SentTimes,
) {
    log::trace!(
        "RX ISO Bus: PGN {} len {} SA=0x{:02X} data: {:02X?}",
        addr.pgn,
        n,
        addr.addr,
        &buf[..n]
    );
    match addr.pgn {
        SAE_J1939_PGN_59904_REQUEST if n >= 3 => {
            let Some(request) = Request::from_bytes(&buf[..n]) else {
                log::debug!(
                    "RX ISO Bus: REQUEST from SA=0x{:02X} failed to parse",
                    addr.addr
                );
                return;
            };
            let requested_pgn = request.get_requested_pgn();
            log::debug!(
                "RX ISO Bus: REQUEST PGN {} from SA=0x{:02X}",
                requested_pgn,
                addr.addr
            );
            respond_to_request(
                requested_pgn,
                addr.addr,
                state,
                class,
                iso_sock,
                iso_ifindex,
                sent,
            )
            .await;
        }
        // C1-2: an implement asks the tractor to keep power alive after key-off.
        ISO_11783_PGN_65095_MAINTAIN_POWER if n >= 8 => {
            apply_maintain_power(&buf[..n], addr, state);
        }
        _ => {
            log::warn!(
                "RX ISO Bus: Unexpected PGN {} from SA=0x{:02X} (filter should block this)",
                addr.pgn,
                addr.addr
            );
        }
    }
}

/// Answer a Request per [`classify_request`]: the facilities declaration, the
/// current value of a provided PGN, or a NACK for anything the TECU does not
/// provide.
async fn respond_to_request(
    requested_pgn: u32,
    requester: u8,
    state: &TractorState,
    class: u8,
    iso_sock: &AsyncJ1939Socket,
    iso_ifindex: u32,
    sent: &mut SentTimes,
) {
    match classify_request(requested_pgn) {
        RequestOutcome::Facilities => {
            if sent.too_soon(ISO_11783_PGN_65033_TRACTOR_FACILITIES) {
                log::debug!("rate-limited: TractorFacilities sent within its interval");
                return;
            }
            let dest = J1939Addr::new(iso_ifindex, ISO_11783_PGN_65033_TRACTOR_FACILITIES)
                .with_address(requester)
                .with_name(J1939_NO_NAME);
            let _ = iso_sock
                .get_ref()
                .set_priority(ISO_11783_PRIO_65033_TRACTOR_FACILITIES);
            if let Err(e) = iso_sock
                .send(&declare_facilities(class).to_bytes(), &dest)
                .await
            {
                log::warn!("TX TractorFacilities error: {}", e);
            }
            sent.record(ISO_11783_PGN_65033_TRACTOR_FACILITIES);
        }
        RequestOutcome::Data(pgn) => {
            // Suppress if this PGN was already put on the ISOBUS within its
            // interval: the cyclic broadcast covers it, and an extra response
            // would exceed the message's transmission rate.
            if sent.too_soon(pgn) {
                log::debug!("rate-limited: PGN {} recently broadcast/answered", pgn);
                return;
            }
            // Answer with the current aggregated value, sent to the global
            // address like the cyclic broadcast so every listener benefits.
            let Some((_, prio, bytes)) = build_broadcast_frames(state, now_time_date())
                .into_iter()
                .find(|(p, _, _)| *p == pgn)
            else {
                return;
            };
            let dest = J1939Addr::new(iso_ifindex, pgn)
                .with_address(J1939_NO_ADDR)
                .with_name(J1939_NO_NAME);
            let _ = iso_sock.get_ref().set_priority(prio);
            if let Err(e) = iso_sock.send(&bytes, &dest).await {
                log::warn!("TX request-response PGN {} error: {}", pgn, e);
            }
            sent.record(pgn);
        }
        RequestOutcome::Nack => {
            log::debug!(
                "RX ISO Bus: NACK unprovided PGN {} to SA=0x{:02X}",
                requested_pgn,
                requester
            );
            let ack = Acknowledgment::nack(requester, requested_pgn);
            let dest = J1939Addr::new(iso_ifindex, SAE_J1939_PGN_59392_ACK)
                .with_address(J1939_NO_ADDR)
                .with_name(J1939_NO_NAME);
            let _ = iso_sock.get_ref().set_priority(SAE_J1939_PRIO_59392_ACK);
            if let Err(e) = iso_sock.send(&ack.to_bytes(), &dest).await {
                log::warn!("TX NACK error: {}", e);
            }
        }
    }
}

/// Emit the aggregated state as its full broadcast set on the ISOBUS, each PGN at
/// its standard default priority.
pub(super) async fn broadcast_tractor_state(
    local_state: &TractorState,
    iso_sock: &AsyncJ1939Socket,
    iso_ifindex: u32,
    sent: &mut SentTimes,
) {
    for (pgn, priority, bytes) in build_broadcast_frames(local_state, now_time_date()) {
        let addr = J1939Addr::new(iso_ifindex, pgn)
            .with_address(J1939_NO_ADDR)
            .with_name(J1939_NO_NAME);
        log::trace!(
            "TX ISO Bus: PGN {} prio {} data: {:02X?}",
            pgn,
            priority,
            bytes
        );
        // Set the send priority per message (it is a socket option) so each PGN
        // goes out at its own standard priority.
        let _ = iso_sock.get_ref().set_priority(priority);
        let _ = iso_sock.send(&bytes, &addr).await;
        sent.record(pgn);
    }
}

/// React to a transfer-status event from the ISO socket error queue.
///
/// The socket has already folded the event into its `SocketStats` counters
/// (acks/aborts). We log aborts at `warn` (actionable, should be rare) and the
/// high-volume scheduled/ack confirmations at `trace`. An abort on the ISOBUS
/// means a TECU broadcast or a Tractor Facilities response did not complete -
/// the receiver is missing data, so it is worth surfacing.
pub(super) fn handle_iso_transfer_event(iso_if: &str, ev: J1939TransferEvent) {
    match ev {
        J1939TransferEvent::TxAbort { tskey, errno } => {
            log::warn!("ISO TX transfer aborted on {iso_if} (tskey={tskey}, errno={errno})");
        }
        J1939TransferEvent::RxAbort { errno } => {
            log::warn!("ISO RX transfer aborted on {iso_if} (errno={errno})");
        }
        other => {
            log::trace!("ISO transfer event on {iso_if}: {other:?}");
        }
    }
}
