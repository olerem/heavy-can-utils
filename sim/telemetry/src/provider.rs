// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! The provider multiplexer: one runtime-selected telemetry backend, with the
//! scripted day as the universal fallback.
//!
//! A daemon builds a [`Provider`] once at start-up from a spec string
//! ([`Provider::from_spec`]) and calls [`snapshot`](Provider::snapshot) each
//! transmit tick. Selecting the source is therefore a runtime choice - a
//! `--telemetry` flag or `HCAN_TELEMETRY` env var - not a separate binary and not
//! a build feature. Adding a new source (a UDP feed, a real sensor, Farming
//! Simulator) is a new [`Backend`] arm; the daemons and the [`TelemetrySnapshot`]
//! do not change.
//!
//! # Live with a scripted floor
//!
//! When a live backend is selected but the game is not running, is paused, or has
//! stopped updating, [`snapshot`](Provider::snapshot) falls back to the scripted
//! day so the cluster keeps showing a coherent truck instead of freezing. The
//! plugin does not clear its shared memory on exit, so "stopped" is detected by
//! the frame's update counter not advancing across [`STALE_READS`] consecutive
//! reads.

use core::time::Duration;
use std::io;

use crate::scs::{DEFAULT_NATIVE_PATH, DEFAULT_SNAP_PATH, ScsReader};
use crate::snapshot::TelemetrySnapshot;

/// Consecutive reads with an unchanged update counter after which a live feed is
/// considered stale and the scripted fallback takes over.
pub const STALE_READS: u32 = 5;

/// A selected telemetry source.
enum Backend {
    /// The scripted working-day timeline.
    Scripted,
    /// A live SCS game feed read from a shared-memory file.
    Scs {
        reader: ScsReader,
        last_time: Option<u64>,
        unchanged: u32,
    },
}

/// A runtime-selected telemetry provider.
pub struct Provider {
    backend: Backend,
}

impl Provider {
    /// The scripted-day provider (no live feed).
    pub fn scripted() -> Self {
        Self {
            backend: Backend::Scripted,
        }
    }

    /// A live SCS provider reading the shared-memory file at `path`.
    pub fn scs(path: impl AsRef<std::path::Path>) -> Self {
        Self {
            backend: Backend::Scs {
                reader: ScsReader::new(path),
                last_time: None,
                unchanged: 0,
            },
        }
    }

    /// Build a provider from a spec string:
    ///
    /// - `""`, `scripted`, `sim` - the scripted day;
    /// - `ets2`, `ats`, `scs`, `auto` - a live SCS feed at the autodetected path
    ///   ([`DEFAULT_SNAP_PATH`] if it exists, else [`DEFAULT_NATIVE_PATH`]);
    /// - an absolute path or `scs:<path>` - a live SCS feed at that file.
    ///
    /// Unknown specs (e.g. a not-yet-implemented `udp:` scheme) are an error so a
    /// typo fails loud instead of silently running scripted.
    pub fn from_spec(spec: &str) -> io::Result<Self> {
        let spec = spec.trim();
        match spec {
            "" | "scripted" | "sim" | "none" => Ok(Self::scripted()),
            "ets2" | "ats" | "scs" | "auto" => Ok(Self::scs(autodetect_scs_path())),
            _ => {
                if let Some(path) = spec.strip_prefix("scs:") {
                    Ok(Self::scs(path))
                } else if spec.starts_with('/') {
                    Ok(Self::scs(spec))
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unknown telemetry source '{spec}'"),
                    ))
                }
            }
        }
    }

    /// A short description of the selected backend for start-up logging.
    pub fn describe(&self) -> String {
        match &self.backend {
            Backend::Scripted => "scripted working-day timeline".to_string(),
            Backend::Scs { reader, .. } => format!("live SCS feed at {}", reader.path().display()),
        }
    }

    /// Sample the current snapshot. `elapsed` drives the scripted timeline (and
    /// the fallback); a live backend ignores it except when falling back.
    pub fn snapshot(&mut self, elapsed: Duration) -> TelemetrySnapshot {
        match &mut self.backend {
            Backend::Scripted => TelemetrySnapshot::scripted(elapsed),
            Backend::Scs {
                reader,
                last_time,
                unchanged,
            } => match reader.read() {
                Ok(Some(raw)) if raw.is_live() && !raw.paused => {
                    let advanced = *last_time != Some(raw.time);
                    if advanced {
                        *unchanged = 0;
                    } else {
                        *unchanged = unchanged.saturating_add(1);
                    }
                    *last_time = Some(raw.time);
                    if *unchanged >= STALE_READS {
                        TelemetrySnapshot::scripted(elapsed)
                    } else {
                        TelemetrySnapshot::from_scs(&raw)
                    }
                }
                _ => {
                    // No frame, paused, or not a known game: hold the scripted day.
                    *unchanged = unchanged.saturating_add(1);
                    TelemetrySnapshot::scripted(elapsed)
                }
            },
        }
    }
}

/// Autodetect the SCS shared-memory path: prefer the snap-confined location
/// (Ubuntu's `steam` snap) if it is present, else the native path.
fn autodetect_scs_path() -> &'static str {
    if std::path::Path::new(DEFAULT_SNAP_PATH).exists() {
        DEFAULT_SNAP_PATH
    } else {
        DEFAULT_NATIVE_PATH
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Source;

    #[test]
    fn spec_selects_the_backend() {
        assert!(matches!(
            Provider::from_spec("scripted").map(|p| p.backend),
            Ok(Backend::Scripted)
        ));
        assert!(matches!(
            Provider::from_spec("").map(|p| p.backend),
            Ok(Backend::Scripted)
        ));
        assert!(matches!(
            Provider::from_spec("/dev/shm/x").map(|p| p.backend),
            Ok(Backend::Scs { .. })
        ));
        assert!(matches!(
            Provider::from_spec("scs:/tmp/y").map(|p| p.backend),
            Ok(Backend::Scs { .. })
        ));
        assert!(Provider::from_spec("udp:127.0.0.1:1").is_err());
        assert!(Provider::from_spec("nonsense").is_err());
    }

    #[test]
    fn missing_live_file_falls_back_to_scripted() {
        // A path that does not exist -> read() errors -> scripted floor.
        let mut p = Provider::scs("/dev/shm/definitely-not-here-SCSTelemetry");
        let s = p.snapshot(Duration::from_secs_f64(0.0));
        assert_eq!(s.source, Source::Scripted);
    }

    #[test]
    fn scripted_backend_yields_scripted_snapshots() {
        let mut p = Provider::scripted();
        let s = p.snapshot(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        assert_eq!(s.source, Source::Scripted);
        assert!(s.speed_kmh > 0.0);
    }
}
