// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Safe wrapper for J1939 socket operations

use std::io;
use std::os::unix::io::{AsRawFd, RawFd};

/// J1939 address type
pub type J1939Address = u8;

/// J1939 NAME type (64-bit)
pub type J1939Name = u64;

/// J1939 PGN (Parameter Group Number)
pub type J1939Pgn = u32;

/// No address constant (used for dynamic addressing)
pub const J1939_NO_ADDR: J1939Address = libc::J1939_NO_ADDR;

/// No NAME constant
pub const J1939_NO_NAME: J1939Name = libc::J1939_NO_NAME;

/// No PGN constant
pub const J1939_NO_PGN: J1939Pgn = libc::J1939_NO_PGN;

/// J1939 socket address
#[derive(Debug, Clone, Copy)]
pub struct J1939Addr {
    pub interface_index: u32,
    pub name: J1939Name,
    pub pgn: J1939Pgn,
    pub addr: J1939Address,
}

impl J1939Addr {
    /// Create a new J1939 address with specified interface and PGN
    pub fn new(interface_index: u32, pgn: J1939Pgn) -> Self {
        Self {
            interface_index,
            name: 0,
            pgn,
            addr: J1939_NO_ADDR,
        }
    }

    /// Set the J1939 address
    pub fn with_address(mut self, addr: J1939Address) -> Self {
        self.addr = addr;
        self
    }

    /// Set the J1939 NAME
    pub fn with_name(mut self, name: J1939Name) -> Self {
        self.name = name;
        self
    }

    /// Convert to libc sockaddr_can structure
    pub(crate) fn to_sockaddr_can(self) -> libc::sockaddr_can {
        // SAFETY: We safely zero-initialize the sockaddr_can structure before populating it.
        let mut addr: libc::sockaddr_can = unsafe { std::mem::zeroed() };
        addr.can_family = libc::AF_CAN as u16;
        addr.can_ifindex = self.interface_index as i32;
        addr.can_addr.j1939.name = self.name;
        addr.can_addr.j1939.pgn = self.pgn;
        addr.can_addr.j1939.addr = self.addr;
        addr
    }

    /// Create from libc sockaddr_can structure
    pub(crate) fn from_sockaddr_can(addr: &libc::sockaddr_can, interface_index: u32) -> Self {
        // SAFETY: We are reading from a union `can_addr.j1939`. This is safe because
        // we assume the caller has verified `can_family == AF_CAN` and the socket is a J1939
        // socket.
        unsafe {
            Self {
                interface_index,
                name: addr.can_addr.j1939.name,
                pgn: addr.can_addr.j1939.pgn,
                addr: addr.can_addr.j1939.addr,
            }
        }
    }
}

// SCM timestamping types (uapi/linux/net_tstamp.h). Not exposed by `libc`, but
// stable kernel UAPI. Used to distinguish TX status events carried with
// `SO_EE_ORIGIN_TIMESTAMPING`.
const SCM_TSTAMP_SND: u32 = 0;
const SCM_TSTAMP_SCHED: u32 = 1;
const SCM_TSTAMP_ACK: u32 = 2;

/// A J1939 transfer-status event read from the socket error queue.
///
/// The kernel j1939 stack runs *every* transmit and multi-frame receive as a
/// session and reports its lifecycle out-of-band on the error queue (enabled
/// via [`J1939Socket::set_errqueue`]). A plain `send()` returning `Ok` means
/// the transfer was *queued*; these events report what actually happened on
/// the wire.
///
/// `tskey` correlates a TX event back to a specific transmit when per-send id
/// tagging is enabled; it is `0` otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum J1939TransferEvent {
    /// TX session handed to the CAN driver (scheduled). `tskey` identifies it.
    TxScheduled { tskey: u32 },
    /// TX session completed / acknowledged. `tskey` identifies it.
    TxAck { tskey: u32 },
    /// TX session aborted. `errno` is the kernel error for the abort.
    TxAbort { tskey: u32, errno: i32 },
    /// Inbound TP/ETP transfer started (Request To Send received).
    RxRts,
    /// Inbound ETP data page offset notification.
    RxDpo,
    /// Inbound transfer aborted. `errno` is the kernel error for the abort.
    RxAbort { errno: i32 },
    /// An error-queue entry we do not specifically model.
    Other { origin: u8, info: u32, errno: i32 },
}

