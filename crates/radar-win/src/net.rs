//! Listening TCP and bound UDP port mapping (IPv4 + IPv6) via Windows IP Helper APIs
//! (`GetExtendedTcpTable` / `GetExtendedUdpTable`).
//!
//! Address/port decoding and deduplication/sorting live outside `#[cfg(windows)]` so unit tests
//! verify byte-order handling on Linux hosts as well.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};

use radar_core::{PortBinding, Protocol};

/// Convert a Windows IP Helper `dwLocalPort` (network byte order stored in the low 16 bits)
/// to host byte order.
#[inline]
pub fn decode_win_port(raw_dword: u32) -> u16 {
    u16::from_be((raw_dword & 0xFFFF) as u16)
}

/// Convert a Windows IP Helper `dwLocalAddr` (IPv4 network-byte-order `u32`) to an IPv4 string.
#[inline]
pub fn decode_ipv4_addr(raw_addr: u32) -> String {
    Ipv4Addr::from(raw_addr.to_ne_bytes()).to_string()
}

/// Convert a Windows IP Helper `ucLocalAddr` (`[u8; 16]` IPv6 address) to a canonical IPv6 string.
#[inline]
pub fn decode_ipv6_addr(raw_addr: [u8; 16]) -> String {
    Ipv6Addr::from(raw_addr).to_string()
}

/// Deduplicate and deterministically sort a process's port bindings by
/// `(port, protocol, is_ipv6, local_addr)`.
pub fn dedup_and_sort_ports(ports: &mut Vec<PortBinding>) {
    ports.sort_by(|a, b| {
        a.port
            .cmp(&b.port)
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| a.is_ipv6.cmp(&b.is_ipv6))
            .then_with(|| a.local_addr.cmp(&b.local_addr))
    });
    ports.dedup();
}

/// Insert a decoded binding into a PID-keyed port map, skipping port `0` (unbound placeholders).
pub fn insert_binding(
    map: &mut HashMap<u32, Vec<PortBinding>>,
    pid: u32,
    protocol: Protocol,
    local_addr: String,
    port: u16,
    is_ipv6: bool,
) {
    if port == 0 {
        return;
    }
    map.entry(pid).or_default().push(PortBinding {
        protocol,
        local_addr,
        port,
        is_ipv6,
    });
}

/// Finalize all per-PID binding vectors with deduplication and deterministic sorting.
pub fn finalize_port_map(map: &mut HashMap<u32, Vec<PortBinding>>) {
    for bindings in map.values_mut() {
        dedup_and_sort_ports(bindings);
    }
}

#[cfg(windows)]
mod win_impl {
    use std::collections::HashMap;
    use std::mem::size_of;

    use radar_core::{PortBinding, Protocol};
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
        UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    use super::{
        decode_ipv4_addr, decode_ipv6_addr, decode_win_port, finalize_port_map, insert_binding,
    };

    const INITIAL_TABLE_BUF_U32S: usize = (32 * 1024) / size_of::<u32>();
    const MAX_TABLE_BUF_BYTES: usize = 64 * 1024 * 1024;
    const MAX_TABLE_RETRIES: usize = 8;

    /// Reusable 4-byte-aligned IP Helper table collector for listening TCP & bound UDP ports
    /// across IPv4 and IPv6.
    #[derive(Debug)]
    pub struct PortCollector {
        buf: Vec<u32>,
    }

    impl Default for PortCollector {
        fn default() -> Self {
            Self {
                buf: vec![0u32; INITIAL_TABLE_BUF_U32S],
            }
        }
    }

    impl PortCollector {
        pub fn new() -> Self {
            Self::default()
        }

        /// Query IPv4 + IPv6 listening TCP sockets and bound UDP sockets, returning a deduplicated
        /// and sorted `pid -> Vec<PortBinding>` map.
        ///
        /// Any individual table failure (e.g., IPv6 disabled on host) is appended to `warnings`
        /// rather than failing the whole snapshot.
        pub fn collect(&mut self, warnings: &mut Vec<String>) -> HashMap<u32, Vec<PortBinding>> {
            let mut map: HashMap<u32, Vec<PortBinding>> = HashMap::new();

            if let Err(err) = self.collect_tcp4(&mut map) {
                warnings.push(format!("TCP IPv4 port scan skipped: {err}"));
            }
            if let Err(err) = self.collect_tcp6(&mut map) {
                warnings.push(format!("TCP IPv6 port scan skipped: {err}"));
            }
            if let Err(err) = self.collect_udp4(&mut map) {
                warnings.push(format!("UDP IPv4 port scan skipped: {err}"));
            }
            if let Err(err) = self.collect_udp6(&mut map) {
                warnings.push(format!("UDP IPv6 port scan skipped: {err}"));
            }

            finalize_port_map(&mut map);
            map
        }

