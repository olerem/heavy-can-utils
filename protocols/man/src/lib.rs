// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! MAN proprietary J1939 messages, as observed on a MAN instrument cluster.
//!
//! # Provenance
//!
//! The proprietary tell-tale bit maps in this crate are **not** from any SAE or
//! ISO standard - they are a reverse engineering of MAN's proprietary-B PGNs
//! (0x00FFAx) done by **Mihai Demian** against a real **MAN TGX instrument
//! cluster** (the collector believes the unit is actually a TGA-generation
//! part), published at <https://github.com/mihai-demian/truck>. The mappings
//! (which bit drives which dashboard lamp) are facts about MAN hardware; this
//! crate re-expresses them in Rust with attribution rather than copying the
//! original C. The bit layout has been re-verified against the captured
//! `candump` frames in that repository.
//!
//! That reference project is MIT-licensed (Copyright (c) 2026 Mihai Demian). It
//! is used here purely as a knowledge source - the documented bit meanings and
//! its captured frames - with no source code copied into this crate.
//!
//! Only the fields whose meaning is understood are exposed; the many
//! still-unidentified 2-bit fields are left undecoded.

#![no_std]

pub mod pgn;
pub mod telltales;