/// J1939 socket wrapper providing safe interface to CAN J1939 sockets
pub struct J1939Socket {
    fd: RawFd,
}

impl J1939Socket {
    /// Create a new blocking J1939 socket.
    ///
    /// `recv`/`send` will block the calling thread until the operation
    /// completes. Suitable for synchronous, `epoll`-driven event loops where
    /// the socket is only read after readiness has been confirmed.
    ///
    /// For use inside an async runtime, prefer [`J1939Socket::new_nonblocking`]
    /// combined with [`AsyncJ1939Socket`](crate::j1939_async::AsyncJ1939Socket).
    pub fn new() -> io::Result<Self> {
        Self::new_with_flags(0)
    }

    /// Create a new non-blocking J1939 socket.
    ///
    /// `recv`/`send` will return [`io::ErrorKind::WouldBlock`] instead of
    /// blocking when the operation cannot complete immediately. This is the
    /// constructor required to register the socket with a reactor (e.g.
    /// `tokio`'s [`AsyncFd`](tokio::io::unix::AsyncFd)).
    pub fn new_nonblocking() -> io::Result<Self> {
        Self::new_with_flags(libc::SOCK_NONBLOCK)
    }

    fn new_with_flags(extra_flags: libc::c_int) -> io::Result<Self> {
        // SAFETY: socket() is safe to call. We use AF_CAN, SOCK_DGRAM, and CAN_J1939.
        let fd = unsafe {
            libc::socket(
                libc::AF_CAN,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | extra_flags,
                libc::CAN_J1939,
            )
        };

        if fd < 0 {
            return Err(io::Error::last_os_error());
        }

        Ok(Self { fd })
    }

