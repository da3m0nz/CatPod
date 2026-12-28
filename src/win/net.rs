//! Network connections and listening ports, with the process that owns each.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TcpState {
    Listening,
    Established,
    /// Opening or closing.
    Other(u32),
}

#[derive(Clone, Debug)]
pub struct Connection {
    pub protocol: Protocol,
    pub local: (IpAddr, u16),
    /// None for UDP and for listening sockets.
    pub remote: Option<(IpAddr, u16)>,
    pub state: Option<TcpState>,
    pub pid: u32,
}

impl Connection {
    /// Only IPv4 TCP connections can be closed; Windows has no call for the rest.
    pub fn can_close(&self) -> bool {
        self.protocol == Protocol::Tcp && self.remote.is_some() && matches!(self.local.0, IpAddr::V4(_))
    }
}

fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn table(call: impl Fn(Option<*mut core::ffi::c_void>, &mut u32) -> u32) -> Option<(Vec<u64>, usize)> {
    let mut size = 0u32;
    let _ = call(None, &mut size);
    for _ in 0..4 {
        let mut buffer = vec![0u64; size as usize / 8 + 64];
        size = (buffer.len() * 8) as u32;
        let status = call(Some(buffer.as_mut_ptr().cast()), &mut size);
        if status == NO_ERROR.0 {
            let count = unsafe { *(buffer.as_ptr() as *const u32) } as usize;
            return Some((buffer, count));
        }
        if status != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
    }
    None
}

/// Every TCP connection and listening port, and every UDP port, IPv4 and IPv6.
pub fn list() -> Vec<Connection> {
    let mut out = Vec::new();
    unsafe {
        if let Some((buffer, count)) = table(|b, s| GetExtendedTcpTable(b, s, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_ALL, 0)) {
            let rows = std::slice::from_raw_parts((*(buffer.as_ptr() as *const MIB_TCPTABLE_OWNER_PID)).table.as_ptr(), count);
            for r in rows {
                let state = tcp_state(r.dwState);
                let listening = state == TcpState::Listening;
                out.push(Connection {
                    protocol: Protocol::Tcp,
                    local: (IpAddr::V4(Ipv4Addr::from(u32::from_be(r.dwLocalAddr))), port(r.dwLocalPort)),
                    remote: (!listening).then(|| (IpAddr::V4(Ipv4Addr::from(u32::from_be(r.dwRemoteAddr))), port(r.dwRemotePort))),
                    state: Some(state),
                    pid: r.dwOwningPid,
                });
            }
        }
        if let Some((buffer, count)) = table(|b, s| GetExtendedTcpTable(b, s, false, AF_INET6.0 as u32, TCP_TABLE_OWNER_PID_ALL, 0)) {
            let rows = std::slice::from_raw_parts((*(buffer.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID)).table.as_ptr(), count);
            for r in rows {
                let state = tcp_state(r.dwState);
                let listening = state == TcpState::Listening;
                out.push(Connection {
                    protocol: Protocol::Tcp,
                    local: (IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)), port(r.dwLocalPort)),
                    remote: (!listening).then(|| (IpAddr::V6(Ipv6Addr::from(r.ucRemoteAddr)), port(r.dwRemotePort))),
                    state: Some(state),
                    pid: r.dwOwningPid,
                });
            }
        }
        if let Some((buffer, count)) = table(|b, s| GetExtendedUdpTable(b, s, false, AF_INET.0 as u32, UDP_TABLE_OWNER_PID, 0)) {
            let rows = std::slice::from_raw_parts((*(buffer.as_ptr() as *const MIB_UDPTABLE_OWNER_PID)).table.as_ptr(), count);
            for r in rows {
                out.push(Connection {
                    protocol: Protocol::Udp,
                    local: (IpAddr::V4(Ipv4Addr::from(u32::from_be(r.dwLocalAddr))), port(r.dwLocalPort)),
                    remote: None,
                    state: None,
                    pid: r.dwOwningPid,
                });
            }
        }
        if let Some((buffer, count)) = table(|b, s| GetExtendedUdpTable(b, s, false, AF_INET6.0 as u32, UDP_TABLE_OWNER_PID, 0)) {
            let rows = std::slice::from_raw_parts((*(buffer.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID)).table.as_ptr(), count);
            for r in rows {
                out.push(Connection {
                    protocol: Protocol::Udp,
                    local: (IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)), port(r.dwLocalPort)),
                    remote: None,
                    state: None,
                    pid: r.dwOwningPid,
                });
            }
        }
    }
    out
}

fn tcp_state(raw: u32) -> TcpState {
    match MIB_TCP_STATE(raw as i32) {
        MIB_TCP_STATE_LISTEN => TcpState::Listening,
        MIB_TCP_STATE_ESTAB => TcpState::Established,
        _ => TcpState::Other(raw),
    }
}

/// "192.168.1.5:443", "[::1]:80", or "*:53" for any address.
pub fn address((ip, port): (IpAddr, u16)) -> String {
    match ip {
        IpAddr::V4(v4) if v4.is_unspecified() => format!("*:{port}"),
        IpAddr::V6(v6) if v6.is_unspecified() => format!("*:{port}"),
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    }
}

/// Closes an IPv4 TCP connection. `Err(true)` means it needs administrator rights.
pub fn close(local: (Ipv4Addr, u16), remote: (Ipv4Addr, u16)) -> Result<(), bool> {
    let row = MIB_TCPROW_LH {
        Anonymous: MIB_TCPROW_LH_0 { State: MIB_TCP_STATE_DELETE_TCB },
        dwLocalAddr: u32::from(local.0).to_be(),
        dwLocalPort: (local.1.to_be()) as u32,
        dwRemoteAddr: u32::from(remote.0).to_be(),
        dwRemotePort: (remote.1.to_be()) as u32,
    };
    let status = unsafe { SetTcpEntry(&row) };
    match status {
        0 => Ok(()),
        5 | 317 => Err(true),
        _ => Err(false),
    }
}
