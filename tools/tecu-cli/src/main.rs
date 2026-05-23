#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hcan-tecu-cli` - an ISOBUS client for the ISO 11783-9 tractor ECU.
//!
//! The implement-/scanner-side counterpart to `hcan-tecud`: it discovers the
//! tractor's facilities, requests any PGN (showing the reply or the NACK),
//! decodes the tractor's ISOBUS broadcasts, and can ask the tractor to maintain
//! power after key-off. It is the bus scanner the class Definitions-of-Done
//! refer to. It does not command the tractor's actuators (hitch/PTO).

mod decode;

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939_NO_ADDR, J1939_NO_PGN, J1939Addr, J1939Socket,
    interface_name_to_index,
};
use iso11783::payloads::maintain_power::{
    MAINTAIN_2S_MORE, MAINTAIN_DONT_CARE, MAINTAIN_NONE, MaintainPower,
};
use iso11783::pgn::{
    ISO_11783_PGN_65033_TRACTOR_FACILITIES, ISO_11783_PGN_65039_LANGUAGE,
    ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED, ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
    ISO_11783_PGN_65088_LIGHTING_DATA, ISO_11783_PGN_65089_LIGHTING_CMD,
    ISO_11783_PGN_65095_MAINTAIN_POWER, ISO_11783_PGN_65096_WBSD, ISO_11783_PGN_65097_GBSD,
};
use iso11783::priority::ISO_11783_PRIO_65095_MAINTAIN_POWER;
use j1939::address::Identity;
use j1939::payloads::ack::Acknowledgment;
use j1939::payloads::request::Request;
use j1939::pgn::SAE_J1939_PGN_65254_TIME_DATE;
use j1939::pgn::{
    ISO_11783_PGN_65091_REAR_PTO, ISO_11783_PGN_65093_AHR1, SAE_J1939_PGN_59392_ACK,
    SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_61444_EEC1,
};
use j1939::priority::SAE_J1939_PRIO_59904_REQUEST;
const MAX_EPOLL_EVENTS: usize = 8;

/// The tractor broadcasts the `monitor` subcommand decodes.
const TRACTOR_PGNS: &[u32] = &[
    SAE_J1939_PGN_61444_EEC1,
    ISO_11783_PGN_65096_WBSD,
    ISO_11783_PGN_65097_GBSD,
    ISO_11783_PGN_65091_REAR_PTO,
    ISO_11783_PGN_65093_AHR1,
    ISO_11783_PGN_65040_AUX_VALVE0_ESTIMATED,
    ISO_11783_PGN_65056_AUX_VALVE0_MEASURED,
    ISO_11783_PGN_65089_LIGHTING_CMD,
    ISO_11783_PGN_65088_LIGHTING_DATA,
    ISO_11783_PGN_65039_LANGUAGE,
    ISO_11783_PGN_65033_TRACTOR_FACILITIES,
    SAE_J1939_PGN_65254_TIME_DATE,
];

#[derive(Parser, Debug)]
#[command(
    name = "hcan-tecu-cli",
    about = "ISOBUS client for the tractor ECU (facilities, request, monitor)",
    arg_required_else_help = true
)]
struct Args {
    /// CAN interface (the ISOBUS, e.g. vcan-iso).
    #[arg(short = 'i', long = "interface", value_name = "IFACE")]
    interface: String,

    /// Our source address on the ISOBUS, hex - a fixed SA (default 0x90 if no
    /// NAME is given). The tool sends, so it needs a source address.
    #[arg(short = 'a', long = "local-address", value_parser = parse_hex_u8, conflicts_with = "local_name")]
    local_address: Option<u8>,

    /// Our J1939 NAME, hex - bind by NAME and let an `hcan-acd` claim the
    /// address (the proper CF mode). Mutually exclusive with --local-address.
    #[arg(short = 'n', long = "local-name", value_parser = parse_hex_u64, conflicts_with = "local_address")]
    local_name: Option<u64>,

    /// Response wait timeout in ms (facilities / request).
    #[arg(short = 't', long = "timeout", default_value_t = 1000)]
    timeout_ms: u64,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v debug, -vv trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Request and decode the Tractor Facilities (65033).
    Facilities,
    /// Request a PGN and print the decoded response or the NACK.
    Request {
        /// PGN to request (decimal or 0x-hex).
        #[arg(value_parser = parse_pgn)]
        pgn: u32,
    },
    /// Passively decode the tractor's ISOBUS broadcasts (Ctrl-C to stop).
    Monitor,
    /// Ask the tractor to maintain power after key-off (Maintain Power, 65095).
    MaintainPower {
        /// Maintain ECU power request (A.13).
        #[arg(long, value_enum, default_value_t = MaintainReq::Keep)]
        ecu: MaintainReq,
        /// Maintain actuator power request (A.14).
        #[arg(long, value_enum, default_value_t = MaintainReq::None)]
        actuator: MaintainReq,
        /// Times to send (an implement repeats < every 2 s to sustain the hold).
        #[arg(short = 'c', long = "count", default_value_t = 1)]
        count: u32,
    },
}