        fn buf_bytes(&self, valid: usize) -> &[u8] {
            let byte_len = self.buf.len() * size_of::<u32>();
            let clamped = valid.min(byte_len);
            // SAFETY: `self.buf` is a contiguous initialized `Vec<u32>` of `byte_len` bytes.
            unsafe { std::slice::from_raw_parts(self.buf.as_ptr() as *const u8, clamped) }
        }

        fn query_table<F>(&mut self, mut call: F) -> Result<usize, u32>
        where
            F: FnMut(*mut core::ffi::c_void, *mut u32) -> u32,
        {
            if self.buf.is_empty() {
                self.buf.resize(INITIAL_TABLE_BUF_U32S, 0);
            }

            for _ in 0..MAX_TABLE_RETRIES {
                let byte_len = self.buf.len() * size_of::<u32>();
                let mut size = byte_len.min(u32::MAX as usize) as u32;
                let status = call(self.buf.as_mut_ptr().cast(), &mut size);
                if status == NO_ERROR {
                    return Ok((size as usize).min(byte_len));
                }
                if status == ERROR_INSUFFICIENT_BUFFER {
                    let needed = (size as usize)
                        .max(byte_len.saturating_mul(2))
                        .saturating_add(4096)
                        .min(MAX_TABLE_BUF_BYTES);
                    let words = needed.div_ceil(size_of::<u32>());
                    if words <= self.buf.len() {
                        return Err(ERROR_INSUFFICIENT_BUFFER);
                    }
                    self.buf.resize(words, 0);
                    continue;
                }
                return Err(status);
            }
            Err(ERROR_INSUFFICIENT_BUFFER)
        }

        fn collect_tcp4(&mut self, map: &mut HashMap<u32, Vec<PortBinding>>) -> Result<(), u32> {
            let valid = self.query_table(|ptr, size| unsafe {
                GetExtendedTcpTable(
                    ptr,
                    size,
                    0,
                    AF_INET as u32,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            })?;
            parse_rows::<MIB_TCPROW_OWNER_PID>(self.buf_bytes(valid), |row| {
                let port = decode_win_port(row.dwLocalPort);
                let addr = decode_ipv4_addr(row.dwLocalAddr);
                insert_binding(map, row.dwOwningPid, Protocol::Tcp, addr, port, false);
            });
            Ok(())
        }

        fn collect_tcp6(&mut self, map: &mut HashMap<u32, Vec<PortBinding>>) -> Result<(), u32> {
            let valid = self.query_table(|ptr, size| unsafe {
                GetExtendedTcpTable(
                    ptr,
                    size,
                    0,
                    AF_INET6 as u32,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            })?;
            parse_rows::<MIB_TCP6ROW_OWNER_PID>(self.buf_bytes(valid), |row| {
                let port = decode_win_port(row.dwLocalPort);
                let addr = decode_ipv6_addr(row.ucLocalAddr);
                insert_binding(map, row.dwOwningPid, Protocol::Tcp, addr, port, true);
            });
            Ok(())
        }

        fn collect_udp4(&mut self, map: &mut HashMap<u32, Vec<PortBinding>>) -> Result<(), u32> {
            let valid = self.query_table(|ptr, size| unsafe {
                GetExtendedUdpTable(ptr, size, 0, AF_INET as u32, UDP_TABLE_OWNER_PID, 0)
            })?;
            parse_rows::<MIB_UDPROW_OWNER_PID>(self.buf_bytes(valid), |row| {
                let port = decode_win_port(row.dwLocalPort);
                let addr = decode_ipv4_addr(row.dwLocalAddr);
                insert_binding(map, row.dwOwningPid, Protocol::Udp, addr, port, false);
            });
            Ok(())
        }

        fn collect_udp6(&mut self, map: &mut HashMap<u32, Vec<PortBinding>>) -> Result<(), u32> {
            let valid = self.query_table(|ptr, size| unsafe {
                GetExtendedUdpTable(ptr, size, 0, AF_INET6 as u32, UDP_TABLE_OWNER_PID, 0)
            })?;
            parse_rows::<MIB_UDP6ROW_OWNER_PID>(self.buf_bytes(valid), |row| {
                let port = decode_win_port(row.dwLocalPort);
                let addr = decode_ipv6_addr(row.ucLocalAddr);
                insert_binding(map, row.dwOwningPid, Protocol::Udp, addr, port, true);
            });
            Ok(())
        }
    }

    fn parse_rows<T: Copy>(buf: &[u8], mut f: impl FnMut(&T)) {
        if buf.len() < size_of::<u32>() {
            return;
        }
        let count = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row_size = size_of::<T>();
        if row_size == 0 {
            return;
        }
        let max_rows = (buf.len() - size_of::<u32>()) / row_size;
        let actual_count = count.min(max_rows);
        for i in 0..actual_count {
            let offset = size_of::<u32>() + i * row_size;
            // SAFETY: `offset + row_size <= buf.len()` verified above; `read_unaligned` is alignment-safe.
            let row = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(offset) as *const T) };
            f(&row);
        }
    }
}

