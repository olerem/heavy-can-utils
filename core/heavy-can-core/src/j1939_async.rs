// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Async (tokio-integrated) wrapper around [`J1939Socket`].
//!
//! [`J1939Socket`] performs blocking syscalls and therefore must not be driven
//! directly from within a `tokio` worker thread. [`AsyncJ1939Socket`] registers
//! a *non-blocking* J1939 socket with tokio's reactor via
//! [`AsyncFd`](tokio::io::unix::AsyncFd) and exposes `async` `recv`/`send`
//! methods that yield to the runtime instead of blocking it.
//!
//! This is the canonical I/O primitive for the async daemons: it allows a
//! single-threaded (`flavor = "current_thread"`) runtime to multiplex CAN I/O,
//! timers, signals and local IPC inside one `tokio::select!` loop without
//! resorting to `spawn_blocking` reader threads.

use std::io;

use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use crate::j1939_socket::{J1939Addr, J1939Socket, J1939TransferEvent};
use crate::stats::{SocketStats, StatsSnapshot};

/// A reactor-integrated, non-blocking J1939 socket.
///
/// The socket is registered with interest in both readability and socket
/// errors. The error condition is how the kernel j1939 stack signals that the
/// *error queue* has pending transfer-status events (`EPOLLERR` via
/// `datagram_poll`); [`recv_transfer_event`](Self::recv_transfer_event) drains
/// it. This is what allows a daemon to observe per-transfer delivery status
/// (TX ack/abort, RX rts/abort) asynchronously, rather than treating a
/// successful `send()` (mere enqueue) as proof of delivery.
///
/// The socket carries an internal *name* and its own [`SocketStats`], updated
/// at the I/O boundary, so daemons with multiple sockets can attribute traffic
/// per socket on exit or over a status endpoint.
pub struct AsyncJ1939Socket {
    inner: AsyncFd<J1939Socket>,
    stats: SocketStats,
}

