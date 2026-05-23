// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use anyhow::{Context, Result};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, interface_name_to_index,
};
use j1939::address::Identity;

/// Source-NAT plugin: forward J1939 frames received on `rx_if` out of `tx_if`,
/// rewriting the source to the gateway's NAME/address and broadcasting.
///
/// Runs as a single async loop (no `spawn_blocking` thread): RX and TX both
/// yield to the reactor via [`AsyncJ1939Socket`]. The returned future is the
/// worker body and only resolves on a fatal error.
pub async fn run_generic_snat(
    rx_if: &str,
    tx_if: &str,
    identity: Identity,
    listen_pgns: Option<Vec<u32>>,
) -> Result<()> {
    let rx_ifindex = interface_name_to_index(rx_if)?;
    let tx_ifindex = interface_name_to_index(tx_if)?;

    let rx_raw = J1939Socket::new_nonblocking().context("Failed to create rx socket")?;
    rx_raw
        .set_promisc(true)
        .context("Failed to set promisc mode on rx socket")?;

    let rx_bind_addr = J1939Addr::new(rx_ifindex, J1939_NO_PGN)
        .with_name(J1939_NO_NAME)
        .with_address(J1939_NO_ADDR);
    rx_raw
        .bind(&rx_bind_addr)
        .context("Failed to bind rx socket")?;

    if let Some(pgns) = listen_pgns {
        let mut filters = Vec::with_capacity(pgns.len());
        for p in pgns {
            filters.push(libc::j1939_filter {
                name: 0,
                name_mask: 0,
                pgn: p,
                pgn_mask: 0x3FFFF,
                addr: 0,
                addr_mask: 0,
            });
        }
        if !filters.is_empty() {
            rx_raw
                .set_filter(&filters)
                .context("Failed to set SO_J1939_FILTER on rx socket")?;
        }
    }

    let tx_raw = J1939Socket::new_nonblocking().context("Failed to create tx socket")?;
    tx_raw
        .set_broadcast(true)
        .context("Failed to set broadcast on tx socket")?;
    // Bind by identity (NAME -> dynamic, kernel-resolved address; or a fixed
    // source address). Never bind a specific address for an unclaimed NAME.
    let tx_bind_addr = match identity {
        Identity::Name(name) => J1939Addr::new(tx_ifindex, J1939_NO_PGN).with_name(name),
        Identity::Address(addr) => J1939Addr::new(tx_ifindex, J1939_NO_PGN).with_address(addr),
    };
    tx_raw
        .bind(&tx_bind_addr)
        .context("Failed to bind tx socket")?;

    let rx_sock = AsyncJ1939Socket::new(format!("snat-rx:{rx_if}"), rx_raw)
        .context("Failed to register rx socket with reactor")?;
    let tx_sock = AsyncJ1939Socket::new(format!("snat-tx:{tx_if}"), tx_raw)
        .context("Failed to register tx socket with reactor")?;

    log::info!("generic_snat: forwarding {rx_if} -> {tx_if} (SA rewrite)");

    let mut buf = [0u8; 1785]; // Support up to ETP (1785 bytes).
    loop {
        let (n, addr) = rx_sock.recv(&mut buf).await.context("snat rx failed")?;
        let dest_addr = J1939Addr::new(tx_ifindex, addr.pgn)
            .with_address(J1939_NO_ADDR) // global / broadcast destination
            .with_name(J1939_NO_NAME);

        if let Err(e) = tx_sock.send(&buf[..n], &dest_addr).await {
            log::warn!("TX SNAT error (PGN {}): {}", addr.pgn, e);
        } else {
            log::trace!("TX SNAT (PGN {}): {} bytes forwarded", addr.pgn, n);
        }
    }
}
