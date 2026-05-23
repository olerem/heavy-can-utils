// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Multi-worker supervision for daemons that run several independent async
//! workers (e.g. a gateway with multiple bridge/translate routes), rather than
//! a single [`Component`](crate::Component) loop.
//!
//! [`supervise`] owns a [`JoinSet`] of named workers and a `tokio::select!`
//! over:
//! * the join set - a worker finishing (Ok or Err) is logged; when *all* workers have exited, the
//!   supervisor returns;
//! * `SIGINT`/`SIGTERM` - aborts the remaining workers and returns cleanly.
//!
//! This replaces the "spawn-and-drop-the-handle + `sleep(forever)` keep-alive"
//! anti-pattern with real supervision and graceful shutdown.

use std::future::Future;
use std::pin::Pin;

use anyhow::Result;
use heavy_can_core::watchdog::Watchdog;
use tokio::task::JoinSet;
use tokio::time::{MissedTickBehavior, interval};

use crate::wd_tick;

/// A named, long-running worker future returning `Result<()>`.
///
/// The name is used in supervision log lines so a failing worker can be
/// identified.
pub struct Worker {
    /// Human-readable worker name (e.g. `"bridge:vcan-pt->vcan-iso"`).
    pub name: String,
    /// The worker's future. Typically an infinite loop that only returns on a
    /// fatal error.
    pub future: Pin<Box<dyn Future<Output = Result<()>> + Send>>,
}

impl Worker {
    /// Build a worker from a name and a future.
    pub fn new<F>(name: impl Into<String>, future: F) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        Self {
            name: name.into(),
            future: Box::pin(future),
        }
    }
}

/// Run a set of named workers until they all exit or a shutdown signal arrives.
///
/// * A worker returning `Ok(())` is logged at info; returning `Err` at error. The other workers
///   keep running.
/// * When the last worker exits, `supervise` returns `Ok(())`.
/// * On `SIGINT`/`SIGTERM`, the remaining workers are aborted and `supervise` returns `Ok(())`.
///
/// Only fatal setup failures (signal registration) propagate as `Err`.
pub async fn supervise(workers: Vec<Worker>, app_name: &str) -> Result<()> {
    let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    if workers.is_empty() {
        log::warn!("{}: no workers configured, nothing to do", app_name);
        return Ok(());
    }

    let mut set: JoinSet<()> = JoinSet::new();
    for w in workers {
        let name = w.name;
        let fut = w.future;
        set.spawn(async move {
            match fut.await {
                Ok(()) => log::info!("worker '{}' exited", name),
                Err(e) => log::error!("worker '{}' failed: {}", name, e),
            }
        });
    }

    log::debug!("{}: supervising {} worker(s)", app_name, set.len());

    // systemd readiness + watchdog. No-ops when not run under systemd; the ping
    // arm sits high in the biased select! so busy workers can't starve it.
    let mut watchdog = Watchdog::from_env();
    let mut wd_timer = watchdog.ping_interval().map(|iv| {
        let mut t = interval(iv);
        t.set_missed_tick_behavior(MissedTickBehavior::Skip);
        t.reset();
        t
    });
    watchdog.notify_ready();

    loop {
        tokio::select! {
            biased;

            _ = sigint.recv() => {
                log::info!("Received SIGINT, shutting down");
                break;
            }
            _ = sigterm.recv() => {
                log::info!("Received SIGTERM, shutting down");
                break;
            }

            _ = wd_tick(&mut wd_timer) => {
                watchdog.ping();
            }

            joined = set.join_next() => {
                if all_workers_exited(joined, &set, app_name) {
                    break;
                }
            }
        }
    }

    // Abort any remaining workers and wait for them to unwind.
    set.shutdown().await;
    Ok(())
}

/// Decide whether the supervisor should stop after one `join_next()` outcome.
///
/// A worker result was already logged in its wrapper; a task-level join error
/// (panic/cancel) is logged here. Returns `true` when the last worker has exited
/// (or the set drained), i.e. the supervisor should break.
fn all_workers_exited(
    joined: Option<Result<(), tokio::task::JoinError>>,
    set: &JoinSet<()>,
    app_name: &str,
) -> bool {
    match joined {
        // A worker task completed. If that was the last one, we are done.
        Some(Ok(())) => {
            let done = set.is_empty();
            if done {
                log::info!("{}: all workers have exited", app_name);
            }
            done
        }
        // The task itself panicked / was cancelled.
        Some(Err(e)) => {
            log::error!("{}: worker task join error: {}", app_name, e);
            set.is_empty()
        }
        None => true, // Set drained.
    }
}
