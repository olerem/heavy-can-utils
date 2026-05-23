// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Minimal systemd readiness + watchdog notifications (`sd_notify(3)`).
//!
//! Every method is a no-op when the daemon is not running under a systemd unit
//! with the corresponding feature (`NOTIFY_SOCKET` / `WATCHDOG_USEC` unset), so
//! daemons can call them unconditionally and still run standalone (e.g. under
//! `cargo run` or the local test topology).
//!
//! The notify socket is an `AF_UNIX` datagram - a unit that uses this **must**
//! allow `AF_UNIX` in `RestrictAddressFamilies=`, or the notifications are
//! silently dropped and systemd will treat a `Type=notify` service as failed.

use std::time::{Duration, Instant};

/// `sd_notify` helper: readiness (`READY=1`), liveness pings (`WATCHDOG=1`),
/// and status text (`STATUS=`).
pub struct Watchdog {
    /// Interval between watchdog pings (`WatchdogSec/2`) when the watchdog is
    /// enabled for this unit; `None` otherwise.
    ping_interval: Option<Duration>,
    last_ping: Option<Instant>,
}

impl Watchdog {
    /// Read the systemd environment. When the unit sets `WatchdogSec=`, systemd
    /// exports `WATCHDOG_USEC`; we ping at half that period, as recommended.
    pub fn from_env() -> Self {
        let mut usec = 0u64;
        let ping_interval = sd_notify::watchdog_enabled(false, &mut usec)
            .then(|| Duration::from_micros(usec / 2))
            .filter(|d| !d.is_zero());
        Self {
            ping_interval,
            last_ping: None,
        }
    }

    /// The ping interval, if the watchdog is enabled. A blocking main loop should
    /// bound its idle wait by this so it wakes to ping even when there is no work.
    pub fn ping_interval(&self) -> Option<Duration> {
        self.ping_interval
    }

    /// Notify systemd the service has finished starting (`READY=1`). Required for
    /// `Type=notify` units; a no-op otherwise.
    pub fn notify_ready(&self) {
        let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Ready]);
    }

    /// Send a watchdog keep-alive (`WATCHDOG=1`), rate-limited to the ping
    /// interval so it is safe to call every main-loop iteration. No-op when the
    /// watchdog is disabled.
    pub fn ping(&mut self) {
        let Some(interval) = self.ping_interval else {
            return;
        };
        let now = Instant::now();
        if self
            .last_ping
            .is_none_or(|t| now.duration_since(t) >= interval)
        {
            let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Watchdog]);
            self.last_ping = Some(now);
        }
    }

    /// Set the unit's human-readable status line (`STATUS=`), shown by
    /// `systemctl status`. No-op when not under systemd.
    pub fn set_status(&self, status: &str) {
        let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Status(status)]);
    }
}
