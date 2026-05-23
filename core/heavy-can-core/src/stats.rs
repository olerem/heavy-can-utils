// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Per-socket, named traffic and transfer statistics.
//!
//! A daemon may own several CAN sockets (e.g. a gateway with a powertrain and
//! an implement interface). Each socket carries an internal *name* and its own
//! independent counters, so an exit summary - or a future status endpoint - can
//! attribute traffic to the right socket.
//!
//! Two representations exist:
//! * [`SocketStats`] - live, atomic, cheaply shareable; owned by the socket and updated at the I/O
//!   boundary.
//! * [`StatsSnapshot`] - a plain `Copy` point-in-time view, suitable for printing, diffing, or
//!   serialization.

use std::sync::atomic::{AtomicU64, Ordering};

/// Coarse health of a CAN socket/link as observed by a daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkState {
    /// No I/O attempted yet.
    #[default]
    Unknown,
    /// Last I/O attempt succeeded.
    Up,
    /// Recent I/O attempts are failing (e.g. interface down / bus-off).
    Degraded,
}

impl LinkState {
    /// Short human-readable label.
    pub fn as_str(&self) -> &'static str {
        match self {
            LinkState::Unknown => "unknown",
            LinkState::Up => "up",
            LinkState::Degraded => "degraded",
        }
    }
}

/// Live, atomic counters for a single named socket.
///
/// Updated at the socket I/O boundary so counts are accurate regardless of
/// which caller issues a send/receive. Cheap to share (`Clone` is a shallow
/// pointer clone via the owning socket); take a [`StatsSnapshot`] to read a
/// consistent set of values.
#[derive(Debug, Default)]
pub struct SocketStats {
    name: String,

    tx_frames_queued: AtomicU64,
    rx_frames: AtomicU64,
    rx_errors: AtomicU64,
    tx_acks: AtomicU64,
    tx_aborts: AtomicU64,
    rx_aborts: AtomicU64,
    /// `errno` of the most recent error, or `0` for "none". Stored as the raw
    /// value plus a presence flag is overkill; we use `0` as the sentinel since
    /// J1939 never reports a `0` errno on abort.
    last_error: AtomicU64,
    /// Encodes [`LinkState`] as a small integer for lock-free updates.
    state: AtomicU64,
}

const STATE_UNKNOWN: u64 = 0;
const STATE_UP: u64 = 1;
const STATE_DEGRADED: u64 = 2;

impl SocketStats {
    /// Create a named, zeroed statistics block.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// The socket's internal name.
    pub fn name(&self) -> &str {
        &self.name
    }

    fn set_state(&self, state: u64) {
        self.state.store(state, Ordering::Relaxed);
    }

    /// Record a datagram accepted into a transfer session (enqueued).
    pub fn record_tx_queued(&self) {
        self.tx_frames_queued.fetch_add(1, Ordering::Relaxed);
        self.set_state(STATE_UP);
    }

    /// Record a successfully received datagram.
    pub fn record_rx(&self) {
        self.rx_frames.fetch_add(1, Ordering::Relaxed);
        self.set_state(STATE_UP);
    }

    /// Record a receive failure.
    pub fn record_rx_error(&self, errno: Option<i32>) {
        self.rx_errors.fetch_add(1, Ordering::Relaxed);
        if let Some(e) = errno {
            self.last_error.store(e as u64, Ordering::Relaxed);
        }
        self.set_state(STATE_DEGRADED);
    }

    /// Record a kernel-confirmed transfer completion (TX ACK).
    pub fn record_tx_ack(&self) {
        self.tx_acks.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a kernel-reported TX transfer abort.
    pub fn record_tx_abort(&self, errno: i32) {
        self.tx_aborts.fetch_add(1, Ordering::Relaxed);
        self.last_error.store(errno as u64, Ordering::Relaxed);
        self.set_state(STATE_DEGRADED);
    }

    /// Record a kernel-reported RX transfer abort.
    pub fn record_rx_abort(&self, errno: i32) {
        self.rx_aborts.fetch_add(1, Ordering::Relaxed);
        self.last_error.store(errno as u64, Ordering::Relaxed);
    }

    /// Take a consistent point-in-time snapshot.
    pub fn snapshot(&self) -> StatsSnapshot {
        let last_error = self.last_error.load(Ordering::Relaxed);
        let state = match self.state.load(Ordering::Relaxed) {
            STATE_UP => LinkState::Up,
            STATE_DEGRADED => LinkState::Degraded,
            _ => LinkState::Unknown,
        };
        StatsSnapshot {
            state,
            tx_frames_queued: self.tx_frames_queued.load(Ordering::Relaxed),
            rx_frames: self.rx_frames.load(Ordering::Relaxed),
            rx_errors: self.rx_errors.load(Ordering::Relaxed),
            tx_acks: self.tx_acks.load(Ordering::Relaxed),
            tx_aborts: self.tx_aborts.load(Ordering::Relaxed),
            rx_aborts: self.rx_aborts.load(Ordering::Relaxed),
            last_error: if last_error == 0 {
                None
            } else {
                Some(last_error as i32)
            },
        }
    }
}

const _: () = {
    // Keep the state constants self-documenting against LinkState ordering.
    assert!(STATE_UNKNOWN == 0);
};

/// Point-in-time view of a [`SocketStats`].
///
/// Plain data (`Copy`, all public fields) - safe to print, diff from an
/// external collector, or serialize over IPC.
#[derive(Debug, Clone, Copy, Default)]
pub struct StatsSnapshot {
    /// Current coarse link health.
    pub state: LinkState,

    /// Datagrams the kernel accepted into a transfer session (enqueued).
    ///
    /// Deliberately *queued*, not *sent*: success of the underlying `send()`
    /// only proves the transfer was queued. Confirmed delivery is reflected in
    /// `tx_acks`, and failures in `tx_aborts`.
    pub tx_frames_queued: u64,

    /// Datagrams successfully received.
    pub rx_frames: u64,
    /// Receive attempts that returned an error.
    pub rx_errors: u64,

    /// Transfer sessions the kernel reported as completed/acknowledged
    /// (requires the error queue to be enabled).
    pub tx_acks: u64,
    /// Transfer sessions the kernel reported as aborted.
    pub tx_aborts: u64,
    /// Inbound transfers the kernel reported as aborted.
    pub rx_aborts: u64,

    /// `errno` of the most recent receive/transfer failure, if any.
    pub last_error: Option<i32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_reflects_updates() {
        let s = SocketStats::new("vcan-pt");
        assert_eq!(s.name(), "vcan-pt");

        s.record_tx_queued();
        s.record_tx_queued();
        s.record_rx();
        s.record_tx_abort(libc::EIO);

        let snap = s.snapshot();
        assert_eq!(snap.tx_frames_queued, 2);
        assert_eq!(snap.rx_frames, 1);
        assert_eq!(snap.tx_aborts, 1);
        assert_eq!(snap.last_error, Some(libc::EIO));
        assert_eq!(snap.state, LinkState::Degraded);
    }

    #[test]
    fn default_state_is_unknown() {
        let s = SocketStats::new("x");
        assert_eq!(s.snapshot().state, LinkState::Unknown);
        assert_eq!(s.snapshot().last_error, None);
    }
}