    /// Bind the socket to a J1939 address
    pub fn bind(&self, addr: &J1939Addr) -> io::Result<()> {
        let sockaddr = addr.to_sockaddr_can();

        // SAFETY: `sockaddr` is a valid `sockaddr_can` struct, and we pass its
        // exact size. `bind` will only read from this pointer.
        let ret = unsafe {
            libc::bind(
                self.fd,
                &sockaddr as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_can>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Set socket send priority
    pub fn set_priority(&self, priority: u8) -> io::Result<()> {
        let priority = priority as i32;
        // SAFETY: We pass a valid pointer to the `priority` local variable and its exact size.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_CAN_J1939,
                libc::SO_J1939_SEND_PRIO,
                &priority as *const _ as *const libc::c_void,
                std::mem::size_of::<i32>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Set socket filters
    pub fn set_filter(&self, filters: &[libc::j1939_filter]) -> io::Result<()> {
        // SAFETY: We pass a valid pointer to a contiguous array of `j1939_filter` structs
        // and specify the exact byte length of the slice.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_CAN_J1939,
                libc::SO_J1939_FILTER,
                filters.as_ptr() as *const libc::c_void,
                std::mem::size_of_val(filters) as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Enable broadcast mode
    pub fn set_broadcast(&self, enable: bool) -> io::Result<()> {
        let value = if enable { 1i32 } else { 0i32 };
        // SAFETY: We pass a valid pointer to the `value` local variable and its exact size.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_SOCKET,
                libc::SO_BROADCAST,
                &value as *const _ as *const libc::c_void,
                std::mem::size_of::<i32>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Enable promiscuous mode
    pub fn set_promisc(&self, enable: bool) -> io::Result<()> {
        let value = if enable { 1i32 } else { 0i32 };
        // SO_J1939_PROMISC is 2
        // SAFETY: We pass a valid pointer to the `value` local variable and its exact size.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                libc::SOL_CAN_J1939,
                2,
                &value as *const _ as *const libc::c_void,
                std::mem::size_of::<i32>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Enable or disable delivery of transfer-status events on the socket
    /// error queue.
    ///
    /// When enabled, the kernel queues per-session TX/RX status (scheduled,
    /// acked, aborted) that can be drained with [`J1939Socket::recv_errqueue`].
    ///
    /// Two socket options are required and set together:
    /// * `SO_J1939_ERRQUEUE` - opt into the J1939 error queue at all.
    /// * `SO_TIMESTAMPING` - the kernel j1939 stack additionally gates each event type on the
    ///   matching timestamping flag (see `__j1939_sk_errqueue` in `net/can/j1939/socket.c`):
    ///   TX-scheduled needs `SOF_TIMESTAMPING_TX_SCHED`, TX-ack needs `SOF_TIMESTAMPING_TX_ACK`,
    ///   and RX events need `SOF_TIMESTAMPING_RX_SOFTWARE`. (TX-abort is delivered unconditionally
    ///   once the error queue is enabled.) Without these flags only aborts would ever surface.
    pub fn set_errqueue(&self, enable: bool) -> io::Result<()> {
        let errq = if enable { 1i32 } else { 0i32 };
        self.setsockopt_i32(libc::SOL_CAN_J1939, libc::SO_J1939_ERRQUEUE, errq)?;

        let tsflags: u32 = if enable {
            libc::SOF_TIMESTAMPING_TX_SCHED
                | libc::SOF_TIMESTAMPING_TX_ACK
                | libc::SOF_TIMESTAMPING_RX_SOFTWARE
                | libc::SOF_TIMESTAMPING_SOFTWARE
                | libc::SOF_TIMESTAMPING_OPT_CMSG
                | libc::SOF_TIMESTAMPING_OPT_ID
        } else {
            0
        };
        self.setsockopt_i32(libc::SOL_SOCKET, libc::SO_TIMESTAMPING, tsflags as i32)?;
        Ok(())
    }

    /// Set an integer-valued socket option.
    fn setsockopt_i32(
        &self,
        level: libc::c_int,
        optname: libc::c_int,
        value: i32,
    ) -> io::Result<()> {
        // SAFETY: We pass a valid pointer to `value` and its exact size.
        let ret = unsafe {
            libc::setsockopt(
                self.fd,
                level,
                optname,
                &value as *const _ as *const libc::c_void,
                std::mem::size_of::<i32>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Toggle the non-blocking flag (`O_NONBLOCK`) on the socket.
    pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        // SAFETY: F_GETFL takes no extra arguments and only reads flags.
        let flags = unsafe { libc::fcntl(self.fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }

        let new_flags = if nonblocking {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };

        // SAFETY: F_SETFL with a valid flag bitmask is safe.
        let ret = unsafe { libc::fcntl(self.fd, libc::F_SETFL, new_flags) };
        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Send data to a specific J1939 address (blocking send-buffer wait).
    ///
    /// Note: the J1939 stack may sleep inside `sendmsg` while it waits for
    /// send-buffer space (`SO_SNDBUF`), independently of the socket's
    /// `O_NONBLOCK` flag. To make this honor non-blocking semantics from within
    /// an async runtime, use [`J1939Socket::send_dontwait`], which passes
    /// `MSG_DONTWAIT`.
    pub fn send(&self, buf: &[u8], addr: &J1939Addr) -> io::Result<usize> {
        self.send_with_flags(buf, addr, 0)
    }

    /// Send data with `MSG_DONTWAIT`, returning [`io::ErrorKind::WouldBlock`]
    /// (`EAGAIN`) when send-buffer space is unavailable instead of sleeping.
    ///
    /// This is the send primitive used by the async wrapper: the kernel j1939
    /// `sendmsg` path can block on `sock_alloc_send_skb` even on an
    /// `O_NONBLOCK` socket, so the non-blocking intent must be expressed per
    /// call via `MSG_DONTWAIT`.
    pub fn send_dontwait(&self, buf: &[u8], addr: &J1939Addr) -> io::Result<usize> {
        self.send_with_flags(buf, addr, libc::MSG_DONTWAIT)
    }

    fn send_with_flags(
        &self,
        buf: &[u8],
        addr: &J1939Addr,
        flags: libc::c_int,
    ) -> io::Result<usize> {
        let sockaddr = addr.to_sockaddr_can();

        // SAFETY: `buf.as_ptr()` points to a valid slice of length `buf.len()`.
        // `sockaddr` is a valid `sockaddr_can` struct passed by reference.
        let ret = unsafe {
            libc::sendto(
                self.fd,
                buf.as_ptr() as *const libc::c_void,
                buf.len(),
                flags,
                &sockaddr as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_can>() as libc::socklen_t,
            )
        };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(ret as usize)
        }
    }

    /// Receive data from the socket
    pub fn recv(&self, buf: &mut [u8]) -> io::Result<(usize, J1939Addr)> {
        // SAFETY: Safely zero-initialize before passing to recvfrom.
        let mut peer_addr: libc::sockaddr_can = unsafe { std::mem::zeroed() };
        let mut peer_addr_len = std::mem::size_of::<libc::sockaddr_can>() as libc::socklen_t;

        // SAFETY: `buf.as_mut_ptr()` points to a mutable slice of length `buf.len()`.
        // `peer_addr` and `peer_addr_len` are valid mutable pointers.
        let ret = unsafe {
            libc::recvfrom(
                self.fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
                0,
                &mut peer_addr as *mut _ as *mut libc::sockaddr,
                &mut peer_addr_len,
            )
        };

        if ret < 0 {
            return Err(io::Error::last_os_error());
        }

        let interface_index = peer_addr.can_ifindex as u32;
        let addr = J1939Addr::from_sockaddr_can(&peer_addr, interface_index);

        Ok((ret as usize, addr))
    }

    /// Drain one transfer-status event from the socket error queue.
    ///
    /// Returns [`io::ErrorKind::WouldBlock`] when the error queue is empty.
    /// Requires [`J1939Socket::set_errqueue(true)`](Self::set_errqueue).
    ///
    /// Performs a `recvmsg(MSG_ERRQUEUE)` and parses the `SCM_J1939_ERRQUEUE`
    /// control message (a `sock_extended_err`) into a typed
    /// [`J1939TransferEvent`]. The original frame payload is discarded into a
    /// scratch buffer; only the status is reported.
    pub fn recv_errqueue(&self) -> io::Result<J1939TransferEvent> {
        // Scratch space for the (echoed) payload; we only care about the cmsg.
        let mut data_buf = [0u8; 16];
        let mut iov = libc::iovec {
            iov_base: data_buf.as_mut_ptr() as *mut libc::c_void,
            iov_len: data_buf.len(),
        };

        // Control buffer large enough for one sock_extended_err cmsg plus any
        // accompanying timestamp/opt-stats cmsgs.
        let mut cmsg_buf = [0u8; 256];

        // SAFETY: zero-initialize msghdr, then populate the fields we use.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = cmsg_buf.len();

        // SAFETY: `msg` describes valid, sized buffers owned by this stack
        // frame for the duration of the call.
        let ret = unsafe { libc::recvmsg(self.fd, &mut msg, libc::MSG_ERRQUEUE) };
        if ret < 0 {
            return Err(io::Error::last_os_error());
        }

        // Walk the control messages looking for the J1939 extended error.
        // SAFETY: We iterate the cmsg list using the libc CMSG_* helpers over
        // the buffer we provided; each access is bounds-checked by the macros.
        unsafe {
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                let level = (*cmsg).cmsg_level;
                let ctype = (*cmsg).cmsg_type;
                if level == libc::SOL_CAN_J1939 && ctype == libc::SCM_J1939_ERRQUEUE {
                    let data = libc::CMSG_DATA(cmsg);
                    let mut ee: libc::sock_extended_err = std::mem::zeroed();
                    std::ptr::copy_nonoverlapping(
                        data,
                        &mut ee as *mut _ as *mut u8,
                        std::mem::size_of::<libc::sock_extended_err>(),
                    );
                    return Ok(decode_extended_err(&ee));
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }

        // Errqueue datagram with no J1939 status cmsg: nothing actionable.
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "no J1939 errqueue control message",
        ))
    }

    /// Get the raw file descriptor
    pub fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl AsRawFd for J1939Socket {
    fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl Drop for J1939Socket {
    fn drop(&mut self) {
        if self.fd >= 0 {
            // SAFETY: We only close a valid file descriptor owned by this struct.
            unsafe {
                libc::close(self.fd);
            }
        }
    }
}

/// Map a kernel `sock_extended_err` from a J1939 error-queue message into a
/// typed [`J1939TransferEvent`].
///
/// Mirrors `__j1939_sk_errqueue()` in `net/can/j1939/socket.c`:
/// * TX status uses `SO_EE_ORIGIN_TIMESTAMPING` with `ee_info` = `SCM_TSTAMP_{SCHED,ACK}`; aborts
///   use `SO_EE_ORIGIN_LOCAL` with `ee_info = J1939_EE_INFO_TX_ABORT` and `ee_errno =
///   session->err`.
/// * RX status uses `SO_EE_ORIGIN_LOCAL` with `ee_info` = `J1939_EE_INFO_RX_{RTS,DPO,ABORT}`.
/// * `ee_data` carries `session->tskey` for TX correlation.
fn decode_extended_err(ee: &libc::sock_extended_err) -> J1939TransferEvent {
    let errno = ee.ee_errno as i32;
    let info = ee.ee_info;
    let tskey = ee.ee_data;

    match ee.ee_origin {
        libc::SO_EE_ORIGIN_TIMESTAMPING => match info {
            SCM_TSTAMP_SCHED => J1939TransferEvent::TxScheduled { tskey },
            SCM_TSTAMP_ACK => J1939TransferEvent::TxAck { tskey },
            SCM_TSTAMP_SND => J1939TransferEvent::TxScheduled { tskey },
            _ => J1939TransferEvent::Other {
                origin: ee.ee_origin,
                info,
                errno,
            },
        },
        libc::SO_EE_ORIGIN_LOCAL => match info {
            x if x == libc::J1939_EE_INFO_TX_ABORT as u32 => {
                J1939TransferEvent::TxAbort { tskey, errno }
            }
            x if x == libc::J1939_EE_INFO_RX_RTS as u32 => J1939TransferEvent::RxRts,
            x if x == libc::J1939_EE_INFO_RX_DPO as u32 => J1939TransferEvent::RxDpo,
            x if x == libc::J1939_EE_INFO_RX_ABORT as u32 => J1939TransferEvent::RxAbort { errno },
            _ => J1939TransferEvent::Other {
                origin: ee.ee_origin,
                info,
                errno,
            },
        },
        origin => J1939TransferEvent::Other {
            origin,
            info,
            errno,
        },
    }
}

/// Helper to convert interface name to index
pub fn interface_name_to_index(name: &str) -> io::Result<u32> {
    let c_name =
        std::ffi::CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;

    // SAFETY: We pass a valid null-terminated C string to `if_nametoindex`.
    let index = unsafe { libc::if_nametoindex(c_name.as_ptr()) };

    if index == 0 {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Interface {name} not found"),
        ))
    } else {
        Ok(index)
    }
}

pub const EPOLLIN: u32 = libc::EPOLLIN as u32;

#[derive(Clone, Copy, Default)]
pub struct EpollEvent {
    pub events: u32,
    pub data: u64,
}

/// Epoll wrapper for event-driven I/O
pub struct Epoll {
    fd: RawFd,
}

impl Epoll {
    /// Create a new epoll instance
    pub fn new() -> io::Result<Self> {
        // SAFETY: `epoll_create1` is safe to call.
        let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd })
    }

    /// Add signalfd for SIGINT and SIGTERM to the epoll instance
    pub fn add_signalfd(&self) -> io::Result<RawFd> {
        // SAFETY: We manipulate signal masks and create a signalfd using valid libc calls.
        let fd = unsafe {
            let mut mask: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut mask);
            libc::sigaddset(&mut mask, libc::SIGINT);
            libc::sigaddset(&mut mask, libc::SIGTERM);
            libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut());

            libc::signalfd(-1, &mask, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC)
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        self.add(fd, EPOLLIN)?;
        Ok(fd)
    }

    /// Add a file descriptor to the epoll instance
    pub fn add(&self, fd: RawFd, events: u32) -> io::Result<()> {
        let mut event = libc::epoll_event {
            events,
            u64: fd as u64,
        };

        // SAFETY: `epoll_ctl` takes a valid fd and a valid pointer to an `epoll_event` struct.
        let ret = unsafe { libc::epoll_ctl(self.fd, libc::EPOLL_CTL_ADD, fd, &mut event) };

        if ret < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Wait for events
    pub fn wait(&self, events: &mut [EpollEvent], timeout_ms: i32) -> io::Result<usize> {
        let mut libc_events = vec![libc::epoll_event { events: 0, u64: 0 }; events.len()];
        // SAFETY: `epoll_wait` takes a valid array of `epoll_event` structs and its length.
        let ret = unsafe {
            libc::epoll_wait(
                self.fd,
                libc_events.as_mut_ptr(),
                libc_events.len() as i32,
                timeout_ms,
            )
        };

        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                Ok(0)
            } else {
                Err(err)
            }
        } else {
            let nfds = ret as usize;
            for i in 0..nfds {
                events[i].events = libc_events[i].events;
                events[i].data = libc_events[i].u64;
            }
            Ok(nfds)
        }
    }

    /// Get the raw file descriptor
    pub fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl AsRawFd for Epoll {
    fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl Drop for Epoll {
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
    fn test_j1939_addr_creation() {
        let addr = J1939Addr::new(1, 0xFEE6).with_address(0x80);
        assert_eq!(addr.interface_index, 1);
        assert_eq!(addr.pgn, 0xFEE6);
        assert_eq!(addr.addr, 0x80);
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn test_j1939_socket_creation() {
        // This test requires CAN_J1939 support in the kernel
        // It may fail on systems without J1939 support
        match J1939Socket::new() {
            Ok(sock) => {
                assert!(sock.as_raw_fd() >= 0);
            }
            Err(e) => {
                // Expected on systems without J1939 support
                println!("J1939 socket creation failed (may be expected): {e}");
            }
        }
    }

    fn make_ee(origin: u8, info: u32, errno: u32, data: u32) -> libc::sock_extended_err {
        // SAFETY: sock_extended_err is plain old data; zeroing is valid.
        let mut ee: libc::sock_extended_err = unsafe { std::mem::zeroed() };
        ee.ee_origin = origin;
        ee.ee_info = info;
        ee.ee_errno = errno;
        ee.ee_data = data;
        ee
    }

    #[test]
    fn test_decode_extended_err_tx_status() {
        let sched = make_ee(libc::SO_EE_ORIGIN_TIMESTAMPING, SCM_TSTAMP_SCHED, 0, 42);
        assert_eq!(
            decode_extended_err(&sched),
            J1939TransferEvent::TxScheduled { tskey: 42 }
        );

        let ack = make_ee(libc::SO_EE_ORIGIN_TIMESTAMPING, SCM_TSTAMP_ACK, 0, 42);
        assert_eq!(
            decode_extended_err(&ack),
            J1939TransferEvent::TxAck { tskey: 42 }
        );
    }

    #[test]
    fn test_decode_extended_err_aborts() {
        let tx_abort = make_ee(
            libc::SO_EE_ORIGIN_LOCAL,
            libc::J1939_EE_INFO_TX_ABORT as u32,
            libc::EIO as u32,
            7,
        );
        assert_eq!(
            decode_extended_err(&tx_abort),
            J1939TransferEvent::TxAbort {
                tskey: 7,
                errno: libc::EIO
            }
        );

        let rx_abort = make_ee(
            libc::SO_EE_ORIGIN_LOCAL,
            libc::J1939_EE_INFO_RX_ABORT as u32,
            libc::EILSEQ as u32,
            0,
        );
        assert_eq!(
            decode_extended_err(&rx_abort),
            J1939TransferEvent::RxAbort {
                errno: libc::EILSEQ
            }
        );
    }

    #[test]
    fn test_decode_extended_err_rx_progress() {
        let rts = make_ee(
            libc::SO_EE_ORIGIN_LOCAL,
            libc::J1939_EE_INFO_RX_RTS as u32,
            0,
            0,
        );
        assert_eq!(decode_extended_err(&rts), J1939TransferEvent::RxRts);

        let dpo = make_ee(
            libc::SO_EE_ORIGIN_LOCAL,
            libc::J1939_EE_INFO_RX_DPO as u32,
            0,
            0,
        );
        assert_eq!(decode_extended_err(&dpo), J1939TransferEvent::RxDpo);
    }
}
