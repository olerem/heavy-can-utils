#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared command-line front end for `heavy-can-utils` daemons.
//!
//! [`CommonArgs`] is the set of flags every daemon accepts (interface, local
//! identity, verbosity). A daemon flattens it and adds only its own arguments,
//! so the flags and their strict hexadecimal parsers are defined once here
//! rather than copied per daemon.
//!
//! [`setup_broadcast_socket`] and [`setup_broadcast_emitter`] turn those flags
//! into a bound, reactor-registered J1939 socket. With them a single-PGN
//! broadcast emitter's `main` is reduced to argument parsing plus building its
//! `Component`.

use anyhow::{Context, Result};
use heavy_can_core::diag::Verbosity;
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{
    J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket, interface_name_to_index,
};
use j1939::address::{parse_address, parse_name};
use j1939::pgn::SAE_J1939_PGN_59904_REQUEST;

/// The flags shared by every `heavy-can-utils` daemon. Flatten it into a
/// daemon's argument struct and add only the daemon-specific arguments:
///
/// ```ignore
/// #[derive(clap::Parser)]
/// #[command(name = "hcan-eecd", about = "...", arg_required_else_help = true)]
/// struct Args {
///     #[command(flatten)]
///     common: heavy_can_cli::CommonArgs,
/// }
/// ```
#[derive(clap::Args, Debug)]
pub struct CommonArgs {
    /// Specifies the CAN interface to use (mandatory).
    #[arg(short = 'i', long = "interface", value_name = "interface_name")]
    pub interface: String,

    /// Specifies the local address in hexadecimal. Defaults to the daemon's
    /// controller-function address when neither this nor `--local-name` is set.
    #[arg(short = 'a', long = "local-address", value_name = "local_address_hex", value_parser = parse_address)]
    pub local_address: Option<u8>,

    /// Specifies the local NAME in hexadecimal; the address is claimed
    /// separately (for example by `hcan-acd`).
    #[arg(
        short = 'n',
        long = "local-name",
        value_name = "local_name_hex",
        conflicts_with = "local_address",
        value_parser = parse_name
    )]
    pub local_name: Option<u64>,

    /// Quiet mode: no logging and no exit statistics.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    pub quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    pub verbose: u8,
}

/// Telemetry-source selection, shared by the simulator's *signal* daemons.
///
/// Flattened **in addition to** [`CommonArgs`] by daemons whose emitted signals
/// derive from vehicle telemetry (speed, engine, fuel, cab lamps, ...). It selects
/// where that daemon's [`telemetry::TelemetrySnapshot`] comes from - the in-process
/// scripted day, the provider daemon's republished snapshot, or automatically
/// whichever is present. Pure-protocol daemons (address claiming, time/date) do
/// not flatten it, so the flags appear only where they mean something.
///
/// The values also read from `HCAN_SOURCE` / `HCAN_INSTANCE` / `HCAN_SNAPSHOT_PATH`,
/// so a whole instance's daemons can be configured from one environment; an
/// explicit flag overrides the env. The strings are handed to
/// `telemetry::SnapshotSource::from_cli`, which owns their interpretation - this
/// core crate stays free of the sim/telemetry dependency.
#[derive(clap::Args, Debug, Clone)]
pub struct TelemetryArgs {
    /// Telemetry source: `standalone` (in-process scripted day), `provider` (read
    /// `hcan-telemetryd`'s snapshot), or `auto` (provider if a fresh snapshot is
    /// present, else scripted).
    #[arg(
        long = "source",
        env = "HCAN_SOURCE",
        default_value = "auto",
        value_name = "mode"
    )]
    pub source: String,

    /// Instance name; scopes the provider snapshot path so multiple emulations
    /// coexist on one host.
    #[arg(
        long = "instance",
        env = "HCAN_INSTANCE",
        default_value = "default",
        value_name = "name"
    )]
    pub instance: String,

    /// Explicit provider snapshot file (overrides the instance-derived path).
    #[arg(
        long = "snapshot-path",
        env = "HCAN_SNAPSHOT_PATH",
        value_name = "file"
    )]
    pub snapshot_path: Option<String>,
}

impl CommonArgs {
    /// Verbosity selected by the `--quiet` / `--verbose` flags.
    pub fn verbosity(&self) -> Verbosity {
        Verbosity::from_flags(self.quiet, self.verbose)
    }

    /// Resolve the local identity: an explicit `--local-address`, otherwise
    /// `--local-name`, otherwise `default_sa` when neither flag is given. At
    /// most one of the returned values is set.
    pub fn identity(&self, default_sa: u8) -> (Option<u8>, Option<u64>) {
        let name = self.local_name;
        let address = self
            .local_address
            .or_else(|| name.is_none().then_some(default_sa));
        (address, name)
    }
}

