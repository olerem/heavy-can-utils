// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! On-disk wire format for the republished snapshot, and the single-writer
//! publish/read seam between `hcan-telemetryd` and the CAN daemons.
//!
//! The provider daemon serializes one [`TelemetrySnapshot`] into a small
//! fixed-size record ([`RECORD_LEN`] bytes) and publishes it by writing a temp
//! file and `rename`-ing it over the target - an atomic inode swap, so a reader
//! never observes a torn record. A magic + version header and a trailing CRC-32
//! let a reader reject anything truncated or garbled. The daemons open the file
//! read-only, so the file's ownership is the authenticity boundary (see the
//! crate docs); no `unsafe`, no `mmap`, no broker.
//!
//! # Instance scoping
//!
//! Multiple emulations coexist on one host by giving each an instance name;
//! [`default_snapshot_path`] derives a private path per instance under the user
//! runtime dir, so their snapshots never collide.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vehicle_model::MotionPhase;

use crate::snapshot::{Source, TelemetrySnapshot};

/// Magic marking a snapshot record (`"HCNT"` little-endian).
pub const MAGIC: u32 = 0x544E_4348;
/// Wire-format version; bumped on any layout change.
pub const VERSION: u16 = 3;
/// Serialized record length, bytes.
pub const RECORD_LEN: usize = 88;

// Field offsets within the record.
mod roff {
    pub const MAGIC: usize = 0; // u32
    pub const VERSION: usize = 4; // u16
    pub const SOURCE: usize = 6; // u8
    pub const PHASE: usize = 7; // u8
    pub const SEQ: usize = 8; // u64
    pub const STAMP_NANOS: usize = 16; // u64
    pub const SPEED_KMH: usize = 24; // f32
    pub const ENGINE_RPM: usize = 28; // f32
    pub const FUEL_PCT: usize = 32; // f32
    pub const PTO_SPEED_RPM: usize = 36; // f32
    pub const HITCH_PCT: usize = 40; // f32
    pub const ODOMETER_KM: usize = 44; // f64
    pub const RETARDER_LEVEL: usize = 52; // u8
    /// 17 packed flag bytes at 53..70.
    pub const FLAGS: usize = 53;
    pub const AIR_PRESSURE_BAR: usize = 72; // f32
    pub const COOLANT_TEMP_C: usize = 76; // f32
    pub const GEAR: usize = 80; // i8
    pub const CRC: usize = 84; // u32 (record padded to keep this 4-aligned)
}

// Flag byte order within the FLAGS block.
mod flag {
    pub const REVERSING: usize = 0;
    pub const ENGINE_ON: usize = 1;
    pub const KEY_ON: usize = 2;
    pub const FUEL_LOW: usize = 3;
    pub const PARKING_BRAKE: usize = 4;
    pub const SERVICE_BRAKE: usize = 5;
    pub const BEAM_LOW: usize = 6;
    pub const BEAM_HIGH: usize = 7;
    pub const BEACON: usize = 8;
    pub const SIDE_LIGHTS: usize = 9;
    pub const TURN_LEFT: usize = 10;
    pub const TURN_RIGHT: usize = 11;
    pub const REVERSE_LAMP: usize = 12;
    pub const CRUISE_ON: usize = 13;
    pub const PTO_ENGAGED: usize = 14;
    pub const WORK_LIGHT: usize = 15;
    pub const FAULT_AMBER: usize = 16;
    pub const COUNT: usize = 17;
}

// The flag block and the CRC must fit the fixed record, checked at compile time.
const _: () = assert!(roff::FLAGS + flag::COUNT <= roff::CRC);
const _: () = assert!(roff::CRC + 4 == RECORD_LEN);

fn phase_to_u8(p: MotionPhase) -> u8 {
    match p {
        MotionPhase::Parked => 0,
        MotionPhase::Accelerating => 1,
        MotionPhase::Cruising => 2,
        MotionPhase::Braking => 3,
        MotionPhase::Reversing => 4,
        MotionPhase::Working => 5,
    }
}

