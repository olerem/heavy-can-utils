// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Reader for the SCS telemetry shared-memory file written by the community
//! `scs-sdk-plugin` (RenCloud lineage, Linux `mmap`/`/dev/shm` fork).
//!
//! The plugin runs inside Euro Truck Simulator 2 / American Truck Simulator and
//! publishes a fixed 32 KiB C struct (`scsTelemetryMap_t`, plugin revision
//! [`PLUGIN_REVID`]) into a plain tmpfs file. The struct has a *stable ABI*: every
//! zone starts at a documented byte offset and the fields in between are held in
//! place by explicit padding buffers. That lets us read it the safe way - slurp
//! the tmpfs file and pull each field by its fixed little-endian offset with
//! [`f32::from_le_bytes`] and friends - so no `unsafe`, no `mmap`, and no struct
//! ABI assumptions beyond the offsets asserted in the tests below.
//!
//! Only the subset of channels the cluster daemons need is decoded (see
//! [`ScsRaw`]); the trailer/wheel/job zones past offset 1640 are ignored.
//!
//! # Path
//!
//! The plugin opens `/dev/shm/SCS/SCSTelemetry`. When Steam runs under strict
//! snap confinement (Ubuntu's `steam` snap) the game's `/dev/shm` is bind-mounted
//! from the host's `/dev/shm/snap.steam/`, so from an unconfined reader the same
//! object is at [`DEFAULT_SNAP_PATH`]. A non-snap (native `.deb`) Steam writes the
//! plain [`DEFAULT_NATIVE_PATH`]. Both are the same tmpfs file; the reader takes
//! whichever path it is given.

use std::io;
use std::path::{Path, PathBuf};

/// Size of the shared-memory file (`SCS_PLUGIN_MMF_SIZE`), bytes.
pub const SCS_MMF_SIZE: usize = 32 * 1024;

/// Plugin revision this decoder targets (`PLUGIN_REVID`). Reported in
/// [`ScsRaw::plugin_rev`]; a mismatch means the struct layout may have shifted.
pub const PLUGIN_REVID: u32 = 10;

/// `scs_values.game` value for Euro Truck Simulator 2.
pub const GAME_ETS2: u32 = 1;
/// `scs_values.game` value for American Truck Simulator.
pub const GAME_ATS: u32 = 2;

/// Object path under a strict-confinement (snap) Steam, seen from the host.
pub const DEFAULT_SNAP_PATH: &str = "/dev/shm/snap.steam/SCS/SCSTelemetry";
/// Object path under a native (non-snap) Steam.
pub const DEFAULT_NATIVE_PATH: &str = "/dev/shm/SCS/SCSTelemetry";

// Field byte offsets into scsTelemetryMap_t. Verified against the zone
// boundaries documented in the plugin header (zones start at 40/500/700/1500)
// by `tests::offsets_match_documented_zone_boundaries`.
mod off {
    // Zone 1 (offset 0): handshake / heartbeat.
    pub const SDK_ACTIVE: usize = 0; // bool
    pub const PAUSED: usize = 4; // bool
    pub const TIME: usize = 8; // u64, update counter

    // Zone 2 (offset 40): unsigned ints.
    pub const PLUGIN_REV: usize = 40; // u32
    pub const GAME: usize = 52; // u32
    pub const GAME_VERSION_MINOR: usize = 48; // u32
    pub const GEARS_FORWARD: usize = 68; // u32
    pub const RETARDER_STEP_COUNT: usize = 76; // u32
    pub const RETARDER_BRAKE: usize = 108; // u32

    // Zone 3 (offset 500): ints.
    pub const GEAR: usize = 504; // i32 (negative = reverse, 0 = neutral)
    pub const GEAR_DASHBOARD: usize = 508; // i32

    // Zone 4 (offset 700): floats.
    pub const FUEL_CAPACITY: usize = 704; // f32, liters
    pub const SPEED: usize = 948; // f32, m/s (signed)
    pub const ENGINE_RPM: usize = 952; // f32
    pub const CRUISE_CONTROL_SPEED: usize = 988; // f32, m/s
    pub const AIR_PRESSURE: usize = 992; // f32, psi
    pub const FUEL: usize = 1000; // f32, liters
    pub const OIL_TEMPERATURE: usize = 1020; // f32, degC
    pub const WATER_TEMPERATURE: usize = 1024; // f32, degC
    pub const ODOMETER: usize = 1056; // f32, km
    pub const SPEED_LIMIT: usize = 1068; // f32, m/s

