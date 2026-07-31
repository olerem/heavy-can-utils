// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! The daemon-side telemetry source: how a CAN emitter daemon obtains its
//! [`TelemetrySnapshot`] each transmit tick.
//!
//! Every daemon holds one [`SnapshotSource`], built once at start-up from the
//! shared `--source` / `--instance` flags, and calls [`sample`](SnapshotSource::sample)
//! per tick. The mode decides where the snapshot comes from:
//!
//! - [`Mode::Standalone`] - compute the scripted working day in-process. Fully self-contained: a
//!   daemon runs alone with no provider daemon.
//! - [`Mode::Provider`] - read the snapshot republished by `hcan-telemetryd` (which may itself be
//!   sourcing a live game). Falls back to the scripted day if that snapshot is missing or stale, so
//!   the cluster never freezes.
//! - [`Mode::Auto`] (default) - use the provider snapshot when a fresh one is present, else the
//!   scripted day. The daemon's source is then implicit in whether the provider daemon is running.
//!
//! In `Provider`/`Auto` mode every daemon reads the *same* republished record, so
//! they all sample one identical frame - coherent by construction, not merely by
//! shared determinism.

use core::time::Duration as CoreDuration;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use crate::snapshot::TelemetrySnapshot;
use crate::wire;

/// Default staleness horizon: a provider snapshot older than this is treated as
/// stale and the scripted fallback takes over.
pub const DEFAULT_STALE_AFTER: Duration = Duration::from_millis(500);

/// Where a daemon sources its telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// In-process scripted working day (no provider daemon).
    Standalone,
    /// Read the provider daemon's snapshot (scripted fallback if absent/stale).
    Provider,
    /// Provider snapshot if fresh, else scripted - the default.
    Auto,
}

impl Mode {
    /// Parse the `--source` value. Empty or `auto` selects [`Mode::Auto`].
    pub fn parse(s: &str) -> io::Result<Self> {
        match s.trim() {
            "" | "auto" => Ok(Mode::Auto),
            "standalone" | "local" | "scripted" => Ok(Mode::Standalone),
            "provider" | "daemon" => Ok(Mode::Provider),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown telemetry source mode '{other}' (want standalone|provider|auto)"),
            )),
        }
    }

    /// A short label for logging.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Standalone => "standalone",
            Mode::Provider => "provider",
            Mode::Auto => "auto",
        }
    }
}

/// A daemon's telemetry source.
pub struct SnapshotSource {
    mode: Mode,
    path: PathBuf,
    stale_after: Duration,
}

impl SnapshotSource {
    /// Build a source from the shared CLI selectors: the `--source` mode value,
    /// the `--instance` name, and an optional explicit `--snapshot-path`. When no
    /// path is given it is derived from the instance
    /// ([`wire::default_snapshot_path`]).
    pub fn from_cli(mode: &str, instance: &str, path: Option<&str>) -> io::Result<Self> {
        let mode = Mode::parse(mode)?;
        let path = path
            .map(PathBuf::from)
            .unwrap_or_else(|| wire::default_snapshot_path(instance));
        Ok(Self {
            mode,
            path,
            stale_after: DEFAULT_STALE_AFTER,
        })
    }

    /// A source with an explicit mode and path (mainly for tests).
    pub fn with_mode(mode: Mode, path: impl Into<PathBuf>) -> Self {
        Self {
            mode,
            path: path.into(),
            stale_after: DEFAULT_STALE_AFTER,
        }
    }

    /// The selected mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// A short description for start-up logging.
    pub fn describe(&self) -> String {
        match self.mode {
            Mode::Standalone => "standalone (in-process scripted day)".to_string(),
            _ => format!(
                "{} (provider snapshot {}, scripted fallback)",
                self.mode.label(),
                self.path.display()
            ),
        }
    }

    /// Sample the current snapshot. `elapsed` drives the scripted day (used
    /// directly in standalone mode, and as the fallback otherwise).
    pub fn sample(&mut self, elapsed: CoreDuration) -> TelemetrySnapshot {
        if self.mode == Mode::Standalone {
            return TelemetrySnapshot::scripted(elapsed);
        }
        match self.read_fresh() {
            Some(snap) => snap,
            None => TelemetrySnapshot::scripted(elapsed),
        }
    }

    /// Read a fresh provider snapshot, or `None` if it is missing, invalid, or
    /// stale. A record with no usable timestamp is accepted (better a live frame
    /// than a fallback); only a positively-too-old record is rejected.
    fn read_fresh(&self) -> Option<TelemetrySnapshot> {
        let decoded = wire::read(&self.path).ok().flatten()?;
        match decoded.age() {
            Some(age) if age > self.stale_after => None,
            _ => Some(decoded.snapshot),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Source;

    #[test]
    fn mode_parsing() {
        assert_eq!(Mode::parse("").ok(), Some(Mode::Auto));
        assert_eq!(Mode::parse("auto").ok(), Some(Mode::Auto));
        assert_eq!(Mode::parse("standalone").ok(), Some(Mode::Standalone));
        assert_eq!(Mode::parse("provider").ok(), Some(Mode::Provider));
        assert!(Mode::parse("bogus").is_err());
    }

    #[test]
    fn standalone_never_reads_the_file() {
        let mut s = SnapshotSource::with_mode(Mode::Standalone, "/dev/shm/does-not-exist");
        let snap = s.sample(CoreDuration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        assert_eq!(snap.source, Source::Scripted);
        assert!(snap.speed_kmh > 0.0);
    }

    #[test]
    fn auto_falls_back_when_no_provider_file() {
        let mut s =
            SnapshotSource::with_mode(Mode::Auto, "/dev/shm/hcan-no-such-instance/telemetry");
        let snap = s.sample(CoreDuration::from_secs_f64(0.0));
        assert_eq!(snap.source, Source::Scripted);
    }

    #[test]
    fn provider_reads_a_published_record() {
        // Publish a record to a temp path, then read it back through the source.
        let dir = std::env::temp_dir().join("hcan-telemetry-test");
        let path = dir.join("telemetry");
        let mut w = wire::SnapshotWriter::new(&path);
        let mut live =
            TelemetrySnapshot::scripted(CoreDuration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        live.source = Source::Scs;
        live.speed_kmh = 87.0;
        w.publish(&live).expect("publish");

        let mut s = SnapshotSource::with_mode(Mode::Provider, &path);
        let got = s.sample(CoreDuration::from_secs_f64(0.0));
        assert_eq!(got.source, Source::Scs);
        assert!((got.speed_kmh - 87.0).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
