// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared diagnostics: verbosity levels, logger setup, and exit statistics.
//!
//! Every daemon and CLI shares the same four-level verbosity model and prints a
//! per-socket statistics summary on exit (unless quiet). These helpers keep
//! that behaviour identical across all binaries.

use crate::stats::StatsSnapshot;

/// Application verbosity, derived from CLI flags.
///
/// The conventional flag layout is a quiet switch plus a repeatable verbose
/// counter (`-v`, `-vv`):
///
/// | Flags        | Level          | Log filter |
/// |--------------|----------------|------------|
/// | `-q`         | `Quiet`        | `off`      |
/// | (none)       | `Normal`       | `info`     |
/// | `-v`         | `Verbose`      | `debug`    |
/// | `-vv` (or +) | `ExtraVerbose` | `trace`    |
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    /// No logging; no exit statistics.
    Quiet,
    /// Informational logging; prints exit statistics.
    Normal,
    /// Debug logging; prints exit statistics.
    Verbose,
    /// Trace logging; prints exit statistics.
    ExtraVerbose,
}

impl Verbosity {
    /// Build a [`Verbosity`] from a quiet flag and a verbose counter.
    ///
    /// `quiet` takes precedence over `verbose`. `verbose` saturates at the
    /// extra-verbose level.
    pub fn from_flags(quiet: bool, verbose: u8) -> Self {
        if quiet {
            return Verbosity::Quiet;
        }
        match verbose {
            0 => Verbosity::Normal,
            1 => Verbosity::Verbose,
            _ => Verbosity::ExtraVerbose,
        }
    }

    /// The corresponding [`log::LevelFilter`].
    pub fn level_filter(self) -> log::LevelFilter {
        match self {
            Verbosity::Quiet => log::LevelFilter::Off,
            Verbosity::Normal => log::LevelFilter::Info,
            Verbosity::Verbose => log::LevelFilter::Debug,
            Verbosity::ExtraVerbose => log::LevelFilter::Trace,
        }
    }

    /// Whether a non-quiet mode that should print exit statistics is active.
    pub fn prints_stats(self) -> bool {
        !matches!(self, Verbosity::Quiet)
    }
}

/// Initialize the global logger for the given verbosity.
///
/// Idempotent-friendly: if a logger is already installed this is a no-op rather
/// than a panic, so it is safe in tests and re-entrant setups.
pub fn init_logging(verbosity: Verbosity) {
    let _ = env_logger::Builder::new()
        .filter_level(verbosity.level_filter())
        .try_init();
}

/// Print a per-socket statistics summary, one block per socket.
///
/// Intended to be called once on exit when [`Verbosity::prints_stats`] is true.
/// Output goes to stderr so it does not interfere with any data on stdout.
///
/// `app` is the binary name; `sockets` pairs each socket's internal name with a
/// snapshot of its counters.
pub fn print_exit_stats(app: &str, sockets: &[(&str, StatsSnapshot)]) {
    eprintln!("--- {app}: statistics ---");
    if sockets.is_empty() {
        eprintln!("(no sockets)");
        return;
    }
    for (name, s) in sockets {
        eprintln!("[{name}] state={}", s.state.as_str());
        eprintln!(
            "[{name}]   tx_queued={} tx_acks={} tx_aborts={}",
            s.tx_frames_queued, s.tx_acks, s.tx_aborts
        );
        eprintln!(
            "[{name}]   rx_frames={} rx_errors={} rx_aborts={}",
            s.rx_frames, s.rx_errors, s.rx_aborts
        );
        if let Some(errno) = s.last_error {
            eprintln!("[{name}]   last_error=errno {errno}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbosity_from_flags() {
        assert_eq!(Verbosity::from_flags(true, 5), Verbosity::Quiet);
        assert_eq!(Verbosity::from_flags(false, 0), Verbosity::Normal);
        assert_eq!(Verbosity::from_flags(false, 1), Verbosity::Verbose);
        assert_eq!(Verbosity::from_flags(false, 2), Verbosity::ExtraVerbose);
        assert_eq!(Verbosity::from_flags(false, 9), Verbosity::ExtraVerbose);
    }

    #[test]
    fn verbosity_levels() {
        assert_eq!(Verbosity::Quiet.level_filter(), log::LevelFilter::Off);
        assert!(!Verbosity::Quiet.prints_stats());
        assert!(Verbosity::Normal.prints_stats());
    }
}
