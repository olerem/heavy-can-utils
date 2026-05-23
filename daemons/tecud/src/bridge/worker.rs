// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use anyhow::{Context, Result};
use heavy_can_core::can_raw::CanRawSocket;
use heavy_can_core::j1939_socket::interface_name_to_index;
use tokio::io::unix::AsyncFd;

use crate::bridge::bpf::generate_bpf_filter;

pub async fn run_bridge(src_if: &str, dst_if: &str, pass_pgns: &[u32]) -> Result<()> {
    let src_ifindex = interface_name_to_index(src_if)?;
    let dst_ifindex = interface_name_to_index(dst_if)?;

    let src_sock = CanRawSocket::new().context("Failed to create src socket")?;
    src_sock
        .bind(src_ifindex)
        .context("Failed to bind src socket")?;

    let filter = generate_bpf_filter(pass_pgns);
    src_sock
        .attach_filter(&filter)
        .context("Failed to attach BPF filter")?;

    let dst_sock = CanRawSocket::new().context("Failed to create dst socket")?;
    dst_sock
        .bind(dst_ifindex)
        .context("Failed to bind dst socket")?;

    let src_async = AsyncFd::new(src_sock).context("Failed to create async fd for src")?;
    let dst_async = AsyncFd::new(dst_sock).context("Failed to create async fd for dst")?;

    let src_if_name = src_if.to_string();
    let dst_if_name = dst_if.to_string();
    let mut buf = [0u8; 72]; // size of canfd_frame, sufficient for classical CAN as well

    loop {
        let mut guard = src_async.readable().await?;
        let result = guard.try_io(|inner| inner.get_ref().recv(&mut buf));

        match result {
            Ok(Ok(n)) => {
                let mut write_guard = dst_async.writable().await?;
                let _ = write_guard.try_io(|inner| inner.get_ref().send(&buf[..n]));
                log::trace!(
                    "Bridge forwarded {} bytes from {} to {}",
                    n,
                    src_if_name,
                    dst_if_name
                );
            }
            Ok(Err(e)) => {
                log::warn!("Bridge read error: {}", e);
            }
            Err(_would_block) => continue,
        }
    }
}
