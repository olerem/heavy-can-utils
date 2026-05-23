#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Shared async daemon skeleton for `heavy-can-utils`.
//!
//! Every J1939 daemon - whether a one-way emulation emitter or a full
//! functional component that also receives, responds to requests, runs a state
//! machine and talks to local IPC - shares the same control-flow shape:
//!
//! * one or more periodic transmit cadences (timers),
//! * an inbound CAN receive path,
//! * graceful shutdown on `SIGINT` / `SIGTERM`.
//!
//! This crate factors that shape into a single, reactor-correct
//! [`tokio::select!`] loop driven by [`run`]. A daemon implements the
//! [`Component`] trait and gets, for free:
//!
//! * non-blocking CAN I/O via [`AsyncJ1939Socket`](heavy_can_core::j1939_async::AsyncJ1939Socket)
//!   (no `spawn_blocking` reader threads, no blocking the runtime),
//! * arbitrary numbers of independent timers,
//! * deterministic single-threaded state (no `Arc<Mutex<_>>` needed for the component's own state),
//! * clean shutdown that lets the component yield its address / emit a final frame before exiting.
//!
//! ## Growing a daemon
//!
//! A pure emitter implements only [`Component::on_tick`]. To turn it into a
//! functional component, add receive handling in [`Component::on_rx`] and, if
//! it must release network state on exit, [`Component::on_shutdown`]. The
//! control loop does not change.

use std::time::{Duration, Instant};

use anyhow::Result;
use async_trait::async_trait;
// Re-export the shared statistics and diagnostics types so daemons only need to
// depend on the skeleton crate.
pub use heavy_can_core::diag;
use heavy_can_core::diag::{Verbosity, print_exit_stats};
use heavy_can_core::j1939_async::AsyncJ1939Socket;
use heavy_can_core::j1939_socket::{J1939Addr, J1939TransferEvent};
use heavy_can_core::stats::StatsSnapshot;
pub use heavy_can_core::stats::{LinkState, StatsSnapshot as LinkStats};
use heavy_can_core::watchdog::Watchdog;
use tokio::time::{Interval, MissedTickBehavior, interval};

pub mod supervisor;
pub use supervisor::{Worker, supervise};

/// Maximum CAN datagram size we are prepared to receive (covers J1939/ISO-TP
/// reassembled payloads up to the ETP limit).
const RX_BUF_LEN: usize = 1785;

/// Minimum interval between repeated I/O-error log lines, so a persistent fault
/// (interface down, bus-off) at a 50 ms cadence does not flood the log.
const ERROR_LOG_THROTTLE: Duration = Duration::from_secs(1);

/// Interval between periodic per-socket statistics summaries, emitted at debug
/// level (i.e. only in verbose / extra-verbose modes).
const STATS_SUMMARY_INTERVAL: Duration = Duration::from_secs(10);

/// Rate-limited error logger: emits at most one line per [`ERROR_LOG_THROTTLE`]
/// window, counting suppressed occurrences.
#[derive(Default)]
struct ErrorThrottle {
    last_logged: Option<Instant>,
    suppressed: u64,
}

impl ErrorThrottle {
    fn log(&mut self, msg: std::fmt::Arguments<'_>) {
        let now = Instant::now();
        let due = self
            .last_logged
            .is_none_or(|t| now.duration_since(t) >= ERROR_LOG_THROTTLE);
        if due {
            if self.suppressed > 0 {
                log::error!("{} ({} similar suppressed)", msg, self.suppressed);
            } else {
                log::error!("{}", msg);
            }
            self.last_logged = Some(now);
            self.suppressed = 0;
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
        }
    }
}

/// A periodic cadence registered with the [`run`] driver.
///
/// `id` is an opaque marker handed back to [`Component::on_tick`] so a
/// component with several timers can tell them apart. Components typically use
/// a small `enum cast to usize`, or plain integer constants.
pub struct Timer {
    /// Caller-defined identifier echoed back in [`Component::on_tick`].
    pub id: usize,
    /// Period between ticks.
    pub period: Duration,
}

impl Timer {
    /// Convenience constructor.
    pub fn new(id: usize, period: Duration) -> Self {
        Self { id, period }
    }
}