/// A 2-bit maintain-power request (ISO 11783-7 A.13 / A.14).
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum MaintainReq {
    /// No further requirement - release the hold.
    None,
    /// Keep power for 2 s more (repeat to sustain).
    Keep,
    /// Don't care (leave it to the tractor).
    DontCare,
}

impl MaintainReq {
    fn raw(self) -> u8 {
        match self {
            MaintainReq::None => MAINTAIN_NONE,
            MaintainReq::Keep => MAINTAIN_2S_MORE,
            MaintainReq::DontCare => MAINTAIN_DONT_CARE,
        }
    }
    fn label(self) -> &'static str {
        match self {
            MaintainReq::None => "no further requirement",
            MaintainReq::Keep => "keep (2 s more)",
            MaintainReq::DontCare => "don't care",
        }
    }
}

fn parse_hex_u8(s: &str) -> Result<u8, String> {
    u8::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16)
        .map_err(|_| format!("invalid hex address: {s}"))
}

fn parse_hex_u64(s: &str) -> Result<u64, String> {
    u64::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16)
        .map_err(|_| format!("invalid hex NAME: {s}"))
}

/// Resolve the local identity: a NAME (claimed by an `hcan-acd`) if given, else
/// a fixed source address (default 0x90).
fn identity(local_address: Option<u8>, local_name: Option<u64>) -> Identity {
    match (local_name, local_address) {
        (Some(name), _) => Identity::Name(name),
        (None, Some(addr)) => Identity::Address(addr),
        (None, None) => Identity::Address(0x90),
    }
}

fn parse_pgn(s: &str) -> Result<u32, String> {
    let parsed = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => s.parse::<u32>(),
    };
    parsed.map_err(|_| format!("invalid PGN: {s}"))
}

/// Open a promiscuous ISOBUS socket bound to `identity`, filtered to `pgns`,
/// with an epoll handle for timed waits.
fn open_socket(ifindex: u32, identity: Identity, pgns: &[u32]) -> Result<(J1939Socket, Epoll)> {
    let sock = J1939Socket::new().context("Failed to create socket")?;
    sock.set_promisc(true).context("Failed to set promisc")?;
    sock.set_broadcast(true)
        .context("Failed to set broadcast")?;

    let filters: Vec<libc::j1939_filter> = pgns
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
    sock.set_filter(&filters).context("Failed to set filter")?;

    // Bind by NAME (kernel resolves to the acd-claimed SA) or a fixed address.
    let bind = match identity {
        Identity::Name(name) => J1939Addr::new(ifindex, J1939_NO_PGN).with_name(name),
        Identity::Address(addr) => J1939Addr::new(ifindex, J1939_NO_PGN).with_address(addr),
    };
    sock.bind(&bind).context("Failed to bind socket")?;

    let epoll = Epoll::new().context("Failed to create epoll")?;
    epoll
        .add(sock.as_raw_fd(), EPOLLIN)
        .context("Failed to add socket to epoll")?;
    Ok((sock, epoll))
}

/// Send a Request (59904) for `pgn` to the global address.
fn send_request(sock: &J1939Socket, ifindex: u32, pgn: u32) -> Result<()> {
    sock.set_priority(SAE_J1939_PRIO_59904_REQUEST)
        .context("Failed to set request priority")?;
    let dest = J1939Addr::new(ifindex, SAE_J1939_PGN_59904_REQUEST).with_address(J1939_NO_ADDR);
    sock.send(&Request::for_pgn(pgn).to_bytes(), &dest)
        .context("Failed to send request")?;
    Ok(())
}

/// Wait up to `timeout_ms` for a frame that `want` accepts, printing its text.
/// Returns `true` if one arrived.
fn wait_for(
    sock: &J1939Socket,
    epoll: &Epoll,
    timeout_ms: u64,
    want: impl Fn(u32, &[u8]) -> Option<String>,
) -> bool {
    let mut events = vec![EpollEvent::default(); MAX_EPOLL_EVENTS];
    let start = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);

    while start.elapsed() < timeout {
        let remain_ms = (timeout - start.elapsed()).as_millis() as i32;
        let nfds = epoll.wait(&mut events, remain_ms).unwrap_or(0);
        for ev in &events[..nfds] {
            if ev.events & EPOLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; 64];
            if let Ok((len, addr)) = sock.recv(&mut buf)
                && let Some(text) = want(addr.pgn, &buf[..len])
            {
                println!("{text}");
                return true;
            }
        }
    }
    false
}

