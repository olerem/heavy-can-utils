// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! SAE J1939-71:2002 5.3 - PGN 65254 Time/Date (TD).
//!
//! Pure wire codec: encode/decode the eight bytes and build the UTC time/date
//! fields from a UNIX timestamp. Reading the system clock and resolving the
//! local UTC offset are OS concerns and live in `heavy-can-core`; this module
//! takes the already-resolved offsets as parameters so it stays `no_std` and
//! dependency-free.

/// PGN 65254 Time/Date packet.
///
/// Each byte carries one component of UTC time/date plus the optional local-time
/// offset, per SAE J1939-71.
#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct TimeDatePacket {
    /// Seconds since the last minute (0-59) with 0.25s resolution
    /// Resolution: 0.25s/bit, 0 offset
    /// Data Range: 0 to 250 (0 to 62.5 seconds)
    /// Operational Range: 0 to 239 (0 to 59.75 seconds)
    pub seconds: u8,

    /// Minutes since the last hour (0-59)
    /// Resolution: 1 min/bit, 0 offset
    /// Data Range: 0 to 250 (0 to 250 minutes)
    /// Operational Range: 0 to 59 (0 to 59 minutes)
    pub minutes: u8,

    /// Hours since midnight (0-23)
    /// Resolution: 1 hr/bit, 0 offset
    /// Data Range: 0 to 250 (0 to 250 hours)
    /// Operational Range: 0 to 23 (0 to 23 hours)
    pub hours: u8,

    /// Current month (1-12)
    /// Resolution: 1 month/bit, 0 offset
    /// Data Range: 0 to 250 (0 to 250 months)
    /// Operational Range: 1 to 12 (1 to 12 months)
    pub month: u8,

    /// Day of the month with 0.25 day resolution
    /// Resolution: 0.25/bit, 0 offset
    /// Data Range: 0 to 250 (0 to 62.5 days)
    /// Operational Range: 1 to 127 (0.25 to 31.75 days)
    pub day: u8,

    /// Year offset since 1985
    /// Resolution: 1 year/bit, 1985 offset
    /// Data Range: 0 to 250 (1985 to 2235)
    /// Operational Range: 0 to 250 (1985 to 2235)
    pub year: u8,

    /// Offset in minutes from UTC (-125 to 125 minutes)
    /// Resolution: 1 min/bit, -125 offset
    /// Data Range: -125 to 125 minutes
    /// Operational Range: -59 to 59 minutes
    pub local_minute_offset: i8,

    /// Offset in hours from UTC (-125 to 125 hours)
    /// Resolution: 1 hr/bit, -125 offset
    /// Data Range: -125 to +125 hours
    /// Operational Range: -23 to +23 hours
    pub local_hour_offset: i8,
}

impl TimeDatePacket {
    /// Physical local-offset value meaning "not available" (encodes to the J1939
    /// not-available byte 0xFF). Distinct from any offset in the valid
    /// -125..=125 data range (SAE J1939-71 SPN 1601/1602).
    pub const OFFSET_NOT_AVAILABLE: i8 = i8::MIN;

    /// Build a packet from a UNIX timestamp (seconds since the epoch) and the
    /// local UTC offsets (SPN 1601/1602). The UTC time/date fields are computed
    /// from `secs`; the offsets are taken as given - pass
    /// [`OFFSET_NOT_AVAILABLE`](Self::OFFSET_NOT_AVAILABLE) when the local
    /// timezone cannot be resolved.
    pub fn from_unix_secs(secs: i64, local_hour_offset: i8, local_minute_offset: i8) -> Self {
        let utc_tm = time_t_to_tm(secs);

        // Convert to J1939 format with proper scaling
        let seconds = ((utc_tm.tm_sec as f64 / 0.25) as u8).min(239);
        let minutes = (utc_tm.tm_min as u8).min(59);
        let hours = (utc_tm.tm_hour as u8).min(23);
        let day = ((utc_tm.tm_mday as f64 / 0.25) as u8).clamp(1, 127);
        let month = ((utc_tm.tm_mon + 1) as u8).clamp(1, 12);

        let year_since_1985 = utc_tm.tm_year - 85;
        let year = if year_since_1985 < 0 {
            0
        } else if year_since_1985 > 250 {
            250
        } else {
            year_since_1985 as u8
        };

        Self {
            seconds,
            minutes,
            hours,
            month,
            day,
            year,
            local_minute_offset,
            local_hour_offset,
        }
    }

