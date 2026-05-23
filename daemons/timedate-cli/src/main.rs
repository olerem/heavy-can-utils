#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939Addr, J1939Socket, interface_name_to_index,
};
use j1939::address::{parse_address, parse_name};
use j1939::payloads::timedate::TimeDatePacket;
use j1939::pgn::{SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_65254_TIME_DATE};
use j1939::priority::SAE_J1939_PRIO_65254_TIME_DATE;
use log::warn;

const MAX_EPOLL_EVENTS: usize = 10;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-timedate-cli",
    about = "J1939 Time/Date Client (PGN 65254)",
    long_about = "Requests and displays time/date information from J1939 nodes.\n\n\
                  In unicast mode (remote address or remote name provided),\n\
                  the client will send a request and wait for the first response, then exit.\n\
                  In broadcast mode (no remote address or remote name provided),\n\
                  the program will wait 1000 milliseconds to collect responses, then exit.\n\n\
                  Local address and local name are mutually exclusive and one must be provided.\n\
                  Remote address and remote name are mutually exclusive.",
    arg_required_else_help = true
)]
struct Args {
    /// CAN interface (e.g., vcan0)
    #[arg(short = 'i', long = "interface", value_name = "IFACE")]
    interface: String,

    /// Local address in hexadecimal
    #[arg(
        short = 'a',
        long = "local-address",
        value_name = "HEX_ADDR",
        value_parser = parse_address,
        conflicts_with = "local_name"
    )]
    local_address: Option<u8>,

    /// Local NAME in hexadecimal
    #[arg(
        short = 'n',
        long = "local-name",
        value_name = "HEX_NAME",
        value_parser = parse_name,
        conflicts_with = "local_address"
    )]
    local_name: Option<u64>,

    /// Remote address in hexadecimal (optional)
    #[arg(
        short = 'r',
        long = "remote-address",
        value_name = "HEX_ADDR",
        value_parser = parse_hex_u8,
        conflicts_with = "remote_name"
    )]
    remote_address: Option<u8>,

    /// Remote NAME in hexadecimal (optional)
    #[arg(
        short = 'm',
        long = "remote-name",
        value_name = "HEX_NAME",
        value_parser = parse_hex_u64,
        conflicts_with = "remote_address"
    )]
    remote_name: Option<u64>,

    /// Output time in UTC format
    #[arg(short = 'u', long = "utc")]
    utc: bool,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,
}

fn parse_hex_u8(val: &str) -> Result<u8, String> {
    u8::from_str_radix(val.trim_start_matches("0x"), 16)
        .map_err(|_| "Invalid hexadecimal address".to_string())
}

fn parse_hex_u64(val: &str) -> Result<u64, String> {
    u64::from_str_radix(val.trim_start_matches("0x"), 16)
        .map_err(|_| "Invalid hexadecimal NAME".to_string())
}

struct TimeDateClient {
    sock: J1939Socket,
    epoll: Epoll,
    peer_addr: J1939Addr,
    utc: bool,
    broadcast: bool,
    done: bool,
}

impl TimeDateClient {
    fn new(
        interface_index: u32,
        local_address: Option<u8>,
        local_name: Option<u64>,
        remote_address: Option<u8>,
        remote_name: Option<u64>,
        utc: bool,
    ) -> Result<Self> {
        let sock = J1939Socket::new().context("Failed to create socket")?;
        sock.set_priority(SAE_J1939_PRIO_65254_TIME_DATE)
            .context("Failed to set priority")?;
        sock.set_broadcast(true)
            .context("Failed to set broadcast")?;

        let mut addr = J1939Addr::new(interface_index, SAE_J1939_PGN_65254_TIME_DATE);
        if let Some(address) = local_address {
            addr = addr.with_address(address);
        } else if let Some(name) = local_name {
            addr = addr.with_name(name);
        }
        sock.bind(&addr).context("Failed to bind socket")?;

        let epoll = Epoll::new().context("Failed to create epoll")?;
        epoll
            .add(sock.as_raw_fd(), EPOLLIN)
            .context("Failed to add socket to epoll")?;

        let mut peer_addr = J1939Addr::new(interface_index, SAE_J1939_PGN_59904_REQUEST);
        let mut broadcast = false;

        if remote_address.is_none() && remote_name.is_none() {
            peer_addr = peer_addr.with_address(heavy_can_core::j1939_socket::J1939_NO_ADDR);
            broadcast = true;
        } else {
            if let Some(address) = remote_address {
                peer_addr = peer_addr.with_address(address);
            }
            if let Some(name) = remote_name {
                peer_addr = peer_addr.with_name(name);
            }
        }

        Ok(Self {
            sock,
            epoll,
            peer_addr,
            utc,
            broadcast,
            done: false,
        })
    }