/// A `heavy-can-utils` daemon component.
///
/// Implementors own their state directly (the driver runs single-threaded, so
/// `&mut self` access in the callbacks is exclusive and lock-free). All
/// callbacks may transmit by calling `socket.send(..).await`.
#[async_trait]
pub trait Component: Send {
    /// The set of periodic timers this component wants. May be empty (a pure
    /// receiver) or contain several entries (multiple PGN cadences).
    ///
    /// Called once, before the loop starts.
    fn timers(&self) -> Vec<Timer> {
        Vec::new()
    }

    /// Whether the component cares about inbound frames. When `false` the
    /// driver does not arm a receive arm at all (pure emitter). Defaults to
    /// `true`.
    fn wants_rx(&self) -> bool {
        true
    }

    /// Whether the component wants per-transfer delivery status from the kernel
    /// error queue (TX ack/abort, RX rts/abort).
    ///
    /// Defaults to `false`: periodic broadcast emitters do not need per-frame
    /// status (the next cycle supersedes the last, and broadcasts are not
    /// acknowledged on the wire). Functional components that send *addressed*
    /// or *consequential* transfers (request/response, commanded address,
    /// TP/ETP diagnostics) should return `true` and react in
    /// [`Component::on_transfer_event`]. When enabled, the driver calls
    /// [`J1939Socket::set_errqueue(true)`](heavy_can_core::j1939_socket::J1939Socket::set_errqueue)
    /// and arms an error-queue `select!` arm.
    fn wants_errqueue(&self) -> bool {
        false
    }

    /// Called for each transfer-status event from the error queue. Only invoked
    /// when [`Component::wants_errqueue`] returns `true`.
    ///
    /// The driver has already updated `stats` (aborts/acks counters) and logged
    /// aborts (rate-limited) before this is called; override to take action
    /// (retry, advance a state machine, surface over IPC).
    async fn on_transfer_event(
        &mut self,
        _event: J1939TransferEvent,
        _stats: &StatsSnapshot,
        _socket: &AsyncJ1939Socket,
    ) -> Result<()> {
        Ok(())
    }

    /// Called once after the socket is registered, before the first tick.
    /// Use it for any startup transmission (e.g. an initial request).
    async fn on_start(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        Ok(())
    }

    /// Called whenever the timer identified by `timer_id` fires.
    async fn on_tick(&mut self, _timer_id: usize, _socket: &AsyncJ1939Socket) -> Result<()> {
        Ok(())
    }

    /// Called for every received datagram. `buf[..len]` is the payload and
    /// `peer` carries the source address / PGN.
    async fn on_rx(
        &mut self,
        _peer: &J1939Addr,
        _buf: &[u8],
        _len: usize,
        _socket: &AsyncJ1939Socket,
    ) -> Result<()> {
        Ok(())
    }

    /// Called once when a shutdown signal is received, before the process
    /// exits. Use it to yield an address or emit a final frame.
    async fn on_shutdown(&mut self, _socket: &AsyncJ1939Socket) -> Result<()> {
        Ok(())
    }
}

/// Configuration for the [`run`] driver.
#[derive(Debug, Clone)]
pub struct RunConfig {
    /// Binary name, used as the heading of the exit-statistics summary.
    pub app_name: String,
    /// Application verbosity. Controls whether exit statistics are printed.
    pub verbosity: Verbosity,
}

impl RunConfig {
    /// Convenience constructor.
    pub fn new(app_name: impl Into<String>, verbosity: Verbosity) -> Self {
        Self {
            app_name: app_name.into(),
            verbosity,
        }
    }
}

