#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! ISO 11783 Power Distribution Module emulator, built on the shared
//! [`heavy_can_daemon`] skeleton.
//!
//! `pdmd` is a *receiving* functional component: it watches WBSD (key switch)
//! and LightingCommand traffic and drives two virtual power relays. It is a
//! small watchdog state machine:
//!
//! * **Normal mode** - track the key switch; engage/disengage the ECU_PWR and PWR relays
//!   accordingly. If no monitored frame arrives within [`WATCHDOG_TIMEOUT`], enter fail-safe.
//! * **Fail-safe mode** - drop ECU_PWR and toggle the PWR relay at 1 Hz; a valid WBSD restores
//!   normal mode.
//!
//! Compared to the previous implementation this needs no `spawn_blocking`
//! reader thread and no mpsc channel: inbound frames arrive via
//! [`Component::on_rx`] and the cadence work via a single timer, all on the
//! one `tokio::select!` loop. State is owned directly (no `Arc`/`Mutex`).

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use async_trait::async_trait;
use clap::Parser;
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, interface_name_to_index,
};
use heavy_can_daemon::{Component, RunConfig, Timer};
use iso11783::payloads::wbsd::Wbsd;
use iso11783::pgn::{ISO_11783_PGN_65089_LIGHTING_CMD, ISO_11783_PGN_65096_WBSD};
use j1939::address::{parse_address, parse_name};
use j1939::payloads::lighting_cmd::LightingCmd;

/// Watchdog / fail-safe service cadence.
const SERVICE_INTERVAL: Duration = Duration::from_millis(500);
/// Time without a monitored frame before entering fail-safe.
const WATCHDOG_TIMEOUT: Duration = Duration::from_millis(3000);
/// Key Switch State value meaning "On".
const KEY_SWITCH_ON: u8 = 0x01;

const TIMER_SERVICE: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-pdmd",
    about = "ISO 11783 Power Distribution Module Daemon",
    arg_required_else_help = true
)]
struct Args {
    /// Specifies the CAN interface to use (mandatory).
    #[arg(short = 'i', long = "interface", value_name = "interface_name")]
    interface: String,

    /// Specifies the local address in hexadecimal.
    #[arg(short = 'a', long = "local-address", value_name = "local_address_hex", value_parser = parse_address)]
    local_address: Option<u8>,

    /// Specifies the local NAME in hexadecimal.
    #[arg(
        short = 'n',
        long = "local-name",
        value_name = "local_name_hex",
        conflicts_with = "local_address",
        value_parser = parse_name
    )]
    local_name: Option<u64>,

    /// Quiet mode: no logging and no exit statistics.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    FailSafe,
}

/// The power distribution module component.
struct Pdmd {
    mode: Mode,
    pwr_relay: bool,
    ecu_pwr_relay: bool,
    /// Time of the last monitored frame; drives the watchdog.
    last_rx: Instant,
    /// Last observed lighting state (markers, left-turn, right-turn); used to
    /// log at info only when it changes.
    last_lighting: Option<(u8, u8, u8)>,
}

impl Pdmd {
    fn new() -> Self {
        Self {
            mode: Mode::Normal,
            pwr_relay: false,
            ecu_pwr_relay: false,
            last_rx: Instant::now(),
            last_lighting: None,
        }
    }

    /// Set the PWR relay, logging a "click" only on an actual state change.
    fn set_pwr_relay(&mut self, on: bool) {
        if self.pwr_relay != on {
            self.pwr_relay = on;
            log::info!(
                "RELAY CLICK: PWR [{}]",
                if on { "ENGAGED" } else { "DISENGAGED" }
            );
        }
    }

    /// Set the ECU_PWR relay, logging a "click" only on an actual state change.
    fn set_ecu_pwr_relay(&mut self, on: bool) {
        if self.ecu_pwr_relay != on {
            self.ecu_pwr_relay = on;
            log::info!(
                "RELAY CLICK: ECU_PWR [{}]",
                if on { "ENGAGED" } else { "DISENGAGED" }
            );
        }
    }

    fn enter_fail_safe(&mut self) {
        log::info!("WATCHDOG TIMEOUT: ENTERING FAIL-SAFE");
        self.mode = Mode::FailSafe;
        self.set_ecu_pwr_relay(false);
    }

