//! Pure-Rust IPv4/IPv6 CIDR parsing and cross-platform local network interface enumeration
//! for OpenSSH `Match localnetwork <cidr-list>`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Parsed IPv4 or IPv6 CIDR network range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CidrNet {
    V4 { net: u32, mask: u32 },
    V6 { net: u128, mask: u128 },
}

impl CidrNet {
    /// Parses an IPv4/IPv6 CIDR (`10.0.0.0/8`, `fe80::/10`) or bare IP (`192.168.1.5` -> `/32`,
    /// `::1` -> `/128`). Returns `None` on malformed syntax or out-of-range prefix length.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (addr_part, prefix_part) = match trimmed.split_once('/') {
            Some((a, p)) => (a.trim(), Some(p.trim())),
            None => (trimmed, None),
        };
        let ip = addr_part.parse::<IpAddr>().ok()?;
        match ip {
            IpAddr::V4(v4) => {
                let prefix = match prefix_part {
                    Some(p) => p.parse::<u8>().ok()?,
                    None => 32,
                };
                if prefix > 32 {
                    return None;
                }
                let mask = if prefix == 0 {
                    0u32
                } else {
                    !0u32 << (32 - u32::from(prefix))
                };
                let net = u32::from(v4) & mask;
                Some(Self::V4 { net, mask })
            }
            IpAddr::V6(v6) => {
                let prefix = match prefix_part {
                    Some(p) => p.parse::<u8>().ok()?,
                    None => 128,
                };
                if prefix > 128 {
                    return None;
                }
                let mask = if prefix == 0 {
                    0u128
                } else {
                    !0u128 << (128 - u32::from(prefix))
                };
                let net = u128::from(v6) & mask;
                Some(Self::V6 { net, mask })
            }
        }
    }

    /// Returns `true` if `addr` belongs to this CIDR range.
    #[inline]
    pub fn contains(&self, addr: IpAddr) -> bool {
        match (*self, addr) {
            (Self::V4 { net, mask }, IpAddr::V4(v4)) => (u32::from(v4) & mask) == net,
            (Self::V6 { net, mask }, IpAddr::V6(v6)) => (u128::from(v6) & mask) == net,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CidrPattern {
    negated: bool,
    cidr: CidrNet,
}

impl CidrPattern {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let (negated, rest) = match trimmed.strip_prefix('!') {
            Some(r) => (true, r.trim()),
            None => (false, trimmed),
        };
        let cidr = CidrNet::parse(rest)?;
        Some(Self { negated, cidr })
    }
}

/// Evaluates an OpenSSH `Match localnetwork` CIDR pattern list (with optional `!` negations)
/// against a slice of local interface IP addresses.
///
/// Semantics:
/// - If any CIDR entry is malformed, logs a warning and returns `false` (fail-closed).
/// - If any local interface IP matches any negated `!cidr` entry, returns `false`.
/// - When positive CIDR entries exist, returns `true` iff at least one local IP matches one.
/// - When only negated entries exist (`!192.168.0.0/16`), returns `true` iff `local_ips` is
///   non-empty and none matched any negated CIDR.
pub fn match_local_network(patterns: &[String], local_ips: &[IpAddr]) -> bool {
    if patterns.is_empty() {
        return false;
    }

    let mut parsed = Vec::with_capacity(patterns.len());
    for raw in patterns {
        let Some(pat) = CidrPattern::parse(raw) else {
            tracing::warn!(cidr = %raw, "invalid CIDR in OpenSSH Match localnetwork; treating as non-matching");
            return false;
        };
        parsed.push(pat);
    }

    let has_positive = parsed.iter().any(|p| !p.negated);
    let mut matched_positive = false;

    for &ip in local_ips {
        for pat in &parsed {
            if pat.negated && pat.cidr.contains(ip) {
                return false;
            }
            if !pat.negated && pat.cidr.contains(ip) {
                matched_positive = true;
            }
        }
    }

    if has_positive {
        matched_positive
    } else {
        !local_ips.is_empty()
    }
}

/// Enumerates IPv4 and IPv6 addresses currently assigned to UP local network interfaces
/// in pure Rust without spawning external commands.
pub fn enumerate_local_interface_ips() -> Vec<IpAddr> {
    #[cfg(unix)]
    {
        enumerate_unix_interface_ips()
    }
    #[cfg(windows)]
    {
        enumerate_windows_interface_ips()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

#[cfg(unix)]
fn enumerate_unix_interface_ips() -> Vec<IpAddr> {
    struct IfAddrsGuard(*mut libc::ifaddrs);
    impl Drop for IfAddrsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was successfully populated by `libc::getifaddrs`.
                unsafe {
                    libc::freeifaddrs(self.0);
                }
            }
        }
    }

    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `head` is a valid aligned out-pointer; freed unconditionally by `IfAddrsGuard`.
    if unsafe { libc::getifaddrs(&raw mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let _guard = IfAddrsGuard(head);

    let mut ips = Vec::new();
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` walks the valid linked list returned by `getifaddrs`.
        let ifa = unsafe { &*cur };
        let is_up = (ifa.ifa_flags & u32::try_from(libc::IFF_UP).unwrap_or(1)) != 0;
        if is_up && !ifa.ifa_addr.is_null() {
            // SAFETY: `ifa_addr` is non-null and points to a valid OS `sockaddr`.
            let family = i32::from(unsafe { (*ifa.ifa_addr).sa_family });
            if family == libc::AF_INET {
                // SAFETY: `sa_family == AF_INET` guarantees `sockaddr_in` layout.
                let sin = unsafe { &*ifa.ifa_addr.cast::<libc::sockaddr_in>() };
                let ip = IpAddr::V4(Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes()));
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            } else if family == libc::AF_INET6 {
                // SAFETY: `sa_family == AF_INET6` guarantees `sockaddr_in6` layout.
                let sin6 = unsafe { &*ifa.ifa_addr.cast::<libc::sockaddr_in6>() };
                let ip = IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr));
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            }
        }
        cur = ifa.ifa_next;
    }
    ips
}

#[cfg(windows)]
fn enumerate_windows_interface_ips() -> Vec<IpAddr> {
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf_len: u32 = 16 * 1024;
    let mut buffer: Vec<u8> = vec![0u8; buf_len as usize];

    for _ in 0..3 {
        let ptr = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `buffer` has length `buf_len` bytes, writable and properly queried via `GetAdaptersAddresses`.
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                flags,
                None,
                Some(ptr),
                &raw mut buf_len,
            )
        };
        if status == ERROR_SUCCESS.0 {
            let mut ips = Vec::new();
            let mut adapter = ptr.cast_const();
            while !adapter.is_null() {
                // SAFETY: `adapter` walks the valid linked list populated by `GetAdaptersAddresses`.
                let row = unsafe { &*adapter };
                if row.OperStatus == IfOperStatusUp {
                    let mut uni = row.FirstUnicastAddress.cast_const();
                    while !uni.is_null() {
                        // SAFETY: `uni` walks the valid unicast address list of `row`.
                        let u = unsafe { &*uni };
                        let sa = u.Address.lpSockaddr;
                        if !sa.is_null() {
                            // SAFETY: `sa` points to a valid Windows `SOCKADDR`.
                            let family = unsafe { (*sa).sa_family };
                            if family == AF_INET {
                                // SAFETY: `sa_family == AF_INET` guarantees `SOCKADDR_IN`;
                                // `read_unaligned` avoids assuming stricter alignment than `SOCKADDR`.
                                let sin = unsafe { sa.cast::<SOCKADDR_IN>().read_unaligned() };
                                // SAFETY: `GetAdaptersAddresses` initialized `sin_addr` as an IPv4 address;
                                // reading the plain `u32` union field `S_addr` has no invalid bit patterns.
                                let bytes = unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes();
                                let ip = IpAddr::V4(Ipv4Addr::from(bytes));
                                if !ips.contains(&ip) {
                                    ips.push(ip);
                                }
                            } else if family == AF_INET6 {
                                // SAFETY: `sa_family == AF_INET6` guarantees `SOCKADDR_IN6`;
                                // `read_unaligned` avoids assuming stricter alignment than `SOCKADDR`.
                                let sin6 = unsafe { sa.cast::<SOCKADDR_IN6>().read_unaligned() };
                                // SAFETY: `GetAdaptersAddresses` initialized `sin6_addr` as an IPv6 address;
                                // reading the plain `[u8; 16]` union field `Byte` has no invalid bit patterns.
                                let bytes = unsafe { sin6.sin6_addr.u.Byte };
                                let ip = IpAddr::V6(Ipv6Addr::from(bytes));
                                if !ips.contains(&ip) {
                                    ips.push(ip);
                                }
                            }
                        }
                        uni = u.Next.cast_const();
                    }
                }
                adapter = row.Next.cast_const();
            }
            return ips;
        }
        if status == ERROR_BUFFER_OVERFLOW.0 && buf_len > 0 && buf_len <= 4 * 1024 * 1024 {
            buffer.resize(buf_len as usize, 0);
            continue;
        }
        break;
    }

    Vec::new()
}