fn phase_from_u8(v: u8) -> MotionPhase {
    match v {
        1 => MotionPhase::Accelerating,
        2 => MotionPhase::Cruising,
        3 => MotionPhase::Braking,
        4 => MotionPhase::Reversing,
        5 => MotionPhase::Working,
        _ => MotionPhase::Parked,
    }
}

/// Standard IEEE CRC-32 (bitwise, no table) over `data`.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// Serialize `snap` into a record, stamped with `seq` and the current time.
pub fn encode(snap: &TelemetrySnapshot, seq: u64) -> [u8; RECORD_LEN] {
    let mut b = [0u8; RECORD_LEN];
    b[roff::MAGIC..roff::MAGIC + 4].copy_from_slice(&MAGIC.to_le_bytes());
    b[roff::VERSION..roff::VERSION + 2].copy_from_slice(&VERSION.to_le_bytes());
    b[roff::SOURCE] = match snap.source {
        Source::Scripted => 0,
        Source::Scs => 1,
    };
    b[roff::PHASE] = phase_to_u8(snap.phase);
    b[roff::SEQ..roff::SEQ + 8].copy_from_slice(&seq.to_le_bytes());
    b[roff::STAMP_NANOS..roff::STAMP_NANOS + 8].copy_from_slice(&now_nanos().to_le_bytes());
    b[roff::SPEED_KMH..roff::SPEED_KMH + 4].copy_from_slice(&snap.speed_kmh.to_le_bytes());
    b[roff::ENGINE_RPM..roff::ENGINE_RPM + 4].copy_from_slice(&snap.engine_rpm.to_le_bytes());
    b[roff::FUEL_PCT..roff::FUEL_PCT + 4].copy_from_slice(&snap.fuel_pct.to_le_bytes());
    b[roff::PTO_SPEED_RPM..roff::PTO_SPEED_RPM + 4]
        .copy_from_slice(&snap.pto_speed_rpm.to_le_bytes());
    b[roff::HITCH_PCT..roff::HITCH_PCT + 4].copy_from_slice(&snap.hitch_pct.to_le_bytes());
    b[roff::ODOMETER_KM..roff::ODOMETER_KM + 8].copy_from_slice(&snap.odometer_km.to_le_bytes());
    b[roff::RETARDER_LEVEL] = snap.retarder_level;
    b[roff::AIR_PRESSURE_BAR..roff::AIR_PRESSURE_BAR + 4]
        .copy_from_slice(&snap.air_pressure_bar.to_le_bytes());
    b[roff::COOLANT_TEMP_C..roff::COOLANT_TEMP_C + 4]
        .copy_from_slice(&snap.coolant_temp_c.to_le_bytes());
    b[roff::GEAR] = snap.gear as u8;

    let flags = [
        (flag::REVERSING, snap.reversing),
        (flag::ENGINE_ON, snap.engine_on),
        (flag::KEY_ON, snap.key_on),
        (flag::FUEL_LOW, snap.fuel_low),
        (flag::PARKING_BRAKE, snap.parking_brake),
        (flag::SERVICE_BRAKE, snap.service_brake),
        (flag::BEAM_LOW, snap.beam_low),
        (flag::BEAM_HIGH, snap.beam_high),
        (flag::BEACON, snap.beacon),
        (flag::SIDE_LIGHTS, snap.side_lights),
        (flag::TURN_LEFT, snap.turn_left),
        (flag::TURN_RIGHT, snap.turn_right),
        (flag::REVERSE_LAMP, snap.reverse_lamp),
        (flag::CRUISE_ON, snap.cruise_on),
        (flag::PTO_ENGAGED, snap.pto_engaged),
        (flag::WORK_LIGHT, snap.work_light),
        (flag::FAULT_AMBER, snap.fault_amber),
    ];
    for (i, on) in flags {
        b[roff::FLAGS + i] = on as u8;
    }

    let crc = crc32(&b[..roff::CRC]);
    b[roff::CRC..roff::CRC + 4].copy_from_slice(&crc.to_le_bytes());
    b
}