impl AsyncJ1939Socket {
    /// Wrap an existing socket with the given internal name, switching it to
    /// non-blocking mode and registering it with the current tokio reactor.
    ///
    /// The socket must already be configured (options set, bound) before being
    /// handed over; configuration uses ordinary blocking-friendly setsockopt
    /// calls that complete immediately and are unaffected by the non-blocking
    /// flag.
    pub fn new(name: impl Into<String>, socket: J1939Socket) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        // Register for read, write AND error readiness. The error condition is
        // required for error-queue (transfer-status) wakeups; write readiness is
        // required for `send()` to make progress. Dropping `WRITABLE` here makes
        // `writable().await` block forever.
        let interest = Interest::READABLE | Interest::WRITABLE | Interest::ERROR;
        let stats = SocketStats::new(name);
        log::debug!("[{}] async socket registered with reactor", stats.name());
        Ok(Self {
            inner: AsyncFd::with_interest(socket, interest)?,
            stats,
        })
    }

    /// Create a fresh, named non-blocking socket and register it with the
    /// reactor.
    pub fn new_socket(name: impl Into<String>) -> io::Result<Self> {
        Self::new(name, J1939Socket::new_nonblocking()?)
    }

    /// Access the underlying [`J1939Socket`] for configuration (bind, filters,
    /// socket options).
    pub fn get_ref(&self) -> &J1939Socket {
        self.inner.get_ref()
    }

    /// The socket's internal name.
    pub fn name(&self) -> &str {
        self.stats.name()
    }

    /// Live statistics for this socket.
    pub fn stats(&self) -> &SocketStats {
        &self.stats
    }

    /// Consistent point-in-time snapshot of this socket's statistics.
    pub fn stats_snapshot(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }

    /// Receive a single datagram, awaiting readiness as needed.
    ///
    /// Returns the number of bytes read and the peer [`J1939Addr`]. Updates the
    /// socket's rx counters.
    pub async fn recv(&self, buf: &mut [u8]) -> io::Result<(usize, J1939Addr)> {
        loop {
            let mut guard = self.inner.readable().await?;
            match guard.try_io(|inner| inner.get_ref().recv(buf)) {
                Ok(Ok((len, addr))) => {
                    self.stats.record_rx();
                    if log::log_enabled!(log::Level::Trace) {
                        log::trace!(
                            "[{}] RX PGN={} SA=0x{:02X} len={} data={:02X?}",
                            self.name(),
                            addr.pgn,
                            addr.addr,
                            len,
                            &buf[..len.min(buf.len())]
                        );
                    }
                    return Ok((len, addr));
                }
                Ok(Err(e)) => {
                    self.stats.record_rx_error(e.raw_os_error());
                    log::trace!("[{}] RX error: {}", self.name(), e);
                    return Err(e);
                }
                // Reactor reported readiness spuriously: clear it and retry.
                Err(_would_block) => {
                    log::trace!("[{}] RX readiness was spurious, retrying", self.name());
                    continue;
                }
            }
        }
    }

    /// Send a single datagram to `addr`, awaiting writability as needed.
    ///
    /// Uses `MSG_DONTWAIT` under the hood: the kernel j1939 `sendmsg` path can
    /// otherwise sleep waiting for send-buffer space even on an `O_NONBLOCK`
    /// socket. `EAGAIN` is translated into a reactor wait + retry.
    ///
    /// A successful return only means the frame (or transfer session) was
    /// *queued* (counted as `tx_frames_queued`). To learn whether it was
    /// actually delivered or aborted, enable the error queue with
    /// [`J1939Socket::set_errqueue`](crate::j1939_socket::J1939Socket::set_errqueue)
    /// and await [`recv_transfer_event`](Self::recv_transfer_event).
    pub async fn send(&self, buf: &[u8], addr: &J1939Addr) -> io::Result<usize> {
        loop {
            let mut guard = self.inner.writable().await?;
            match guard.try_io(|inner| inner.get_ref().send_dontwait(buf, addr)) {
                Ok(Ok(n)) => {
                    self.stats.record_tx_queued();
                    if log::log_enabled!(log::Level::Trace) {
                        log::trace!(
                            "[{}] TX PGN={} DA=0x{:02X} len={} data={:02X?}",
                            self.name(),
                            addr.pgn,
                            addr.addr,
                            buf.len(),
                            buf
                        );
                    }
                    return Ok(n);
                }
                Ok(Err(e)) => {
                    log::trace!(
                        "[{}] TX error PGN={} DA=0x{:02X}: {}",
                        self.name(),
                        addr.pgn,
                        addr.addr,
                        e
                    );
                    return Err(e);
                }
                Err(_would_block) => {
                    log::trace!("[{}] TX would block, awaiting writability", self.name());
                    continue;
                }
            }
        }
    }

    /// Await the next transfer-status event from the socket error queue.
    ///
    /// Requires the error queue to have been enabled via
    /// [`J1939Socket::set_errqueue(true)`](crate::j1939_socket::J1939Socket::set_errqueue).
    /// Resolves when the kernel reports a TX/RX session status (scheduled,
    /// acked, aborted). The error condition (`EPOLLERR`) is what makes this
    /// future ready; we then drain one event from the error queue and fold it
    /// into the socket's statistics.
    pub async fn recv_transfer_event(&self) -> io::Result<J1939TransferEvent> {
        loop {
            // Errqueue readiness surfaces as the socket error condition.
            let mut guard = self.inner.ready(Interest::ERROR).await?;
            match self.inner.get_ref().recv_errqueue() {
                Ok(ev) => {
                    self.record_event(ev);
                    log::trace!("[{}] errqueue event: {:?}", self.name(), ev);
                    return Ok(ev);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // Spurious wakeup / queue already drained: clear readiness
                    // and wait again.
                    guard.clear_ready();
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn record_event(&self, ev: J1939TransferEvent) {
        match ev {
            J1939TransferEvent::TxAck { tskey } => {
                self.stats.record_tx_ack();
                log::debug!("[{}] TX transfer acked (tskey={})", self.name(), tskey);
            }
            J1939TransferEvent::TxAbort { tskey, errno } => {
                self.stats.record_tx_abort(errno);
                log::debug!(
                    "[{}] TX transfer aborted (tskey={}, errno={})",
                    self.name(),
                    tskey,
                    errno
                );
            }
            J1939TransferEvent::RxAbort { errno } => {
                self.stats.record_rx_abort(errno);
                log::debug!("[{}] RX transfer aborted (errno={})", self.name(), errno);
            }
            J1939TransferEvent::TxScheduled { .. }
            | J1939TransferEvent::RxRts
            | J1939TransferEvent::RxDpo
            | J1939TransferEvent::Other { .. } => {}
        }
    }

    /// Wait until the socket is readable without consuming a datagram. Useful
    /// for callers that want to integrate readiness into a custom `select!`
    /// arm before issuing a non-blocking read.
    pub async fn readable(&self) -> io::Result<()> {
        let _ = self.inner.ready(Interest::READABLE).await?;
        Ok(())
    }
}