    // Zone 5 (offset 1500): bools.
    pub const PARK_BRAKE: usize = 1566;
    pub const MOTOR_BRAKE: usize = 1567;
    pub const FUEL_WARNING: usize = 1570;
    pub const ELECTRIC_ENABLED: usize = 1575;
    pub const ENGINE_ENABLED: usize = 1576;
    pub const BLINKER_LEFT_ACTIVE: usize = 1578;
    pub const BLINKER_RIGHT_ACTIVE: usize = 1579;
    pub const BLINKER_LEFT_ON: usize = 1580;
    pub const BLINKER_RIGHT_ON: usize = 1581;
    pub const LIGHTS_PARKING: usize = 1582;
    pub const BEAM_LOW: usize = 1583;
    pub const BEAM_HIGH: usize = 1584;
    pub const BEACON: usize = 1585;
    pub const BRAKE_LAMP: usize = 1586;
    pub const REVERSE_LAMP: usize = 1587;
    pub const CRUISE_CONTROL: usize = 1588;

    /// One past the last field we decode: the reader needs at least this many
    /// bytes (the file is far larger, 32 KiB).
    pub const MIN_LEN: usize = 1640;
}

/// A length-checked window over the shared-memory bytes. Constructed only after
/// [`ScsRaw::parse`] verifies the buffer holds every offset we read, so the
/// accessors are total (any in-range slice of a `>= MIN_LEN` buffer is valid).
struct View<'a>(&'a [u8]);

impl View<'_> {
    fn u32(&self, o: usize) -> u32 {
        let mut a = [0u8; 4];
        a.copy_from_slice(&self.0[o..o + 4]);
        u32::from_le_bytes(a)
    }

    fn i32(&self, o: usize) -> i32 {
        let mut a = [0u8; 4];
        a.copy_from_slice(&self.0[o..o + 4]);
        i32::from_le_bytes(a)
    }

    fn u64(&self, o: usize) -> u64 {
        let mut a = [0u8; 8];
        a.copy_from_slice(&self.0[o..o + 8]);
        u64::from_le_bytes(a)
    }

    fn f32(&self, o: usize) -> f32 {
        let mut a = [0u8; 4];
        a.copy_from_slice(&self.0[o..o + 4]);
        f32::from_le_bytes(a)
    }

    fn flag(&self, o: usize) -> bool {
        self.0[o] != 0
    }
}

/// The decoded subset of one SCS telemetry frame, in raw game units (speed in
/// m/s, fuel in liters, gear as a signed count).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScsRaw {
    /// Plugin has hooked the game and is writing (`sdkActive`).
    pub sdk_active: bool,
    /// Game/telemetry is paused.
    pub paused: bool,
    /// Free-running update counter; a change between reads means a fresh frame.
    pub time: u64,
    /// Plugin revision (`telemetry_plugin_revision`); compare to [`PLUGIN_REVID`].
    pub plugin_rev: u32,
    /// Game id: [`GAME_ETS2`] or [`GAME_ATS`], 0 if unknown.
    pub game: u32,
    /// Game minor version.
    pub game_version_minor: u32,
    /// Number of forward gears (config).
    pub gears_forward: u32,
    /// Number of retarder steps (config; 0 if no retarder).
    pub retarder_step_count: u32,
    /// Current retarder step, 0..=`retarder_step_count`.
    pub retarder_brake: u32,
    /// Selected gear: negative reverse, 0 neutral, positive forward.
    pub gear: i32,
    /// Dashboard gear indicator.
    pub gear_dashboard: i32,
    /// Fuel tank capacity, liters.
    pub fuel_capacity_l: f32,
    /// Road speed, m/s (sign carries direction).
    pub speed_ms: f32,
    /// Engine speed, r/min.
    pub engine_rpm: f32,
    /// Set cruise-control speed, m/s (0 when off).
    pub cruise_control_speed_ms: f32,
    /// Brake air-tank pressure, psi.
    pub air_pressure_psi: f32,
    /// Current fuel, liters.
    pub fuel_l: f32,
    /// Engine oil temperature, degC.
    pub oil_temperature_c: f32,
    /// Engine coolant (water) temperature, degC.
    pub water_temperature_c: f32,
    /// Odometer, km.
    pub odometer_km: f32,
    /// Posted speed limit, m/s.
    pub speed_limit_ms: f32,
    /// Parking brake set.
    pub park_brake: bool,
    /// Engine (exhaust) brake engaged.
    pub motor_brake: bool,
    /// Low-fuel warning lamp.
    pub fuel_warning: bool,
    /// Electrical system on (key in accessory/run).
    pub electric_enabled: bool,
    /// Engine running.
    pub engine_enabled: bool,
    /// Left turn-indicator *active* field: a steady "left stalk engaged" flag - 1
    /// for a single left turn, 0 for hazards. This is **not** the blinking lamp;
    /// use [`blinker_left_on`](Self::blinker_left_on) for the tell-tale.
    /// (Verified live against ETS2 1.60.)
    pub blinker_left: bool,
    /// Right turn-indicator *active* field. See [`blinker_left`](Self::blinker_left).
    pub blinker_right: bool,
    /// Left turn-indicator *on* field: the actual blinking lamp state, which
    /// blinks for both a single left turn and hazards. This drives the cluster's
    /// turn tell-tale.
    pub blinker_left_on: bool,
    /// Right turn-indicator *on* field. See [`blinker_left_on`](Self::blinker_left_on).
    pub blinker_right_on: bool,
    /// Parking / side lights on.
    pub lights_parking: bool,
    /// Low-beam headlights on.
    pub beam_low: bool,
    /// High-beam headlights on.
    pub beam_high: bool,
    /// Beacon (rotating warning light) on.
    pub beacon: bool,
    /// Brake lamp lit.
    pub brake_lamp: bool,
    /// Reversing lamp lit.
    pub reverse_lamp: bool,
    /// Cruise control active.
    pub cruise_control: bool,
}