/// Drive a [`Component`] to completion on the current tokio runtime.
///
/// The provided `socket` must already be configured and bound. `run` owns the
/// event loop until a shutdown signal (`SIGINT`/`SIGTERM`) arrives, at which
/// point [`Component::on_shutdown`] is invoked. On exit, unless the configured
/// verbosity is quiet, a per-socket statistics summary is printed.
///
/// Errors returned from [`Component::on_tick`] / [`Component::on_rx`] are
/// logged and the loop continues; this matches the daemons' existing
/// "retry on next tick" robustness contract. Only fatal setup failures (signal
/// registration) propagate as `Err`.
///
/// For daemons with a single socket. Multi-socket daemons drive their own
/// workers but should still surface stats via [`heavy_can_core::diag::print_exit_stats`].
// The body is a flat setup + one `tokio::select!` loop with single-line arms; its
// real branching is low. `clippy::cognitive_complexity` scores it high only because
// the 7-arm `select!` macro expands into a large poll/match block (a 4-arm select!
// like `supervise` stays under the threshold). Contorting the loop to satisfy the
// metric would reduce, not improve, readability, so we allow it here.
#[allow(clippy::cognitive_complexity)]
pub async fn run<C: Component>(
    mut component: C,
    socket: AsyncJ1939Socket,
    config: RunConfig,
) -> Result<()> {
    let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    let mut timers = build_timers(component.timers());

    let wants_rx = component.wants_rx();
    let wants_errqueue = component.wants_errqueue();
    if wants_errqueue {
        socket.get_ref().set_errqueue(true)?;
        log::debug!("[{}] error queue enabled", socket.name());
    }

    log::debug!(
        "{}: driving '{}' with {} timer(s), rx={}, errqueue={}",
        config.app_name,
        socket.name(),
        timers.len(),
        wants_rx,
        wants_errqueue
    );

    let mut rx_buf = vec![0u8; RX_BUF_LEN];

    // Rate-limited loggers; the per-socket counters themselves live in the
    // socket (`AsyncJ1939Socket::stats`).
    let mut rx_err_throttle = ErrorThrottle::default();
    let mut abort_throttle = ErrorThrottle::default();

    // Periodic stats summary, emitted at debug level (verbose mode). Independent
    // of the component's own timers.
    let mut stats_tick = interval(STATS_SUMMARY_INTERVAL);
    stats_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Skip the immediate first tick so we don't log an all-zero summary at start.
    stats_tick.tick().await;

    component.on_start(&socket).await?;

    // systemd readiness + watchdog. No-ops when not run under systemd; the ping
    // timer only fires when WatchdogSec= is set, and its arm sits high in the
    // biased select! so a busy RX can't starve the pings.
    let mut watchdog = Watchdog::from_env();
    let mut wd_timer = watchdog.ping_interval().map(|iv| {
        let mut t = interval(iv);
        t.set_missed_tick_behavior(MissedTickBehavior::Skip);
        t.reset(); // don't fire an immediate first tick
        t
    });
    watchdog.notify_ready();

    loop {
        // Find the timer whose next deadline is soonest. We poll all timers
        // plus the RX, error-queue and signal arms in one select! pass.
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

            timer_id = next_tick(&mut timers) => {
                if let Err(e) = component.on_tick(timer_id, &socket).await {
                    log::warn!("on_tick({}) error: {}", timer_id, e);
                }
            }

            _ = stats_tick.tick(), if log::log_enabled!(log::Level::Debug) => {
                log_stats_summary(&socket);
            }

            rx = recv_if(wants_rx, &socket, &mut rx_buf) => {
                dispatch_rx(rx, &mut component, &socket, &rx_buf, &mut rx_err_throttle).await;
            }

            ev = recv_event_if(wants_errqueue, &socket) => {
                dispatch_transfer_event(ev, &mut component, &socket, &mut abort_throttle).await;
            }
        }
    }

    component.on_shutdown(&socket).await?;

    if config.verbosity.prints_stats() {
        print_exit_stats(
            &config.app_name,
            &[(socket.name(), socket.stats_snapshot())],
        );
    }

    Ok(())
}

/// Build the per-component interval timers from their specs.
///
/// Periodic CAN cadences must not "catch up" with a burst of ticks after a
/// stall, so each interval emits at most one tick per real period.
fn build_timers(specs: Vec<Timer>) -> Vec<(usize, Interval)> {
    specs
        .into_iter()
        .map(|t| {
            let mut iv = interval(t.period);
            iv.set_missed_tick_behavior(MissedTickBehavior::Skip);
            (t.id, iv)
        })
        .collect()
}

/// Emit the periodic per-socket statistics summary (debug level).
fn log_stats_summary(socket: &AsyncJ1939Socket) {
    let s = socket.stats_snapshot();
    log::debug!(
        "[{}] stats: state={} tx_queued={} tx_acks={} tx_aborts={} rx={} rx_errors={} rx_aborts={}",
        socket.name(),
        s.state.as_str(),
        s.tx_frames_queued,
        s.tx_acks,
        s.tx_aborts,
        s.rx_frames,
        s.rx_errors,
        s.rx_aborts
    );
}