/// Create, configure and bind a broadcast J1939 socket for an emitter, log the
/// startup banner under `app_name`, and register the socket with the current
/// tokio reactor. `default_sa` is used when neither `--local-address` nor
/// `--local-name` was given. Returns the socket and the bound interface index,
/// which callers use to build destination addresses.
///
/// `priority` is the J1939 message priority (0..=7). The kernel rejects values
/// above 7, and priority 0 or 1 requires `CAP_NET_ADMIN`; either surfaces here
/// as a "Failed to set priority" error.
pub async fn setup_broadcast_socket(
    common: &CommonArgs,
    app_name: &str,
    default_sa: u8,
    priority: u8,
) -> Result<(AsyncJ1939Socket, u32)> {
    let (local_address, local_name) = common.identity(default_sa);

    let ifindex =
        interface_name_to_index(&common.interface).context("Failed to get interface index")?;

    let sock = J1939Socket::new_nonblocking().context("Failed to create J1939 socket")?;
    sock.set_broadcast(true)
        .context("Failed to set broadcast")?;
    sock.set_priority(priority)
        .context("Failed to set priority")?;

    let mut bind_addr = J1939Addr::new(ifindex, J1939_NO_PGN);
    if let Some(addr) = local_address {
        bind_addr = bind_addr.with_address(addr);
    } else if let Some(name) = local_name {
        bind_addr = bind_addr.with_name(name);
    }
    sock.bind(&bind_addr).context("Failed to bind socket")?;

    // Startup banner (info / normal verbosity).
    match (local_address, local_name) {
        (Some(a), _) => log::info!("{app_name} on {} as SA=0x{a:02X}", common.interface),
        (None, Some(n)) => log::info!(
            "{app_name} on {} as NAME=0x{n:016X} (dynamic address)",
            common.interface
        ),
        _ => log::info!("{app_name} on {}", common.interface),
    }
    log::debug!("socket bound (ifindex={ifindex}, broadcast=on, priority={priority})");

    // Name the socket after its interface so multi-socket daemons (and the exit
    // summary) can attribute traffic per socket.
    let socket = AsyncJ1939Socket::new(common.interface.clone(), sock)
        .context("Failed to register socket with reactor")?;

    Ok((socket, ifindex))
}

/// Single-PGN convenience over [`setup_broadcast_socket`]: also builds the
/// broadcast destination address for `pgn`. Returns the reactor-registered
/// socket and the `dest` to pass to `socket.send` in `Component::on_tick`.
pub async fn setup_broadcast_emitter(
    common: &CommonArgs,
    app_name: &str,
    default_sa: u8,
    pgn: u32,
    priority: u8,
) -> Result<(AsyncJ1939Socket, J1939Addr)> {
    let (socket, ifindex) = setup_broadcast_socket(common, app_name, default_sa, priority).await?;
    let dest = J1939Addr::new(ifindex, pgn)
        .with_address(J1939_NO_ADDR)
        .with_name(J1939_NO_NAME);
    Ok((socket, dest))
}

/// Create, configure and bind a J1939 socket for a Request (PGN 59904) responder,
/// log the startup banner under `app_name`, and register the socket with the
/// current tokio reactor. `default_sa` is used when neither `--local-address` nor
/// `--local-name` was given, and `priority` is the priority of the *response*
/// messages the responder sends.
///
/// The socket is bound to the Request PGN, so a `Component` with `wants_rx()` true
/// receives incoming requests (addressed to this node or global) in
/// `Component::on_rx`. Reply by sending the answer to the requester with the
/// answered PGN. Per SAE J1939-21 5.12.3 a response is due within 0.20 s and there
/// is no minimum response time; rate-limit only where the answered PGN itself caps
/// its transmission rate.
pub async fn setup_request_responder(
    common: &CommonArgs,
    app_name: &str,
    default_sa: u8,
    priority: u8,
) -> Result<AsyncJ1939Socket> {
    let (local_address, local_name) = common.identity(default_sa);

    let ifindex =
        interface_name_to_index(&common.interface).context("Failed to get interface index")?;

    let sock = J1939Socket::new_nonblocking().context("Failed to create J1939 socket")?;
    sock.set_broadcast(true)
        .context("Failed to set broadcast")?;
    sock.set_priority(priority)
        .context("Failed to set priority")?;

    let mut bind_addr = J1939Addr::new(ifindex, SAE_J1939_PGN_59904_REQUEST);
    if let Some(addr) = local_address {
        bind_addr = bind_addr.with_address(addr);
    } else if let Some(name) = local_name {
        bind_addr = bind_addr.with_name(name);
    }
    sock.bind(&bind_addr).context("Failed to bind socket")?;

    match (local_address, local_name) {
        (Some(a), _) => {
            log::info!(
                "{app_name} on {} as SA=0x{a:02X} (request responder)",
                common.interface
            )
        }
        (None, Some(n)) => log::info!(
            "{app_name} on {} as NAME=0x{n:016X} (dynamic address, request responder)",
            common.interface
        ),
        _ => log::info!("{app_name} on {} (request responder)", common.interface),
    }

    AsyncJ1939Socket::new(common.interface.clone(), sock)
        .context("Failed to register socket with reactor")
}