#[cfg(windows)]
pub use win_impl::PortCollector;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_windows_network_byte_order_ports() {
        let to_win_port = |port: u16| -> u32 {
            let be = port.to_be_bytes();
            u32::from_ne_bytes([be[0], be[1], 0, 0])
        };

        assert_eq!(decode_win_port(to_win_port(80)), 80);
        assert_eq!(decode_win_port(to_win_port(443)), 443);
        assert_eq!(decode_win_port(to_win_port(3000)), 3000);
        assert_eq!(decode_win_port(to_win_port(5432)), 5432);
        assert_eq!(decode_win_port(to_win_port(65535)), 65535);
        assert_eq!(decode_win_port(0), 0);
        // High 16 bits garbage must be masked off cleanly.
        assert_eq!(decode_win_port(to_win_port(8080) | 0xDEAD_0000), 8080);
    }

    #[test]
    fn converts_ipv4_and_ipv6_addresses() {
        let loopback_v4 = u32::from_ne_bytes([127, 0, 0, 1]);
        let any_v4 = u32::from_ne_bytes([0, 0, 0, 0]);
        let lan_v4 = u32::from_ne_bytes([192, 168, 1, 42]);

        assert_eq!(decode_ipv4_addr(loopback_v4), "127.0.0.1");
        assert_eq!(decode_ipv4_addr(any_v4), "0.0.0.0");
        assert_eq!(decode_ipv4_addr(lan_v4), "192.168.1.42");

        let any_v6 = [0u8; 16];
        let mut loopback_v6 = [0u8; 16];
        loopback_v6[15] = 1;
        let link_local_v6 = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

        assert_eq!(decode_ipv6_addr(any_v6), "::");
        assert_eq!(decode_ipv6_addr(loopback_v6), "::1");
        assert_eq!(decode_ipv6_addr(link_local_v6), "fe80::1");
    }

    #[test]
    fn deduplicates_sorts_and_skips_port_zero() {
        let mut map = HashMap::new();
        insert_binding(&mut map, 100, Protocol::Udp, "0.0.0.0".into(), 0, false);
        insert_binding(&mut map, 100, Protocol::Tcp, "::1".into(), 3000, true);
        insert_binding(&mut map, 100, Protocol::Tcp, "127.0.0.1".into(), 3000, false);
        insert_binding(&mut map, 100, Protocol::Tcp, "127.0.0.1".into(), 3000, false);
        insert_binding(&mut map, 100, Protocol::Udp, "0.0.0.0".into(), 5353, false);
        insert_binding(&mut map, 100, Protocol::Tcp, "0.0.0.0".into(), 80, false);
        finalize_port_map(&mut map);

        let bindings = &map[&100];
        assert_eq!(bindings.len(), 4);
        assert_eq!(bindings[0], PortBinding::tcp("0.0.0.0", 80));
        assert_eq!(bindings[1], PortBinding::tcp("127.0.0.1", 3000));
        assert_eq!(bindings[2], PortBinding::tcp("::1", 3000));
        assert_eq!(bindings[3], PortBinding::udp("0.0.0.0", 5353));
    }
}