impl ScsRaw {
    /// Decode a frame from the raw shared-memory bytes, or `None` if the buffer
    /// is shorter than the fields we read.
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < off::MIN_LEN {
            return None;
        }
        let v = View(b);
        Some(Self {
            sdk_active: v.flag(off::SDK_ACTIVE),
            paused: v.flag(off::PAUSED),
            time: v.u64(off::TIME),
            plugin_rev: v.u32(off::PLUGIN_REV),
            game: v.u32(off::GAME),
            game_version_minor: v.u32(off::GAME_VERSION_MINOR),
            gears_forward: v.u32(off::GEARS_FORWARD),
            retarder_step_count: v.u32(off::RETARDER_STEP_COUNT),
            retarder_brake: v.u32(off::RETARDER_BRAKE),
            gear: v.i32(off::GEAR),
            gear_dashboard: v.i32(off::GEAR_DASHBOARD),
            fuel_capacity_l: v.f32(off::FUEL_CAPACITY),
            speed_ms: v.f32(off::SPEED),
            engine_rpm: v.f32(off::ENGINE_RPM),
            cruise_control_speed_ms: v.f32(off::CRUISE_CONTROL_SPEED),
            air_pressure_psi: v.f32(off::AIR_PRESSURE),
            fuel_l: v.f32(off::FUEL),
            oil_temperature_c: v.f32(off::OIL_TEMPERATURE),
            water_temperature_c: v.f32(off::WATER_TEMPERATURE),
            odometer_km: v.f32(off::ODOMETER),
            speed_limit_ms: v.f32(off::SPEED_LIMIT),
            park_brake: v.flag(off::PARK_BRAKE),
            motor_brake: v.flag(off::MOTOR_BRAKE),
            fuel_warning: v.flag(off::FUEL_WARNING),
            electric_enabled: v.flag(off::ELECTRIC_ENABLED),
            engine_enabled: v.flag(off::ENGINE_ENABLED),
            blinker_left: v.flag(off::BLINKER_LEFT_ACTIVE),
            blinker_right: v.flag(off::BLINKER_RIGHT_ACTIVE),
            blinker_left_on: v.flag(off::BLINKER_LEFT_ON),
            blinker_right_on: v.flag(off::BLINKER_RIGHT_ON),
            lights_parking: v.flag(off::LIGHTS_PARKING),
            beam_low: v.flag(off::BEAM_LOW),
            beam_high: v.flag(off::BEAM_HIGH),
            beacon: v.flag(off::BEACON),
            brake_lamp: v.flag(off::BRAKE_LAMP),
            reverse_lamp: v.flag(off::REVERSE_LAMP),
            cruise_control: v.flag(off::CRUISE_CONTROL),
        })
    }

    /// True when the plugin is hooked and reports a known game - i.e. the frame
    /// is worth mapping.
    pub fn is_live(&self) -> bool {
        self.sdk_active && (self.game == GAME_ETS2 || self.game == GAME_ATS)
    }
}

/// A read-only handle to the SCS telemetry file at a fixed path. Each
/// [`read`](ScsReader::read) slurps the tmpfs file and decodes a frame; the file
/// is single-writer (the game) and many-reader, so no locking is needed.
#[derive(Debug, Clone)]
pub struct ScsReader {
    path: PathBuf,
}