/// A decoded record: the snapshot plus the publisher's sequence and timestamp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decoded {
    /// The reconstructed snapshot.
    pub snapshot: TelemetrySnapshot,
    /// Publisher sequence number (monotonic while the provider runs).
    pub seq: u64,
    /// Publish time, nanoseconds since the Unix epoch (0 if unknown).
    pub stamp_nanos: u64,
}

impl Decoded {
    /// Age of this record relative to now, or `None` if the timestamp is
    /// unavailable or in the future (clock skew).
    pub fn age(&self) -> Option<std::time::Duration> {
        let now = now_nanos();
        (self.stamp_nanos != 0 && now >= self.stamp_nanos)
            .then(|| std::time::Duration::from_nanos(now - self.stamp_nanos))
    }
}

// A length-checked window with total little-endian accessors (see scs::View).
struct View<'a>(&'a [u8]);

impl View<'_> {
    fn u16(&self, o: usize) -> u16 {
        let mut a = [0u8; 2];
        a.copy_from_slice(&self.0[o..o + 2]);
        u16::from_le_bytes(a)
    }
    fn u32(&self, o: usize) -> u32 {
        let mut a = [0u8; 4];
        a.copy_from_slice(&self.0[o..o + 4]);
        u32::from_le_bytes(a)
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
    fn f64(&self, o: usize) -> f64 {
        let mut a = [0u8; 8];
        a.copy_from_slice(&self.0[o..o + 8]);
        f64::from_le_bytes(a)
    }
    fn flag(&self, i: usize) -> bool {
        self.0[roff::FLAGS + i] != 0
    }
}

/// Decode and validate a record, or `None` if it is the wrong length, has a bad
/// magic/version, or fails its CRC (e.g. truncated or corrupt).
pub fn decode(b: &[u8]) -> Option<Decoded> {
    if b.len() < RECORD_LEN {
        return None;
    }
    let v = View(b);
    if v.u32(roff::MAGIC) != MAGIC || v.u16(roff::VERSION) != VERSION {
        return None;
    }
    if crc32(&b[..roff::CRC]) != v.u32(roff::CRC) {
        return None;
    }
    let source = if b[roff::SOURCE] == 1 {
        Source::Scs
    } else {
        Source::Scripted
    };
    let snapshot = TelemetrySnapshot {
        source,
        speed_kmh: v.f32(roff::SPEED_KMH),
        reversing: v.flag(flag::REVERSING),
        odometer_km: v.f64(roff::ODOMETER_KM),
        phase: phase_from_u8(b[roff::PHASE]),
        engine_rpm: v.f32(roff::ENGINE_RPM),
        engine_on: v.flag(flag::ENGINE_ON),
        key_on: v.flag(flag::KEY_ON),
        fuel_pct: v.f32(roff::FUEL_PCT),
        fuel_low: v.flag(flag::FUEL_LOW),
        parking_brake: v.flag(flag::PARKING_BRAKE),
        service_brake: v.flag(flag::SERVICE_BRAKE),
        retarder_level: b[roff::RETARDER_LEVEL],
        air_pressure_bar: v.f32(roff::AIR_PRESSURE_BAR),
        coolant_temp_c: v.f32(roff::COOLANT_TEMP_C),
        gear: b[roff::GEAR] as i8,
        beam_low: v.flag(flag::BEAM_LOW),
        beam_high: v.flag(flag::BEAM_HIGH),
        beacon: v.flag(flag::BEACON),
        side_lights: v.flag(flag::SIDE_LIGHTS),
        turn_left: v.flag(flag::TURN_LEFT),
        turn_right: v.flag(flag::TURN_RIGHT),
        reverse_lamp: v.flag(flag::REVERSE_LAMP),
        cruise_on: v.flag(flag::CRUISE_ON),
        pto_engaged: v.flag(flag::PTO_ENGAGED),
        pto_speed_rpm: v.f32(roff::PTO_SPEED_RPM),
        hitch_pct: v.f32(roff::HITCH_PCT),
        work_light: v.flag(flag::WORK_LIGHT),
        fault_amber: v.flag(flag::FAULT_AMBER),
    };
    Some(Decoded {
        snapshot,
        seq: v.u64(roff::SEQ),
        stamp_nanos: v.u64(roff::STAMP_NANOS),
    })
}

