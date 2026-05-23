// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

#![allow(clippy::cast_possible_truncation)]

//! System utilities and libc wrappers
//!
//! Provides safe and semi-safe wrappers around POSIX/libc functions
//! needed by the workspace, including random number generation, polling,
//! and date/time manipulation.

use std::io::Error;
use std::mem;

use libc;

/// Seeds the C standard library pseudo-random number generator
///
/// Uses `gettimeofday` to seed `srand` with the current microseconds.
pub fn seed_random() {
    // SAFETY: gettimeofday and srand are safe to call. We zero-initialize
    // the timeval struct before passing its mutable pointer to gettimeofday.
    unsafe {
        let mut now: libc::timeval = mem::zeroed();
        libc::gettimeofday(&mut now, std::ptr::null_mut());
        libc::srand(now.tv_usec as u32);
    }
}

/// Generates a pseudo-random 32-bit integer
///
/// Wraps the C standard library `rand` function.
pub fn random() -> u32 {
    // SAFETY: rand is safe to call from any context.
    unsafe { libc::rand() as u32 }
}

/// Represents a file descriptor and its requested/returned events for polling
pub struct PollFd {
    pub fd: i32,
    pub events: i16,
    pub revents: i16,
}

/// Waits for events on multiple file descriptors
///
/// Wraps `libc::poll`. Returns the number of structures with non-zero `revents`.
pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> Result<i32, Error> {
    let mut libc_fds: Vec<libc::pollfd> = fds
        .iter()
        .map(|f| libc::pollfd {
            fd: f.fd,
            events: f.events,
            revents: 0,
        })
        .collect();

    // SAFETY: We pass a pointer to a contiguous array of `pollfd` structures
    // of length `libc_fds.len()`. The kernel will read/write only within this bound.
    let ret = unsafe {
        libc::poll(
            libc_fds.as_mut_ptr(),
            libc_fds.len() as libc::nfds_t,
            timeout_ms,
        )
    };

    if ret < 0 {
        return Err(Error::last_os_error());
    }

    for (i, libc_fd) in libc_fds.iter().enumerate() {
        fds[i].revents = libc_fd.revents;
    }

    Ok(ret)
}

/// Represents a broken-down system date and time
pub struct SystemDateTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

/// Converts a Unix timestamp (seconds since epoch) to local system date/time
pub fn get_datetime(sec: i64) -> SystemDateTime {
    // SAFETY: We safely zero-initialize the `tm` struct before passing it to `localtime_r`.
    let mut tm = unsafe { mem::zeroed::<libc::tm>() };
    // SAFETY: `localtime_r` is thread-safe. We pass valid pointers for the time value
    // and the result `tm` structure.
    unsafe {
        let sec_ptr = &sec as *const i64;
        libc::localtime_r(sec_ptr, &mut tm);
    }
    SystemDateTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        day: tm.tm_mday,
        hour: tm.tm_hour,
        minute: tm.tm_min,
        second: tm.tm_sec,
    }
}

/// Retrieves the current system date and time
pub fn get_current_datetime() -> SystemDateTime {
    let mut currtime: libc::time_t = 0;
    // SAFETY: We pass a valid mutable pointer to a local `time_t` variable.
    unsafe {
        libc::time(&mut currtime);
    }
    get_datetime(currtime as i64)
}

/// Converts a network interface index to its name (e.g. `vcan0`)
pub fn if_indextoname(ifindex: u32) -> Result<String, Error> {
    let mut buf = [0u8; libc::IF_NAMESIZE];
    // SAFETY: We provide a buffer exactly `IF_NAMESIZE` bytes long,
    // which is the size `if_indextoname` expects.
    let ptr = unsafe { libc::if_indextoname(ifindex, buf.as_mut_ptr() as *mut libc::c_char) };
    if ptr.is_null() {
        return Err(Error::last_os_error());
    }
    // SAFETY: `if_indextoname` guarantees that the returned pointer points to a valid,
    // null-terminated C string if it is not null.
    let c_str = unsafe { std::ffi::CStr::from_ptr(ptr) };
    Ok(c_str.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore)]
    fn test_random_and_seed() {
        seed_random();
        let _val1 = random();
        let _val2 = random();
        // Verify it doesn't crash and returns values
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn test_get_current_datetime() {
        let dt = get_current_datetime();
        assert!(dt.year >= 2024);
        assert!(dt.month >= 1 && dt.month <= 12);
        assert!(dt.day >= 1 && dt.day <= 31);
        assert!(dt.hour >= 0 && dt.hour <= 23);
        assert!(dt.minute >= 0 && dt.minute <= 59);
        assert!(dt.second >= 0 && dt.second <= 60); // 60 for leap seconds
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn test_if_indextoname_lo() {
        // Interface index 1 is usually the loopback interface "lo" on Linux
        if let Ok(name) = if_indextoname(1) {
            assert_eq!(name, "lo");
        }
    }
}
