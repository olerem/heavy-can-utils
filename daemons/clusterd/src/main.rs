#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! MAN TGX-style J1939 instrument-cluster simulator.
//!
//! `clusterd` is a *receiving* component: it listens to the vehicle bus and
//! folds engine/speed/temperature/fuel/gear messages, MAN proprietary
//! tell-tales and DM1 diagnostics into a [`ClusterState`]. This headless build
//! prints the dashboard once a second; a ratatui terminal UI replaces the
//! printer in a later step.
//!
//! The decoders are verified against frames captured from a real MAN cluster
//! (github.com/mihai-demian/truck) - see the `man` crate and `cluster` tests.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use async_trait::async_trait;
use clap::Parser;
use cluster::{CONSUMED_PGNS, ClusterState};
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, interface_name_to_index,
};
use heavy_can_daemon::{Component, RunConfig, Timer};

/// How often the headless build reprints the dashboard.
const RENDER_INTERVAL: Duration = Duration::from_millis(1000);
const TIMER_RENDER: usize = 0;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-clusterd",
    about = "MAN TGX-style J1939 instrument cluster simulator",
    arg_required_else_help = true
)]
struct Args {
    /// CAN interface to listen on (mandatory).
    #[arg(short = 'i', long = "interface", value_name = "interface_name")]
    interface: String,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,
}

struct Clusterd {
    state: ClusterState,
    /// Monotonic clock start, for signal-staleness timestamps.
    start: Instant,
}

impl Clusterd {
    fn new() -> Self {
        Self {
            state: ClusterState::new(),
            start: Instant::now(),
        }
    }

    /// Milliseconds since start, for [`ClusterState`] freshness tracking.
    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// Render the dashboard as a compact one-liner (pre-TUI).
    fn dashboard(&self) -> String {
        let g = &self.state.gauges;
        let t = &self.state.telltales;
        let d = &self.state.diag;
        let opt_f = |v: Option<f32>, u: &str| {
            v.map(|x| format!("{x:.0}{u}"))
                .unwrap_or_else(|| "--".into())
        };
        let mut lamps = Vec::new();
        if t.turn_left {
            lamps.push("<L");
        }
        if t.turn_right {
            lamps.push("R>");
        }
        if t.high_beam {
            lamps.push("HIGH");
        }
        if t.low_beam {
            lamps.push("low");
        }
        if t.parking_brake {
            lamps.push("PARK");
        }
        if t.pto {
            lamps.push("PTO");
        }
        if t.fuel_low {
            lamps.push("FUEL-LOW");
        }
        if d.check_engine_red {
            lamps.push("CHECK-ENGINE!");
        }
        format!(
            "rpm={} speed={} coolant={} fuel={} gear={} ret={} sup={} air={}/{} odo={} | {} | DTCs={}",
            opt_f(g.engine_rpm, ""),
            opt_f(g.road_speed_kmh, "km/h"),
            opt_f(g.coolant_temp_c, "C"),
            opt_f(g.fuel_level_pct, "%"),
            g.selected_gear
                .map(|x| x.to_string())
                .unwrap_or_else(|| "-".into()),
            t.retarder_level,
            opt_f(g.supply_pressure_bar, "bar"),
            opt_f(g.air_primary_bar, ""),
            opt_f(g.air_secondary_bar, "bar"),
            opt_f(g.odometer_km, "km"),
            lamps.join(" "),
            d.dtcs.len(),
        )
    }
}

#[async_trait]
impl Component for Clusterd {
    fn timers(&self) -> Vec<Timer> {
        vec![Timer::new(TIMER_RENDER, RENDER_INTERVAL)]
    }

    fn wants_rx(&self) -> bool {
        true
    }

    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        log::info!(
            "Instrument cluster started (listening for {} PGNs)",
            CONSUMED_PGNS.len()
        );
        Ok(())
    }

    async fn on_tick(&mut self, _timer_id: usize, _socket: &AsyncJ1939Socket) -> Result<()> {
        // Age out signals whose source has gone silent before rendering.
        let now = self.now_ms();
        self.state.expire(now);
        log::info!("{}", self.dashboard());
        Ok(())
    }

    async fn on_rx(
        &mut self,
        peer: &J1939Addr,
        buf: &[u8],
        len: usize,
        _socket: &AsyncJ1939Socket,
    ) -> Result<()> {
        let now = self.now_ms();
        self.state.apply(peer.pgn, peer.addr, &buf[..len], now);
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = Verbosity::from_flags(args.quiet, args.verbose);
    init_logging(verbosity);

    let ifindex =
        interface_name_to_index(&args.interface).context("Failed to get interface index")?;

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

    log::info!("hcan-clusterd on {}", args.interface);

    let socket = AsyncJ1939Socket::new(args.interface.clone(), sock)
        .context("Failed to register socket with reactor")?;

    heavy_can_daemon::run(
        Clusterd::new(),
        socket,
        RunConfig::new("hcan-clusterd", verbosity),
    )
    .await
}
