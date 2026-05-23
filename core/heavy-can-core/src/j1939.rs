// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! J1939 system-clock helpers.
//!
//! The Time/Date wire codec lives in [`j1939::payloads::timedate`]; this module
//! adds the OS-dependent construction (reading the wall clock, resolving the
//! local UTC offset via libc) that a pure `no_std` protocol crate cannot host.
//!
//! Protocol constants (PGNs, preferred source addresses, message priorities and
//! transmit cadences) live in the protocol crates - `j1939::pgn`,
//! `j1939::address`, `j1939::priority`, `j1939::interval` and the `iso11783`
//! equivalents - co-located with their PGNs and carrying spec citations.

use j1939::payloads::timedate::TimeDatePacket;

/// Build a [`TimeDatePacket`] from the current system time.
///
/// Reads the wall clock and resolves the host's local UTC offset (SPN 1601/1602)
/// via libc. A clock set before the UNIX epoch degrades to the epoch rather than
/// panicking. The pure J1939 encoding lives in [`j1939::payloads::timedate`].
pub fn timedate_from_system_time() -> TimeDatePacket {
    use std::time::SystemTime;

    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let (hour_offset, minute_offset) = local_utc_offset(secs).unwrap_or((
        TimeDatePacket::OFFSET_NOT_AVAILABLE,
        TimeDatePacket::OFFSET_NOT_AVAILABLE,
    ));

    TimeDatePacket::from_unix_secs(secs, hour_offset, minute_offset)
}

/// Resolve the host's local UTC offset at `secs` as `(hour_offset, minute_offset)`
/// in J1939 SPN 1601/1602 physical units. Returns `None` if the local time cannot
/// be determined.
fn local_utc_offset(secs: i64) -> Option<(i8, i8)> {
    // SAFETY: both `tm` structs are zero-initialized before use, the time_t and
    // struct pointers are valid for the calls, and the null returns are checked.
    unsafe {
        let time_t = secs as libc::time_t;
        let mut utc: libc::tm = std::mem::zeroed();
        let mut local: libc::tm = std::mem::zeroed();
        if libc::gmtime_r(&time_t, &mut utc).is_null()
            || libc::localtime_r(&time_t, &mut local).is_null()
        {
            return None;
        }

        let mut hour_offset = local.tm_hour - utc.tm_hour;
        let minute_offset = local.tm_min - utc.tm_min;

        // Handle rollover across the UTC/local day boundary.
        if local.tm_mday != utc.tm_mday {
            if local.tm_hour < 12 {
                hour_offset += 24; // local is past midnight (ahead of UTC)
            } else {
                hour_offset -= 24; // local is before midnight (behind UTC)
            }
        }

        Some((hour_offset as i8, minute_offset as i8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // Reads the real wall clock (SystemTime::now -> clock_gettime), which Miri
    // cannot service under isolation; the timezone maths is covered by the pure
    // `TimeDatePacket` tests in the j1939 crate.
    #[cfg_attr(miri, ignore)]
    fn system_time_packet_has_a_plausible_calendar() {
        // Non-flaky smoke test: the wall clock yields an in-range month/day and a
        // year byte at or after 2025 (1985 + 40).
        let p = timedate_from_system_time();
        let (month, day, year) = (p.month, p.day, p.year);
        assert!((1..=12).contains(&month), "month={month}");
        assert!(day >= 1, "day={day}");
        assert!(year >= 40, "year byte={year}");
    }
}