fn cmd_facilities(ifindex: u32, identity: Identity, timeout_ms: u64) -> Result<()> {
    let (sock, epoll) = open_socket(
        ifindex,
        identity,
        &[
            ISO_11783_PGN_65033_TRACTOR_FACILITIES,
            SAE_J1939_PGN_59392_ACK,
        ],
    )?;
    send_request(&sock, ifindex, ISO_11783_PGN_65033_TRACTOR_FACILITIES)?;

    let got = wait_for(&sock, &epoll, timeout_ms, |pgn, data| match pgn {
        p if p == ISO_11783_PGN_65033_TRACTOR_FACILITIES => Some(decode::describe_facilities(data)),
        p if p == SAE_J1939_PGN_59392_ACK => decode::describe(pgn, data),
        _ => None,
    });
    if !got {
        anyhow::bail!("no Tractor Facilities response within {timeout_ms} ms");
    }
    Ok(())
}

fn cmd_request(ifindex: u32, identity: Identity, timeout_ms: u64, pgn: u32) -> Result<()> {
    let (sock, epoll) = open_socket(ifindex, identity, &[pgn, SAE_J1939_PGN_59392_ACK])?;
    send_request(&sock, ifindex, pgn)?;

    let got = wait_for(&sock, &epoll, timeout_ms, |rx_pgn, data| {
        if rx_pgn == pgn {
            // Decode if known, else show raw bytes.
            Some(decode::describe(pgn, data).unwrap_or_else(|| format!("PGN {pgn}: {:02X?}", data)))
        } else if rx_pgn == SAE_J1939_PGN_59392_ACK {
            // Only a NACK that references the PGN we asked for.
            Acknowledgment::from_bytes(data)
                .filter(|a| a.get_pgn() == pgn)
                .and_then(|_| decode::describe(SAE_J1939_PGN_59392_ACK, data))
        } else {
            None
        }
    });
    if !got {
        anyhow::bail!("no response or NACK for PGN {pgn} within {timeout_ms} ms");
    }
    Ok(())
}

fn cmd_monitor(ifindex: u32, identity: Identity) -> Result<()> {
    use std::io::Write;

    let (sock, _epoll) = open_socket(ifindex, identity, TRACTOR_PGNS)?;
    eprintln!("Monitoring the tractor's ISOBUS broadcasts (Ctrl-C to stop)...");
    let mut out = std::io::stdout();
    let mut buf = [0u8; 64];
    loop {
        let (len, addr) = sock.recv(&mut buf).context("Failed to receive")?;
        if let Some(text) = decode::describe(addr.pgn, &buf[..len]) {
            // Flush per frame so piping into head/grep streams in real time, and
            // exit cleanly when the downstream closes (broken pipe, e.g. head).
            if writeln!(out, "SA=0x{:02X}  {text}", addr.addr)
                .and_then(|()| out.flush())
                .is_err()
            {
                break;
            }
        }
    }
    Ok(())
}

fn cmd_maintain_power(
    ifindex: u32,
    identity: Identity,
    ecu: MaintainReq,
    actuator: MaintainReq,
    count: u32,
) -> Result<()> {
    let (sock, _epoll) = open_socket(ifindex, identity, &[ISO_11783_PGN_65095_MAINTAIN_POWER])?;
    sock.set_priority(ISO_11783_PRIO_65095_MAINTAIN_POWER)
        .context("Failed to set priority")?;

    let mut mp = MaintainPower::new();
    mp.set_maintain_ecu_power(ecu.raw());
    mp.set_maintain_actuator_power(actuator.raw());
    let dest =
        J1939Addr::new(ifindex, ISO_11783_PGN_65095_MAINTAIN_POWER).with_address(J1939_NO_ADDR);

    for i in 1..=count {
        sock.send(&mp.to_bytes(), &dest)
            .context("Failed to send Maintain Power")?;
        println!(
            "sent Maintain Power {i}/{count}: ECU = {}, actuator = {}",
            ecu.label(),
            actuator.label()
        );
        if i < count {
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();
    init_logging(Verbosity::from_flags(args.quiet, args.verbose));

    let ifindex =
        interface_name_to_index(&args.interface).context("Failed to get interface index")?;
    let id = identity(args.local_address, args.local_name);

    match args.cmd {
        Cmd::Facilities => cmd_facilities(ifindex, id, args.timeout_ms),
        Cmd::Request { pgn } => cmd_request(ifindex, id, args.timeout_ms, pgn),
        Cmd::Monitor => cmd_monitor(ifindex, id),
        Cmd::MaintainPower {
            ecu,
            actuator,
            count,
        } => cmd_maintain_power(ifindex, id, ecu, actuator, count),
    }
}
