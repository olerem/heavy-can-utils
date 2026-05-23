#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hcan-cluster` - a terminal MAN TGX-style instrument cluster.
//!
//! Binds a J1939 socket, folds the vehicle-bus traffic into a [`ClusterState`]
//! (see the `cluster` crate) and renders it live with ratatui. There is no
//! replay mode: feed it a real bus, or replay a capture onto a vcan with
//! `canplayer` and point this at that interface.

mod ui;

use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use cluster::{CONSUMED_PGNS, ClusterState};
use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use futures::StreamExt;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, interface_name_to_index,
};
use ratatui::DefaultTerminal;

/// Redraw cadence.
const RENDER_INTERVAL: Duration = Duration::from_millis(100);
/// Power-on self-test (gauge sweep + bulb check) duration.
const SELF_TEST: Duration = Duration::from_millis(2500);
/// ETP-sized RX buffer (transport-protocol frames arrive reassembled).
const RX_BUF: usize = 1785;

/// Self-test needle position at `elapsed`: a 0 -> 1 -> 0 sweep over [`SELF_TEST`].
fn self_test_sweep(elapsed: Duration) -> f32 {
    let frac = (elapsed.as_secs_f32() / SELF_TEST.as_secs_f32()).clamp(0.0, 1.0);
    // Triangle: up to full at the half-way point, back down by the end.
    if frac < 0.5 {
        frac * 2.0
    } else {
        (1.0 - frac) * 2.0
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "hcan-cluster",
    about = "Terminal MAN TGX-style J1939 instrument cluster",
    arg_required_else_help = true
)]
struct Args {
    /// CAN interface to listen on (mandatory).
    #[arg(short = 'i', long = "interface", value_name = "interface_name")]
    interface: String,
}

/// Build the promiscuous, PGN-filtered receive socket.
fn open_socket(interface: &str) -> Result<AsyncJ1939Socket> {
    let ifindex = interface_name_to_index(interface).context("Failed to get interface index")?;

    let sock = J1939Socket::new_nonblocking().context("Failed to create J1939 socket")?;
    sock.set_promisc(true)
        .context("Failed to set promiscuous mode")?;

    let filters: Vec<libc::j1939_filter> = CONSUMED_PGNS
        .iter()
        .map(|&pgn| libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        })
        .collect();
    sock.set_filter(&filters)
        .context("Failed to set J1939 filter")?;

    let bind_addr = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(J1939_NO_ADDR)
        .with_name(J1939_NO_NAME);
    sock.bind(&bind_addr).context("Failed to bind socket")?;

    AsyncJ1939Socket::new(interface.to_string(), sock)
        .context("Failed to register socket with reactor")
}

fn is_quit(code: KeyCode, mods: KeyModifiers) -> bool {
    matches!(code, KeyCode::Char('q') | KeyCode::Esc)
        || (code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL))
}

async fn run(terminal: &mut DefaultTerminal, socket: AsyncJ1939Socket) -> Result<()> {
    let mut state = ClusterState::new();
    let mut buf = [0u8; RX_BUF];
    let mut ticker = tokio::time::interval(RENDER_INTERVAL);
    let mut events = EventStream::new();
    let start = tokio::time::Instant::now();

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                // Power-on: sweep every gauge and light every lamp, then go live.
                let elapsed = start.elapsed();
                if elapsed < SELF_TEST {
                    let swept = ui::self_test_state(self_test_sweep(elapsed));
                    terminal.draw(|f| ui::draw(f, &swept, true)).context("draw failed")?;
                } else {
                    // Age out signals whose source has gone silent before drawing.
                    state.expire(elapsed.as_millis() as u64);
                    terminal.draw(|f| ui::draw(f, &state, false)).context("draw failed")?;
                }
            }
            rx = socket.recv(&mut buf) => {
                if let Ok((len, addr)) = rx {
                    state.apply(addr.pgn, addr.addr, &buf[..len], start.elapsed().as_millis() as u64);
                }
            }
            ev = events.next() => {
                match ev {
                    Some(Ok(Event::Key(k))) if is_quit(k.code, k.modifiers) => break,
                    Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let socket = open_socket(&args.interface)?;

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, socket).await;
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_rises_then_falls() {
        assert_eq!(self_test_sweep(Duration::ZERO), 0.0);
        // Peak at the half-way point.
        assert!((self_test_sweep(SELF_TEST / 2) - 1.0).abs() < 0.05);
        // Back down by the end (and clamped past it).
        assert!(self_test_sweep(SELF_TEST) < 0.05);
        assert_eq!(self_test_sweep(SELF_TEST * 2), 0.0);
    }
}
