#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

mod claim;

use std::fs;
use std::os::unix::io::RawFd;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use claim::{Action, AddrSlot, ClaimState, State, Status, rtxd_from_random};
use clap::Parser;
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_core::j1939_socket::{
    EPOLLIN, Epoll, EpollEvent, J1939_NO_ADDR, J1939_NO_NAME, J1939_NO_PGN, J1939Addr, J1939Socket,
    interface_name_to_index,
};
use heavy_can_core::watchdog::Watchdog;
use j1939::address::{
    SAE_J1939_ACD_WAIT_TIME_MS, SAE_J1939_ADDR_GLOBAL, SAE_J1939_ADDR_NULL, parse_address,
    parse_name,
};
use j1939::payloads::request::Request;
use j1939::pgn::{
    SAE_J1939_PGN_59904_REQUEST, SAE_J1939_PGN_60928_ADDRESS_CLAIMED,
    SAE_J1939_PGN_65240_COMMANDED_ADDRESS,
};
use log::{debug, info, warn};

#[derive(Parser, Debug)]
#[command(
    name = "hcan-acd",
    about = "J1939 Address Claiming Daemon (PGN 60928)",
    arg_required_else_help = true
)]
struct Args {
    /// CAN interface (e.g., vcan0)
    #[arg(short = 'i', long = "interface", value_name = "IFACE")]
    interface: String,

    /// 64-bit J1939 NAME in hexadecimal
    #[arg(short = 'n', long = "name", value_name = "HEX_NAME", value_parser = parse_name)]
    name: u64,

    /// Preferred starting address in hexadecimal (0-253)
    #[arg(short = 'a', long = "address", value_name = "HEX_ADDR", value_parser = parse_address)]
    address: u8,

    /// Address claim set: comma/semicolon-separated single addresses and/or
    /// inclusive ranges, e.g. "80,50-100,200-210" (hex like 0x80 accepted).
    #[arg(short = 'r', long = "range", value_name = "RANGES", value_parser = parse_claim_set)]
    range: Option<ClaimSet>,

    /// Cache file to save/restore the source address
    #[arg(short = 'c', long = "cache", value_name = "FILE")]
    cache: Option<String>,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,
}

/// One random byte from the Linux kernel CSPRNG via the `getrandom(2)` syscall
/// (the `getrandom` crate), for an RTxD (ISO 11783-5:2018, 3.4). Uses the syscall
/// directly, so it has no `/dev` dependency - `getrandom` is in the hardened
/// units' `@system-service` seccomp set. RTxD is only de-synchronisation jitter,
/// so if randomness is somehow unavailable we fall back to 0 (no delay) rather
/// than fail.
fn random_u8() -> u8 {
    let mut buf = [0u8; 1];
    match getrandom::fill(&mut buf) {
        Ok(()) => buf[0],
        Err(e) => {
            warn!("RTxD: getrandom failed ({e}); using zero delay");
            0
        }
    }
}

/// A fresh RTxD sampled from the kernel CSPRNG (0..=153 ms).
fn sample_rtxd() -> Duration {
    rtxd_from_random(random_u8())
}

/// The IO shell around the pure [`ClaimState`]: owns the sockets, epoll, cache
/// file and signal fd, and executes the [`Action`]s the core returns.
struct AddressClaimingDaemon {
    sock: J1939Socket,
    epoll: Epoll,
    ifindex: u32,
    cache_file: Option<String>,
    sfd: RawFd,
    core: ClaimState,
}

impl AddressClaimingDaemon {
    fn new(
        ifindex: u32,
        name: u64,
        pref_addr: u8,
        slots: [AddrSlot; SAE_J1939_ADDR_NULL as usize],
        cache_file: Option<String>,
    ) -> Result<Self> {
        let sock = J1939Socket::new().context("Failed to create socket")?;
        sock.set_broadcast(true)
            .context("Failed to set broadcast")?;

        let filter = [
            libc::j1939_filter {
                name: 0,
                name_mask: 0,
                pgn: SAE_J1939_PGN_60928_ADDRESS_CLAIMED,
                pgn_mask: 0x3FFFF,
                addr: 0,
                addr_mask: 0,
            },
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
                pgn: SAE_J1939_PGN_65240_COMMANDED_ADDRESS,
                pgn_mask: 0x3FFFF,
                addr: 0,
                addr_mask: 0,
            },
        ];
        sock.set_filter(&filter)
            .context("Failed to set SO_J1939_FILTER")?;

        let bind_addr = J1939Addr::new(ifindex, J1939_NO_PGN)
            .with_address(J1939_NO_ADDR) // bind to global
            .with_name(J1939_NO_NAME);

        sock.bind(&bind_addr).context("Failed to bind socket")?;