    fn send_request(&self) -> Result<()> {
        let bytes = [
            (SAE_J1939_PGN_65254_TIME_DATE & 0xff) as u8,
            ((SAE_J1939_PGN_65254_TIME_DATE >> 8) & 0xff) as u8,
            ((SAE_J1939_PGN_65254_TIME_DATE >> 16) & 0xff) as u8,
        ];
        self.sock
            .send(&bytes, &self.peer_addr)
            .context("Failed to send request")?;
        Ok(())
    }

    fn print_time_date_packet(&mut self, buf: &[u8], peer_addr: &J1939Addr) {
        if buf.len() < 8 {
            eprintln!("Received too short time and date packet: {}", buf.len());
            return;
        }

        if let Some(tdp) = TimeDatePacket::from_bytes(buf) {
            let actual_year = 1985 + tdp.year as i32;
            let actual_month = tdp.month;
            let mut actual_day = tdp.day as f64 * 0.25;
            let mut actual_hour = tdp.hours as i32;
            let mut actual_minute = tdp.minutes as i32;
            let actual_seconds = tdp.seconds as f64 * 0.25;

            let timezone_offset;

            if tdp.local_hour_offset == 125 {
                timezone_offset = "+00:00 (Local Time)".to_string();
            } else if !self.utc {
                actual_hour += tdp.local_hour_offset as i32;
                actual_minute += tdp.local_minute_offset as i32;

                if actual_minute >= 60 {
                    actual_minute -= 60;
                    actual_hour += 1;
                } else if actual_minute < 0 {
                    actual_minute += 60;
                    actual_hour -= 1;
                }

                if actual_hour >= 24 {
                    actual_hour -= 24;
                    actual_day += 1.0;
                } else if actual_hour < 0 {
                    actual_hour += 24;
                    actual_day -= 1.0;
                }

                timezone_offset = format!(
                    "{:03}:{:02}",
                    tdp.local_hour_offset,
                    tdp.local_minute_offset.abs()
                );
            } else {
                timezone_offset = "+00:00 (UTC)".to_string();
            }

            // Note: Use %.20s limit for timezone string in format as C
            let tz_str = if timezone_offset.len() > 20 {
                &timezone_offset[..20]
            } else {
                &timezone_offset
            };

            let time_buffer = format!(
                "{}-{:02}-{:02.0} {:02}:{:02}:{:05.2}{}",
                actual_year,
                actual_month,
                actual_day,
                actual_hour,
                actual_minute,
                actual_seconds,
                tz_str
            );

            println!(
                "SA: 0x{:02X}, NAME:  0x{:016X}, Time: {}",
                peer_addr.addr, peer_addr.name, time_buffer
            );

            if !self.broadcast {
                self.done = true;
            }
        }
    }

    fn handle_rx(&mut self) -> Result<()> {
        let mut buf = [0u8; 8];
        let (len, peer_addr) = self.sock.recv(&mut buf).context("Failed to receive data")?;

        if peer_addr.pgn == SAE_J1939_PGN_65254_TIME_DATE {
            self.print_time_date_packet(&buf[..len], &peer_addr);
        }

        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        let mut events = vec![EpollEvent::default(); MAX_EPOLL_EVENTS];
        let start = Instant::now();
        let timeout = Duration::from_millis(1000);

        loop {
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                break;
            }

            let remain = timeout - elapsed;
            let timeout_ms = remain.as_millis() as i32;

            let nfds = match self.epoll.wait(&mut events, timeout_ms) {
                Ok(n) => n,
                Err(e) => {
                    warn!("Epoll wait error: {}", e);
                    continue;
                }
            };

            for event in &events[..nfds] {
                if event.events & EPOLLIN != 0
                    && let Err(e) = self.handle_rx()
                {
                    warn!("Error handling RX: {e}");
                }
            }

            if self.done {
                break;
            }
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let args = Args::parse();

    init_logging(Verbosity::from_flags(args.quiet, args.verbose));

    let interface_index =
        interface_name_to_index(&args.interface).context("Failed to get interface index")?;

    let mut client = TimeDateClient::new(
        interface_index,
        args.local_address,
        args.local_name,
        args.remote_address,
        args.remote_name,
        args.utc,
    )?;

    client.send_request()?;
    client.run()
}
