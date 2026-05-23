// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Raw CAN socket operations
//!
//! Provides a safe wrapper around a Linux raw CAN socket (`AF_CAN`, `SOCK_RAW`, `CAN_RAW`).
//! Allows for direct transmission and reception of raw CAN frames and attaching
//! Berkeley Packet Filters (BPF).

use std::io;
use std::os::unix::io::{AsRawFd, RawFd};

/// A raw CAN socket
pub struct CanRawSocket {
    fd: RawFd,
}

impl CanRawSocket {
    /// Creates a new non-blocking raw CAN socket
    pub fn new() -> io::Result<Self> {
        // SAFETY: socket() is safe. We use AF_CAN, SOCK_RAW, CAN_RAW.
        let fd = unsafe {
            libc::socket(
                libc::AF_CAN,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                libc::CAN_RAW,
            )
        };

        if fd < 0 {
            return Err(io::Error::last_os_error());
        }

        Ok(Self { fd })
    }

    /// Binds the socket to a specific CAN interface index
    pub fn bind(&self, interface_index: u32) -> io::Result<()> {
        // SAFETY: We safely zero-initialize the sockaddr_can structure.
        let mut addr: libc::sockaddr_can = unsafe { std::mem::zeroed() };
        addr.can_family = libc::AF_CAN as u16;
        addr.can_ifindex = interface_index as i32;

        // SAFETY: The provided pointer is to a valid `sockaddr_can` structure,
        // and we pass its exact size as expected by bind().
        let ret = unsafe {
            libc::bind(
                self.fd,
                &addr as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_can>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Attaches a Berkeley Packet Filter (BPF) to the socket
    pub fn attach_filter(&self, filter: &[libc::sock_filter]) -> io::Result<()> {
        let fprog = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_ptr() as *mut libc::sock_filter,
        };

        // SAFETY: We provide a valid pointer to a `sock_fprog` structure which
        // points to a valid slice of `sock_filter` rules.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_SOCKET,
                libc::SO_ATTACH_FILTER,
                &fprog as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::sock_fprog>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Reads data from the CAN socket into the provided buffer
    pub fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: We pass a mutable pointer to `buf` and its exact length.
        // The kernel will not write beyond `buf.len()`.
        let ret = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(ret as usize)
        }
    }

    /// Writes data from the provided buffer to the CAN socket
    pub fn send(&self, buf: &[u8]) -> io::Result<usize> {
        // SAFETY: We pass a pointer to `buf` and its exact length.
        // The kernel will read at most `buf.len()` bytes.
        let ret = unsafe { libc::write(self.fd, buf.as_ptr() as *const libc::c_void, buf.len()) };
        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(ret as usize)
        }
    }

    /// Returns the raw file descriptor
    pub fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl AsRawFd for CanRawSocket {
    fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl Drop for CanRawSocket {
    fn drop(&mut self) {
        if self.fd >= 0 {
            // SAFETY: We only close a valid file descriptor owned by this struct.
            unsafe {
                libc::close(self.fd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore)]
    fn test_can_raw_socket_creation() {
        // This test may fail on systems without CAN support
        match CanRawSocket::new() {
            Ok(sock) => {
                assert!(sock.as_raw_fd() >= 0);
            }
            Err(e) => {
                println!("CAN raw socket creation failed (may be expected): {e}");
            }
        }
    }
}
