use std::mem::{offset_of, size_of};
use std::net::{Ipv4Addr, Ipv6Addr};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

pub(super) enum Listener {
    Open,
    Absent,
    Unverified,
}

pub(super) fn state(url: &url::Url) -> Listener {
    let Some(port) = url.port_or_known_default() else {
        return Listener::Unverified;
    };
    // A short loopback connect timeout on Windows can expire even when
    // nothing is listening. The TCP table distinguishes absence from a
    // listener that is slow to accept or respond to its queue endpoint.
    let v4 = |address: Ipv4Addr| {
        matching_rows(
            AF_INET.0.into(),
            offset_of!(MIB_TCPTABLE_OWNER_PID, table),
            size_of::<MIB_TCPROW_OWNER_PID>(),
            |row| {
                let local = offset_of!(MIB_TCPROW_OWNER_PID, dwLocalAddr);
                let ip = Ipv4Addr::from(<[u8; 4]>::try_from(&row[local..local + 4]).unwrap());
                port_matches(row, offset_of!(MIB_TCPROW_OWNER_PID, dwLocalPort), port)
                    && (ip.is_unspecified() || ip == address)
            },
        )
    };
    let v6 = |address: Ipv6Addr| {
        matching_rows(
            AF_INET6.0.into(),
            offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
            size_of::<MIB_TCP6ROW_OWNER_PID>(),
            |row| {
                let local = offset_of!(MIB_TCP6ROW_OWNER_PID, ucLocalAddr);
                let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&row[local..local + 16]).unwrap());
                port_matches(row, offset_of!(MIB_TCP6ROW_OWNER_PID, dwLocalPort), port)
                    && (ip.is_unspecified() || ip == address)
            },
        )
    };
    let present = match url.host() {
        Some(url::Host::Ipv4(address)) if address.is_loopback() => v4(address),
        Some(url::Host::Ipv6(address)) if address.is_loopback() => v6(address),
        Some(url::Host::Domain("localhost")) => match v4(Ipv4Addr::LOCALHOST) {
            Some(true) => Some(true),
            ipv4 => match v6(Ipv6Addr::LOCALHOST) {
                Some(false) => ipv4,
                result => result,
            },
        },
        _ => None,
    };
    match present {
        Some(true) => Listener::Open,
        Some(false) => Listener::Absent,
        None => Listener::Unverified,
    }
}

fn port_matches(row: &[u8], offset: usize, port: u16) -> bool {
    let network = u32::from_ne_bytes(row[offset..offset + 4].try_into().unwrap());
    u16::from_be(network as u16) == port
}

fn matching_rows(
    family: u32,
    table_offset: usize,
    row_size: usize,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<bool> {
    let mut size = 0;
    let class = TCP_TABLE_OWNER_PID_LISTENER;
    let code = unsafe { GetExtendedTcpTable(None, &mut size, false, family, class, 0) };
    if code != ERROR_INSUFFICIENT_BUFFER.0 {
        return None;
    }
    for _ in 0..2 {
        // Both Windows table layouts contain only byte arrays and DWORDs.
        // A DWORD buffer provides the alignment the Win32 call requires.
        let mut buffer = vec![0_u32; (size as usize).div_ceil(4)];
        let code = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                false,
                family,
                class,
                0,
            )
        };
        if code == NO_ERROR.0 {
            let count = *buffer.first()? as usize;
            let bytes = unsafe {
                std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 4)
            };
            let rows_end = table_offset.checked_add(count.checked_mul(row_size)?)?;
            let rows = bytes.get(table_offset..rows_end)?;
            return Some(rows.chunks_exact(row_size).any(matches));
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
    }
    None
}