        let epoll = Epoll::new().context("Failed to create epoll")?;
        epoll
            .add(sock.as_raw_fd(), EPOLLIN)
            .context("Failed to add to epoll")?;

        let sfd = epoll
            .add_signalfd()
            .context("Failed to add signalfd to epoll")?;

        Ok(Self {
            sock,
            epoll,
            ifindex,
            cache_file,
            sfd,
            core: ClaimState::new(name, pref_addr, slots),
        })
    }

    /// Send a request-for-address-claimed to the global address so existing CFs
    /// announce their claims before we claim (ISO 11783-5:2018, 4.4.2.2, 4.5.1).
    /// It is sent from the NULL source address because we have not yet claimed
    /// one - 4.4.2.2: "The SA for a request-for-address-claimed message shall be
    /// the NULL address if the message is sent from a CF that has not yet claimed
    /// an address."
    fn send_request(&self) -> Result<()> {
        debug!(
            "Sending Request for PGN {}",
            SAE_J1939_PGN_60928_ADDRESS_CLAIMED
        );
        let dest_addr = J1939Addr::new(self.ifindex, SAE_J1939_PGN_59904_REQUEST)
            .with_address(SAE_J1939_ADDR_GLOBAL)
            .with_name(J1939_NO_NAME);
        let req_bytes = [
            (SAE_J1939_PGN_60928_ADDRESS_CLAIMED & 0xFF) as u8,
            ((SAE_J1939_PGN_60928_ADDRESS_CLAIMED >> 8) & 0xFF) as u8,
            ((SAE_J1939_PGN_60928_ADDRESS_CLAIMED >> 16) & 0xFF) as u8,
        ];

        let send_sock = J1939Socket::new()?;
        send_sock.set_broadcast(true)?;
        let src_addr = J1939Addr::new(self.ifindex, J1939_NO_PGN)
            .with_address(SAE_J1939_ADDR_NULL)
            .with_name(self.core.name);
        let _ = send_sock.bind(&src_addr);
        send_sock.send(&req_bytes, &dest_addr)?;
        Ok(())
    }

    /// Send an address-claimed message (PGN 60928) for `address`, broadcast to
    /// the global address (ISO 11783-5:2018, 4.4.2.3, 4.5.2 b)). When `address`
    /// is the NULL address (254) this is a cannot-claim-source-address message
    /// (4.4.2.4) - the SA of such a message shall be NULL (4.3.3.5).
    fn send_address_claimed(&self, address: u8) -> Result<()> {
        debug!("Sending Address Claimed for SA 0x{:02X}", address);
        let name_bytes = self.core.name.to_le_bytes();
        let dest_addr = J1939Addr::new(self.ifindex, SAE_J1939_PGN_60928_ADDRESS_CLAIMED)
            .with_address(SAE_J1939_ADDR_GLOBAL) // Broadcast
            .with_name(J1939_NO_NAME);

        let send_sock = J1939Socket::new()?;
        send_sock.set_broadcast(true)?;
        let src_addr = J1939Addr::new(self.ifindex, J1939_NO_PGN)
            .with_address(address)
            .with_name(self.core.name);
        if let Err(e) = send_sock.bind(&src_addr) {
            warn!(
                "Could not bind send_sock to address 0x{:02X}: {}",
                address, e
            );
        }

        send_sock
            .send(&name_bytes, &dest_addr)
            .context("Failed to send Address Claimed")?;
        Ok(())
    }

    /// Perform one [`Action`] emitted by the core against the real world.
    fn execute(&mut self, action: Action, watchdog: &mut Watchdog) {
        match action {
            Action::SendRequest => {
                let _ = self.send_request();
            }
            Action::SendClaim(sa) => {
                let _ = self.send_address_claimed(sa);
            }
            Action::SaveCache(sa) => {
                if let Some(ref path) = self.cache_file {
                    save_cache(path, sa);
                }
            }
            Action::SetStatus(Status::Claimed(sa)) => {
                watchdog.set_status(&format!("address 0x{:02X}", sa));
            }
            Action::SetStatus(Status::CannotClaim) => {
                watchdog.set_status("cannot claim an address");
            }
        }
    }

    fn execute_all(&mut self, actions: Vec<Action>, watchdog: &mut Watchdog) {
        for action in actions {
            self.execute(action, watchdog);
        }
    }

    fn run(&mut self) -> Result<()> {
        let mut events = vec![EpollEvent::default(); 10];
        // systemd readiness + watchdog. No-ops when not run under systemd; when
        // WatchdogSec= is set, the loop below wakes to ping even while idle.
        let mut watchdog = Watchdog::from_env();
        watchdog.notify_ready();

        loop {
            // Initial: fire the request and arm the 250 ms + RTxD collection window.
            if self.core.state == State::Initial {
                let wait = Duration::from_millis(SAE_J1939_ACD_WAIT_TIME_MS) + sample_rtxd();
                let action = self.core.start(Instant::now(), wait);
                self.execute(action, &mut watchdog);
            }

            // Advance timers (claim after the window; fire a due cannot-claim).
            let actions = self.core.poll(Instant::now());
            self.execute_all(actions, &mut watchdog);

            watchdog.ping();
            let timeout_ms = self.next_timeout_ms(watchdog.ping_interval());

            match self.epoll.wait(&mut events, timeout_ms) {
                Ok(nfds) => {
                    if self.dispatch_events(&events[..nfds], &mut watchdog) {
                        return Ok(());
                    }
                }
                Err(e) => {
                    warn!("Epoll wait error: {}", e);
                }
            }
        }
    }

    /// Dispatch ready epoll events. Returns `true` when a shutdown signal was
    /// handled and the daemon should exit.
    fn dispatch_events(&mut self, events: &[EpollEvent], watchdog: &mut Watchdog) -> bool {
        for event in events {
            if event.events & EPOLLIN == 0 {
                continue;
            }
            if event.data == self.sock.as_raw_fd() as u64 {
                if let Err(e) = self.handle_rx(watchdog) {
                    warn!("Error handling RX: {}", e);
                }
            } else if event.data == self.sfd as u64 {
                // Shutdown: yield our address with a cannot-claim (NULL SA) so the
                // bus learns the address is free.
                info!("Received shutdown signal. Yielding address...");
                let _ = self.send_address_claimed(SAE_J1939_ADDR_NULL);
                return true;
            }
        }
        false
    }

    fn handle_rx(&mut self, watchdog: &mut Watchdog) -> Result<()> {
        let mut buf = [0u8; 128];
        let (len, peer_addr) = self.sock.recv(&mut buf).context("Failed to recv")?;

        match peer_addr.pgn {
            SAE_J1939_PGN_60928_ADDRESS_CLAIMED if len >= 8 => {
                self.handle_address_claimed(&buf, peer_addr.addr, watchdog);
            }
            SAE_J1939_PGN_59904_REQUEST if len >= 3 => {
                self.handle_request(&buf[..len], watchdog);
            }
            SAE_J1939_PGN_65240_COMMANDED_ADDRESS if len >= 9 => {
                self.handle_commanded_address(&buf, watchdog);
            }
            _ => {}
        }

        Ok(())
    }

    /// Parse a received Address Claimed (PGN 60928) and run it through the core.
    fn handle_address_claimed(&mut self, buf: &[u8], source_address: u8, watchdog: &mut Watchdog) {
        let mut name_bytes = [0u8; 8];
        name_bytes.copy_from_slice(&buf[..8]);
        let source_name = u64::from_le_bytes(name_bytes);
        debug!(
            "Received Address Claimed: SA=0x{:02X}, NAME=0x{:016X}",
            source_address, source_name
        );
        let actions = self.core.on_address_claimed(
            source_address,
            source_name,
            Instant::now(),
            sample_rtxd(),
        );
        self.execute_all(actions, watchdog);
    }

    /// Parse a received Request (PGN 59904) and run it through the core.
    fn handle_request(&mut self, buf: &[u8], watchdog: &mut Watchdog) {
        let Some(request) = Request::from_bytes(buf) else {
            return;
        };
        let requested_pgn = request.get_requested_pgn();
        debug!("Received Request for PGN {}", requested_pgn);
        let actions = self
            .core
            .on_request(requested_pgn, Instant::now(), sample_rtxd());
        self.execute_all(actions, watchdog);
    }

    /// Parse a received Commanded Address (PGN 65240) and run it through the core.
    /// ISO 11783-5:2018, Table 2: NAME in bytes 1-8, new SA in byte 9. It is
    /// BAM-transported; the kernel J1939 stack reassembles it, so `buf[8]` is the
    /// new SA.
    fn handle_commanded_address(&mut self, buf: &[u8], watchdog: &mut Watchdog) {
        let mut name_bytes = [0u8; 8];
        name_bytes.copy_from_slice(&buf[..8]);
        let target_name = u64::from_le_bytes(name_bytes);
        let new_sa = buf[8];
        debug!(
            "Received Commanded Address for NAME=0x{:016X}, new_sa=0x{:02X}",
            target_name, new_sa
        );
        let actions = self.core.on_commanded_address(target_name, new_sa);
        self.execute_all(actions, watchdog);
    }

    /// Epoll timeout (ms) until the next due timer - the core's next deadline (the
    /// ReqPending claim window or a deferred cannot-claim) and/or the systemd
    /// watchdog ping interval so a quiet loop still wakes to ping. `-1` blocks
    /// until an event arrives.
    fn next_timeout_ms(&self, watchdog: Option<Duration>) -> i32 {
        let now = Instant::now();
        let mut deadline = self.core.next_deadline();
        if let Some(iv) = watchdog {
            let wd = now + iv;
            deadline = Some(deadline.map_or(wd, |x| x.min(wd)));
        }
        match deadline {
            Some(d) => d
                .saturating_duration_since(now)
                .as_millis()
                .min(i32::MAX as u128) as i32,
            None => -1,
        }
    }
}