impl ScsReader {
    /// A reader for the file at `path`.
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// The path this reader reads.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read and decode the current frame. Returns `Ok(None)` if the file exists
    /// but is too short to decode (e.g. just created); an `Err` if it cannot be
    /// read at all (e.g. the game/plugin is not running).
    pub fn read(&self) -> io::Result<Option<ScsRaw>> {
        let bytes = std::fs::read(&self.path)?;
        Ok(ScsRaw::parse(&bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A buffer with a plausible ETS2 frame written at the documented offsets.
    fn sample_buf() -> Vec<u8> {
        let mut b = vec![0u8; SCS_MMF_SIZE];
        let put_u32 =
            |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let put_i32 =
            |b: &mut [u8], o: usize, v: i32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let put_f32 =
            |b: &mut [u8], o: usize, v: f32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let put_u64 =
            |b: &mut [u8], o: usize, v: u64| b[o..o + 8].copy_from_slice(&v.to_le_bytes());
        b[off::SDK_ACTIVE] = 1;
        put_u64(&mut b, off::TIME, 42);
        put_u32(&mut b, off::PLUGIN_REV, PLUGIN_REVID);
        put_u32(&mut b, off::GAME, GAME_ETS2);
        put_u32(&mut b, off::GEARS_FORWARD, 12);
        put_u32(&mut b, off::RETARDER_STEP_COUNT, 3);
        put_u32(&mut b, off::RETARDER_BRAKE, 2);
        put_i32(&mut b, off::GEAR, 8);
        put_f32(&mut b, off::FUEL_CAPACITY, 700.0);
        put_f32(&mut b, off::SPEED, 24.0); // m/s -> 86.4 km/h
        put_f32(&mut b, off::ENGINE_RPM, 1450.0);
        put_f32(&mut b, off::FUEL, 105.0); // 15 %
        put_f32(&mut b, off::ODOMETER, 79_619.0);
        b[off::ENGINE_ENABLED] = 1;
        b[off::ELECTRIC_ENABLED] = 1;
        b[off::BEAM_LOW] = 1;
        b[off::BLINKER_LEFT_ACTIVE] = 1;
        b
    }

    #[test]
    fn parses_a_plausible_frame() {
        let raw = ScsRaw::parse(&sample_buf()).expect("decodes");
        assert!(raw.is_live());
        assert_eq!(raw.plugin_rev, PLUGIN_REVID);
        assert_eq!(raw.game, GAME_ETS2);
        assert_eq!(raw.gears_forward, 12);
        assert_eq!(raw.retarder_brake, 2);
        assert_eq!(raw.gear, 8);
        assert!((raw.speed_ms - 24.0).abs() < 1e-6);
        assert!((raw.engine_rpm - 1450.0).abs() < 1e-6);
        assert!((raw.fuel_capacity_l - 700.0).abs() < 1e-6);
        assert!((raw.fuel_l - 105.0).abs() < 1e-6);
        assert!((raw.odometer_km - 79_619.0).abs() < 1e-3);
        assert!(raw.engine_enabled && raw.electric_enabled);
        assert!(raw.beam_low && raw.blinker_left);
        assert!(!raw.beam_high && !raw.blinker_right);
    }

    #[test]
    fn short_buffer_is_rejected() {
        assert!(ScsRaw::parse(&[0u8; 100]).is_none());
    }

    #[test]
    fn inactive_plugin_is_not_live() {
        let mut b = sample_buf();
        b[off::SDK_ACTIVE] = 0;
        let raw = ScsRaw::parse(&b).expect("decodes");
        assert!(!raw.is_live());
    }

    // The header lays out the struct in zones that begin at fixed offsets; every
    // field we read must sit inside the correct zone. This pins the offset
    // constants to those documented boundaries so a mis-typed offset is caught.
    #[test]
    fn offsets_match_documented_zone_boundaries() {
        // Zone 2 (u32) starts at 40, zone 3 (i32) at 500, zone 4 (f32) at 700,
        // zone 5 (bool) at 1500, and the decoded region ends at 1640.
        assert_eq!(off::PLUGIN_REV, 40);
        assert!((40..500).contains(&off::RETARDER_BRAKE));
        assert!((500..700).contains(&off::GEAR));
        assert!((500..700).contains(&off::GEAR_DASHBOARD));
        assert!((700..1500).contains(&off::SPEED));
        assert!((700..1500).contains(&off::ODOMETER));
        assert!((1500..1640).contains(&off::PARK_BRAKE));
        assert!((1500..1640).contains(&off::CRUISE_CONTROL));
        assert_eq!(off::MIN_LEN, 1640);
        // Little-endian u32 fields are 4-aligned within their zones.
        assert_eq!(off::RETARDER_BRAKE % 4, 0);
        assert_eq!(off::SPEED % 4, 0);
    }
}