    fn exit_fail_safe(&mut self, key_on: bool) {
        log::info!("Valid WBSD received, exiting fail-safe mode.");
        self.mode = Mode::Normal;
        self.set_ecu_pwr_relay(key_on);
        self.set_pwr_relay(key_on);
    }
}

#[async_trait]
impl Component for Pdmd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(TIMER_SERVICE, SERVICE_INTERVAL)]
    }

    fn wants_rx(&self) -> bool {
        true
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "Power distribution module started (watchdog {} ms)",
            WATCHDOG_TIMEOUT.as_millis()
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, _socket: &AsyncJ1939Socket) -> Result<()> {
        match self.mode {
            Mode::Normal => {
                if self.last_rx.elapsed() >= WATCHDOG_TIMEOUT {
                    self.enter_fail_safe();
                }
            }
            Mode::FailSafe => {
                // Toggle PWR relay at 1 Hz (500 ms on / 500 ms off).
                let next = !self.pwr_relay;
                self.set_pwr_relay(next);
            }
        }
        Ok(())
    }

    async fn on_rx(
        &mut self,
        peer: &J1939Addr,
        buf: &[u8],
        len: usize,
        _socket: &AsyncJ1939Socket,
    ) -> Result<()> {
        // Any monitored frame feeds the watchdog.
        self.last_rx = Instant::now();
        let data = &buf[..len];

        if peer.pgn == ISO_11783_PGN_65096_WBSD
            && len >= 8
            && let Some(wbsd) = Wbsd::from_bytes(data)
        {
            let key_on = wbsd.get_key_switch_state() == KEY_SWITCH_ON;
            if self.mode == Mode::FailSafe {
                self.exit_fail_safe(key_on);
            } else {
                self.set_ecu_pwr_relay(key_on);
                self.set_pwr_relay(key_on);
            }
        } else if peer.pgn == ISO_11783_PGN_65089_LIGHTING_CMD
            && len >= 8
            && let Some(lighting) = LightingCmd::from_bytes(data)
        {
            let state = (
                lighting.get_marker_lights(),
                lighting.get_left_turn_signal_lights(),
                lighting.get_right_turn_signal_lights(),
            );
            // Log at info only when the commanded lighting state changes; the
            // per-frame view is available at trace (-vv) from the socket layer.
            if self.last_lighting != Some(state) {
                self.last_lighting = Some(state);
                log::info!(
                    "Lighting change: markers={}, L-turn={}, R-turn={}",
                    state.0,
                    state.1,
                    state.2
                );
            } else {
                log::trace!(
                    "Lighting (unchanged): markers={}, L-turn={}, R-turn={}",
                    state.0,
                    state.1,
                    state.2
                );
            }
        }
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = Verbosity::from_flags(args.quiet, args.verbose);
    init_logging(verbosity);

    let local_address = args.local_address;
    let local_name = args.local_name;

    let ifindex =
        interface_name_to_index(&args.interface).context("Failed to get interface index")?;

    let sock = J1939Socket::new_nonblocking().context("Failed to create J1939 socket")?;
    sock.set_promisc(true)
        .context("Failed to set promiscuous mode")?;

    let filters = [
        libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: ISO_11783_PGN_65096_WBSD,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        },
        libc::j1939_filter {
            name: 0,
            name_mask: 0,
            pgn: ISO_11783_PGN_65089_LIGHTING_CMD,
            pgn_mask: 0x3FFFF,
            addr: 0,
            addr_mask: 0,
        },
    ];
    sock.set_filter(&filters)
        .context("Failed to set J1939 filter")?;

    let mut bind_addr = J1939Addr::new(ifindex, J1939_NO_PGN)
        .with_address(J1939_NO_ADDR)
        .with_name(J1939_NO_NAME);

    if let Some(addr) = local_address {
        bind_addr = bind_addr.with_address(addr);
    } else if let Some(name) = local_name {
        bind_addr = bind_addr.with_name(name);
    }

    sock.bind(&bind_addr).context("Failed to bind socket")?;

    log::info!(
        "hcan-pdmd on {} (monitoring WBSD + LightingCmd)",
        args.interface
    );

    let socket = AsyncJ1939Socket::new(args.interface.clone(), sock)
        .context("Failed to register socket with reactor")?;

    heavy_can_daemon::run(Pdmd::new(), socket, RunConfig::new("hcan-pdmd", verbosity)).await
}