    /// Converts the packet to a byte array
    pub fn to_bytes(&self) -> [u8; 8] {
        [
            self.seconds,
            self.minutes,
            self.hours,
            self.month,
            self.day,
            self.year,
            encode_local_offset(self.local_minute_offset),
            encode_local_offset(self.local_hour_offset),
        ]
    }

    /// Creates a packet from a byte slice
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 {
            return None;
        }

        Some(Self {
            seconds: bytes[0],
            minutes: bytes[1],
            hours: bytes[2],
            month: bytes[3],
            day: bytes[4],
            year: bytes[5],
            local_minute_offset: decode_local_offset(bytes[6]),
            local_hour_offset: decode_local_offset(bytes[7]),
        })
    }
}

/// Encode a local UTC offset for SAE J1939-71 SPN 1601 (minutes) / 1602 (hours):
/// the field has a -125 offset, so the raw byte = physical value + 125. The valid
/// data range is -125..=125 (raw 0..=250); [`TimeDatePacket::OFFSET_NOT_AVAILABLE`]
/// maps to the not-available byte 0xFF.
fn encode_local_offset(offset: i8) -> u8 {
    if offset == TimeDatePacket::OFFSET_NOT_AVAILABLE {
        0xFF
    } else {
        (offset as i16 + 125).clamp(0, 250) as u8
    }
}

/// Inverse of [`encode_local_offset`]: raw byte - 125, with 0xFF decoded back to
/// [`TimeDatePacket::OFFSET_NOT_AVAILABLE`].
fn decode_local_offset(raw: u8) -> i8 {
    if raw == 0xFF {
        TimeDatePacket::OFFSET_NOT_AVAILABLE
    } else {
        (raw as i16 - 125).clamp(-125, 125) as i8
    }
}

/// Simple broken-down UTC time, matching the fields of `libc::tm` that the
/// encoder needs.
#[derive(Debug, Clone, Copy)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
}