/// Derive the per-instance snapshot path: `$XDG_RUNTIME_DIR/hcan/<instance>/telemetry`
/// (user-private, `0700`), falling back to `/dev/shm/hcan/<instance>/telemetry`
/// when `XDG_RUNTIME_DIR` is unset.
pub fn default_snapshot_path(instance: &str) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/dev/shm"));
    base.join("hcan").join(instance).join("telemetry")
}

/// A single-writer publisher for one snapshot file. [`publish`](Self::publish)
/// writes atomically (temp file + `rename`) so readers never see a torn record.
#[derive(Debug, Clone)]
pub struct SnapshotWriter {
    path: PathBuf,
    seq: u64,
}

impl SnapshotWriter {
    /// A writer targeting `path`. The parent directory is created on the first
    /// [`publish`](Self::publish).
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            seq: 0,
        }
    }

    /// The file this writer publishes to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomically publish `snap`. The sequence number is incremented per call.
    pub fn publish(&mut self, snap: &TelemetrySnapshot) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        self.seq = self.seq.wrapping_add(1);
        let record = encode(snap, self.seq);

        let tmp = self
            .path
            .with_extension(format!("tmp.{}", std::process::id()));
        std::fs::write(&tmp, record)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// Read and validate the current snapshot record from `path`. `Ok(None)` when the
/// file is present but not a valid record; an `Err` when it cannot be read.
pub fn read(path: &Path) -> io::Result<Option<Decoded>> {
    let bytes = std::fs::read(path)?;
    Ok(decode(&bytes))
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::*;

    fn a_snapshot() -> TelemetrySnapshot {
        let mut s = TelemetrySnapshot::scripted(Duration::from_secs_f64(scenario::T_LAUNCH + 8.0));
        s.beam_low = true;
        s.turn_left = true;
        s.retarder_level = 3;
        s.source = Source::Scs;
        s
    }

    #[test]
    fn round_trips_through_the_wire() {
        let s = a_snapshot();
        let bytes = encode(&s, 7);
        let d = decode(&bytes).expect("valid record");
        assert_eq!(d.seq, 7);
        assert_eq!(d.snapshot.source, Source::Scs);
        assert_eq!(d.snapshot.phase, s.phase);
        assert!((d.snapshot.speed_kmh - s.speed_kmh).abs() < 1e-6);
        assert!((d.snapshot.odometer_km - s.odometer_km).abs() < 1e-9);
        assert_eq!(d.snapshot.retarder_level, 3);
        assert!(d.snapshot.beam_low && d.snapshot.turn_left);
        assert!(!d.snapshot.beam_high);
    }

    #[test]
    fn corrupt_record_is_rejected() {
        let mut bytes = encode(&a_snapshot(), 1);
        bytes[roff::SPEED_KMH] ^= 0xFF; // flip a data byte, CRC now mismatches
        assert!(decode(&bytes).is_none());
    }

    #[test]
    fn wrong_magic_is_rejected() {
        let mut bytes = encode(&a_snapshot(), 1);
        bytes[roff::MAGIC] ^= 0xFF;
        assert!(decode(&bytes).is_none());
    }

    #[test]
    fn short_buffer_is_rejected() {
        assert!(decode(&[0u8; 10]).is_none());
    }

    #[test]
    fn instance_paths_are_distinct() {
        let a = default_snapshot_path("truckA");
        let b = default_snapshot_path("truckB");
        assert_ne!(a, b);
        assert!(a.ends_with("hcan/truckA/telemetry"));
    }
}
