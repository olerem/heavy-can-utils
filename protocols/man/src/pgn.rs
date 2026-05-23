// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! MAN proprietary-B PGNs seen on the instrument-cluster bus.
//!
//! These live in the J1939 proprietary-B range (PDU2, PF = 0xFF), so the PGN
//! includes the group-extension byte and the message is a broadcast.

/// Auxiliary state / body-controller status 1 (0x00FFA1). Fuel-low, reverse
/// gear, emergency-off.
pub const MAN_PGN_65441_AUX_STAT_1: u32 = 65441;
/// Indicator lamps 2 (0x00FFA2). Parking/engine brake, retarder level, PTO,
/// ABS, washer fluid, steering-oil, central-lube, black-ice, ride level.
pub const MAN_PGN_65442_INDICATORS_2: u32 = 65442;
/// Indicator lamps 3 (0x00FFA3). Turn signals, head-lamp beams, prompts.
pub const MAN_PGN_65443_INDICATORS_3: u32 = 65443;
/// Fault indicators 4 (0x00FFA4). ESP failure.
pub const MAN_PGN_65444_FAULTS_4: u32 = 65444;

/// Source address the body controller / central on-board computer (ZBR) uses to
/// broadcast the tell-tale messages above (observed as SA 0x21).
pub const MAN_SA_BODY_CONTROLLER: u8 = 0x21;

/// Source address of the instrument cluster itself (J1939 "Instrument Cluster
/// #1"). It both consumes the messages above and emits its own proprietary.
pub const MAN_SA_INSTRUMENT_CLUSTER: u8 = 0x17;

// --- Cluster-outbound proprietary (SA 0x17). Content NOT yet decoded: both are
// static across every available capture (parked truck, no switches toggled), so
// no bit could be correlated to a function. See docs/man-cluster-outbound.md.
// PGN 65441 is *also* emitted here - reusing MAN_PGN_65441_AUX_STAT_1's number
// but with different content (bytes 2/4/6 non-zero) - so it is a distinct
// message, told apart by source address 0x17 vs the body controller's 0x21.

/// Instrument-cluster proprietary A9 (0x00FFA9), broadcast by the cluster
/// (SA 0x17) at ~0.2 Hz. Field meanings undecoded (static: `53 FF*7`).
pub const MAN_PGN_65449_CLUSTER_A9: u32 = 65449;