/// Break a UNIX timestamp into UTC calendar fields (no libc, no leap seconds).
fn time_t_to_tm(time: i64) -> Tm {
    let days_since_epoch = time / 86400;
    let seconds_today = time % 86400;

    let tm_hour = (seconds_today / 3600) as i32;
    let tm_min = ((seconds_today % 3600) / 60) as i32;
    let tm_sec = (seconds_today % 60) as i32;

    // Calculate year, month, day from days since epoch (simplified)
    let mut year = 1970;
    let mut days = days_since_epoch;

    loop {
        let days_in_year = if is_leap_year(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }

    let days_in_months = if is_leap_year(year) {
        [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };

    let mut month = 0;
    let mut day = days as i32;
    for &days_in_month in &days_in_months {
        if day < days_in_month {
            break;
        }
        day -= days_in_month;
        month += 1;
    }

    Tm {
        tm_sec,
        tm_min,
        tm_hour,
        tm_mday: day + 1,
        tm_mon: month,
        tm_year: (year - 1900) as i32,
    }
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_is_eight_bytes() {
        assert_eq!(core::mem::size_of::<TimeDatePacket>(), 8);
    }

    #[test]
    fn to_from_bytes_round_trips_the_fields() {
        let packet = TimeDatePacket {
            seconds: 120, // 30 seconds (120 * 0.25)
            minutes: 45,
            hours: 14,
            month: 5,
            day: 88,  // 22 days (88 * 0.25)
            year: 41, // 2026 (1985 + 41)
            local_minute_offset: 0,
            local_hour_offset: 2,
        };

        let bytes = packet.to_bytes();
        let restored = TimeDatePacket::from_bytes(&bytes).unwrap();

        assert_eq!(restored.seconds, packet.seconds);
        assert_eq!(restored.minutes, packet.minutes);
        assert_eq!(restored.hours, packet.hours);
        assert_eq!(restored.month, packet.month);
        assert_eq!(restored.day, packet.day);
        assert_eq!(restored.year, packet.year);
    }

    #[test]
    fn from_unix_secs_encodes_midnight_new_year() {
        // 2025-01-01 00:00:00 UTC.
        let p = TimeDatePacket::from_unix_secs(1_735_689_600, 0, 0);
        assert_eq!(p.seconds, 0);
        assert_eq!(p.minutes, 0);
        assert_eq!(p.hours, 0);
        assert_eq!(p.month, 1);
        assert_eq!(p.day, 4); // 1 day * (1 / 0.25)
        assert_eq!(p.year, 40); // 2025 - 1985
    }

    #[test]
    fn from_unix_secs_encodes_leap_day_with_scaling() {
        // 2024-02-29 12:30:20 UTC - exercises the 0.25-resolution seconds/day
        // scaling and the leap-year date math.
        let p = TimeDatePacket::from_unix_secs(1_709_209_820, 0, 0);
        assert_eq!(p.seconds, 80); // 20 s * (1 / 0.25)
        assert_eq!(p.minutes, 30);
        assert_eq!(p.hours, 12);
        assert_eq!(p.month, 2);
        assert_eq!(p.day, 116); // 29 days * (1 / 0.25)
        assert_eq!(p.year, 39); // 2024 - 1985
    }

    #[test]
    fn from_unix_secs_carries_the_given_offsets() {
        let p = TimeDatePacket::from_unix_secs(1_735_689_600, 2, 30);
        assert_eq!(p.local_hour_offset, 2);
        assert_eq!(p.local_minute_offset, 30);
    }

    #[test]
    fn time_t_to_tm_resolves_leap_and_non_leap_month_boundaries() {
        // 2024-02-29 00:00:00 UTC (leap year has a 29th).
        let leap = time_t_to_tm(1_709_164_800);
        assert_eq!(leap.tm_year, 124); // 2024 - 1900
        assert_eq!(leap.tm_mon, 1); // February (0-indexed)
        assert_eq!(leap.tm_mday, 29);

        // 2023-03-01 00:00:00 UTC - the day after a 28-day February.
        let non_leap = time_t_to_tm(1_677_628_800);
        assert_eq!(non_leap.tm_year, 123);
        assert_eq!(non_leap.tm_mon, 2); // March
        assert_eq!(non_leap.tm_mday, 1);
    }

    #[test]
    fn is_leap_year_follows_gregorian_rules() {
        assert!(is_leap_year(2000)); // divisible by 400
        assert!(!is_leap_year(1900)); // divisible by 100 but not 400
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2023));
    }

    /// A packet at midnight/new-year with the given local UTC offsets.
    fn td(minute_offset: i8, hour_offset: i8) -> TimeDatePacket {
        TimeDatePacket {
            seconds: 0,
            minutes: 0,
            hours: 0,
            month: 1,
            day: 4,
            year: 40,
            local_minute_offset: minute_offset,
            local_hour_offset: hour_offset,
        }
    }

    #[test]
    fn local_offset_encodes_with_minus_125_bias() {
        // SAE J1939-71 SPN 1601 (Local minute offset) and SPN 1602 (Local hour
        // offset): raw byte = physical offset + 125. Byte 7 (index 6) is the
        // minute offset, byte 8 (index 7) the hour offset.
        assert_eq!(td(0, 0).to_bytes()[6], 125); // 0 min -> 0x7D
        assert_eq!(td(0, 0).to_bytes()[7], 125); // 0 hr  -> 0x7D
        assert_eq!(td(30, 2).to_bytes()[6], 155); // +30 min
        assert_eq!(td(30, 2).to_bytes()[7], 127); // +2 hr  -> 0x7F
        assert_eq!(td(-45, -5).to_bytes()[6], 80); // -45 min
        assert_eq!(td(-45, -5).to_bytes()[7], 120); // -5 hr  -> 0x78
    }

    #[test]
    fn local_offset_round_trips_through_the_bias() {
        for h in [-23i8, -1, 0, 1, 2, 23] {
            for m in [-59i8, 0, 30, 59] {
                let restored = TimeDatePacket::from_bytes(&td(m, h).to_bytes()).unwrap();
                assert_eq!(restored.local_minute_offset, m, "min {m}");
                assert_eq!(restored.local_hour_offset, h, "hr {h}");
            }
        }
    }

    #[test]
    fn local_offset_not_available_maps_to_0xff() {
        let na = TimeDatePacket::OFFSET_NOT_AVAILABLE;
        let bytes = td(na, na).to_bytes();
        assert_eq!(bytes[6], 0xFF);
        assert_eq!(bytes[7], 0xFF);
        let restored = TimeDatePacket::from_bytes(&bytes).unwrap();
        assert_eq!(restored.local_minute_offset, na);
        assert_eq!(restored.local_hour_offset, na);
    }
}