/// A parsed J1939 address claim set. A newtype around the address list so clap's
/// derive treats `-r` as a single value parsed by [`parse_claim_set`] rather than
/// a repeated argument collecting into `Vec<u8>`.
#[derive(Clone, Debug)]
struct ClaimSet(Vec<u8>);

/// clap adapter: wrap the shared [`j1939::address::parse_claim_set`] output so
/// clap treats `-r` as one value.
fn parse_claim_set(val: &str) -> Result<ClaimSet, String> {
    j1939::address::parse_claim_set(val).map(ClaimSet)
}

fn load_cache(path: &str) -> Option<u8> {
    if let Ok(content) = fs::read_to_string(path) {
        for line in content.lines() {
            if line.starts_with('#') {
                continue;
            }
            if let Ok(addr) = u8::from_str_radix(line.trim().trim_start_matches("0x"), 16) {
                return Some(addr);
            }
        }
    }
    None
}

fn save_cache(path: &str, addr: u8) {
    let content = format!("# saved\n0x{:02X}\n", addr);
    let _ = fs::write(path, content);
}

/// Build the 254-slot claim table: the configured `range` if given (every entry
/// is a unicast address 0..=253, guaranteed by `parse_claim_set`), otherwise just
/// the single preferred `address`.
fn build_slots(range: Option<&[u8]>, address: u8) -> [AddrSlot; SAE_J1939_ADDR_NULL as usize] {
    let mut slots = [AddrSlot::default(); SAE_J1939_ADDR_NULL as usize];
    if let Some(set) = range {
        for &a in set {
            slots[a as usize].f_use = true;
        }
    } else if address < SAE_J1939_ADDR_NULL {
        slots[address as usize].f_use = true;
    }
    slots
}