/// RX select! arm: dispatch a received frame to the component, or log a
/// rate-limited recv error. Counters are updated inside the socket.
async fn dispatch_rx<C: Component>(
    rx: std::io::Result<(usize, J1939Addr)>,
    component: &mut C,
    socket: &AsyncJ1939Socket,
    rx_buf: &[u8],
    throttle: &mut ErrorThrottle,
) {
    match rx {
        Ok((len, peer)) => {
            if let Err(e) = component.on_rx(&peer, rx_buf, len, socket).await {
                log::warn!("on_rx error: {}", e);
            }
        }
        Err(e) => throttle.log(format_args!("CAN recv error: {}", e)),
    }
}

/// Error-queue select! arm: log the transfer event and hand it (with a fresh
/// stats snapshot) to the component, or log a rate-limited errqueue error.
async fn dispatch_transfer_event<C: Component>(
    ev: std::io::Result<J1939TransferEvent>,
    component: &mut C,
    socket: &AsyncJ1939Socket,
    throttle: &mut ErrorThrottle,
) {
    match ev {
        Ok(event) => {
            log_transfer_event(event, throttle);
            let snapshot = socket.stats_snapshot();
            if let Err(e) = component.on_transfer_event(event, &snapshot, socket).await {
                log::warn!("on_transfer_event error: {}", e);
            }
        }
        Err(e) => throttle.log(format_args!("errqueue recv error: {}", e)),
    }
}

/// Emit a rate-limited log line for transfer aborts (the socket has already
/// folded the event into its counters).
fn log_transfer_event(event: J1939TransferEvent, abort_throttle: &mut ErrorThrottle) {
    match event {
        J1939TransferEvent::TxAbort { tskey, errno } => {
            abort_throttle.log(format_args!(
                "J1939 TX transfer aborted (tskey={}, errno={})",
                tskey, errno
            ));
        }
        J1939TransferEvent::RxAbort { errno } => {
            abort_throttle.log(format_args!("J1939 RX transfer aborted (errno={})", errno));
        }
        _ => {
            log::trace!("J1939 transfer event: {:?}", event);
        }
    }
}

/// Await the next watchdog ping deadline. When the watchdog is disabled the
/// future never resolves, leaving the other arms to drive the loop.
async fn wd_tick(timer: &mut Option<Interval>) {
    match timer {
        Some(t) => {
            t.tick().await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// Await the next firing timer among the registered set, returning its id.
///
/// If no timers are registered this future never resolves, leaving the RX and
/// signal arms to drive the loop.
///
/// `Interval::tick()` is cancellation-safe: polling the losing timers and
/// dropping them at the end of the `select!` pass does not lose their
/// deadlines, so racing the set afresh each iteration is correct.
async fn next_tick(timers: &mut [(usize, tokio::time::Interval)]) -> usize {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct NextTick<'a> {
        timers: &'a mut [(usize, tokio::time::Interval)],
    }

    impl Future for NextTick<'_> {
        type Output = usize;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<usize> {
            for (id, iv) in self.timers.iter_mut() {
                if iv.poll_tick(cx).is_ready() {
                    return Poll::Ready(*id);
                }
            }
            Poll::Pending
        }
    }

    if timers.is_empty() {
        // Never resolves; other select! arms remain active.
        std::future::pending::<usize>().await
    } else {
        NextTick { timers }.await
    }
}

/// Receive arm: only active when the component wants RX, otherwise pends
/// forever so it never wins the `select!`.
async fn recv_if(
    wants_rx: bool,
    socket: &AsyncJ1939Socket,
    buf: &mut [u8],
) -> std::io::Result<(usize, J1939Addr)> {
    if !wants_rx {
        std::future::pending::<()>().await;
    }
    socket.recv(buf).await
}

/// Error-queue arm: only active when the component opted into transfer status,
/// otherwise pends forever so it never wins the `select!`.
async fn recv_event_if(
    wants_errqueue: bool,
    socket: &AsyncJ1939Socket,
) -> std::io::Result<J1939TransferEvent> {
    if !wants_errqueue {
        std::future::pending::<()>().await;
    }
    socket.recv_transfer_event().await
}
