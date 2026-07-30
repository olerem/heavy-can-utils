#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Live telemetry feed for the simulator daemons.
//!
//! The simulator's plant models and [`scenario`] produce a coherent truck as a
//! pure function of elapsed time (the "scripted day"). This crate adds a second
//! way to source that same coherent state: a *live* feed from a running game.
//! Both funnel through one provider-neutral [`TelemetrySnapshot`], so a daemon
//! reads the same shape whether the numbers come from the scripted timeline or a
//! game, and the choice is made at run time.
//!
//! - [`scs`] decodes the shared-memory file written by the community `scs-sdk-plugin` for Euro
//!   Truck Simulator 2 / American Truck Simulator (a MAN TGX cluster is the target, but the feed is
//!   truck-independent) - the safe way, by fixed little-endian offsets, no `unsafe`.
//! - [`snapshot`] is the cluster-terms [`TelemetrySnapshot`] every backend maps onto, plus the
//!   scripted-day mapping.
//! - [`provider`] is the runtime multiplexer: [`Provider::from_spec`] picks the backend, and the
//!   scripted day is the universal fallback.
//!
//! Because the feed is a plain tmpfs file, each daemon reads it directly - there
//! is no central ingest process - which keeps the existing "every daemon derives
//! its own coherent state from one shared source" design.

pub mod consumer;
pub mod provider;
pub mod scs;
pub mod snapshot;
pub mod wire;

pub use consumer::{Mode, SnapshotSource};
pub use provider::Provider;
pub use scs::{ScsRaw, ScsReader};
pub use snapshot::{Source, TelemetrySnapshot};
pub use wire::{SnapshotWriter, default_snapshot_path};