fn main() -> Result<()> {
    let args = Args::parse();

    init_logging(Verbosity::from_flags(args.quiet, args.verbose));

    let name = args.name;
    let mut address = args.address;

    if let Some(ref path) = args.cache
        && let Some(cached_addr) = load_cache(path)
    {
        info!("Restored address 0x{:02X} from cache", cached_addr);
        address = cached_addr;
    }

    let slots = build_slots(args.range.as_ref().map(|s| s.0.as_slice()), address);

    let ifindex =
        interface_name_to_index(&args.interface).context("Failed to get interface index")?;

    let mut daemon = AddressClaimingDaemon::new(ifindex, name, address, slots, args.cache)?;
    daemon.run()
}

// Claim-set parsing (`-r`) and its tests live in `j1939::address` so the
// topology tooling can validate the same syntax. See j1939/src/address.rs.
// The address-claim protocol logic and its unit tests live in `claim.rs`.

#[cfg(test)]
mod tests {
    use super::{build_slots, load_cache, save_cache};

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("hcan-acd-{tag}-{}.jacd", std::process::id()))
    }

    #[test]
    fn cache_round_trips_address() {
        let path = temp_path("cache");
        let p = path.to_str().unwrap();
        save_cache(p, 0x9A);
        assert_eq!(load_cache(p), Some(0x9A));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn load_cache_ignores_comments_and_missing_files() {
        assert_eq!(load_cache("/nonexistent/hcan-acd/cache.jacd"), None);

        let path = temp_path("cache-comment");
        std::fs::write(&path, "# a comment line\n0x42\n").unwrap();
        assert_eq!(load_cache(path.to_str().unwrap()), Some(0x42));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn build_slots_uses_range_when_present() {
        let slots = build_slots(Some(&[0x10, 0x20, 0x21]), 0x80);
        assert!(slots[0x10].f_use && slots[0x20].f_use && slots[0x21].f_use);
        // The preferred address is ignored when a range is given.
        assert!(!slots[0x80].f_use);
        assert!(!slots[0x11].f_use);
    }

    #[test]
    fn build_slots_falls_back_to_preferred_address() {
        let slots = build_slots(None, 0x80);
        assert!(slots[0x80].f_use);
        assert_eq!(slots.iter().filter(|s| s.f_use).count(), 1);
    }
}
