//! Fast, zero-regex parsers for remote SSH system probes (Linux `/proc/*` and macOS/BSD
//! `sysctl`/`vm_stat`/`netstat`) plus overflow-safe rate-delta computation.

/// Aggregate CPU jiffy counters sampled from `/proc/stat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuJiffies {
    pub total: u64,
    pub idle: u64,
}

/// Aggregate non-loopback network byte counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetTotals {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Previous sample baseline stored per remote session for computing CPU % and RX/TX rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeltaBaseline {
    pub cpu: Option<CpuJiffies>,
    pub net: Option<NetTotals>,
    pub timestamp_ms: u64,
}

/// Computed CPU utilization and network throughput delta between two consecutive probes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RateDelta {
    pub cpu_usage_pct: f32,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
}

/// Parsed raw telemetry fields from a single remote shell probe.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawRemoteSample {
    pub is_linux: bool,
    pub supported: bool,
    pub cpu_jiffies: Option<CpuJiffies>,
    pub direct_cpu_usage_pct: Option<f32>,
    pub cpu_model: Option<String>,
    pub cpu_cores: usize,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub net_totals: Option<NetTotals>,
    pub load_avg: Option<(f32, f32, f32)>,
    pub uptime_secs: Option<u64>,
}

/// Initial POSIX-compatible remote probe auto-detecting Linux `/proc` or macOS/BSD `sysctl`.
///
/// Runs cleanly on an independent SSH exec channel with zero PTY impact and no temp files.
pub const REMOTE_PROBE_COMMAND: &str = "\
if [ -r /proc/stat ]; then \
printf '===LINUX===\\n'; \
head -n 1 /proc/stat; \
printf '===MEM===\\n'; \
cat /proc/meminfo 2>/dev/null; \
printf '===NET===\\n'; \
cat /proc/net/dev 2>/dev/null; \
printf '===LOAD===\\n'; \
cat /proc/loadavg 2>/dev/null; \
printf '===UP===\\n'; \
cat /proc/uptime 2>/dev/null; \
printf '===CPU===\\n'; \
awk -F: '/^(model name|Hardware|Processor|cpu model)[[:space:]]*:/{gsub(/^[ \\t]+/,\"\",$2);print $2;exit}' /proc/cpuinfo 2>/dev/null; \
printf '===CORES===\\n'; \
nproc 2>/dev/null || grep -c ^processor /proc/cpuinfo 2>/dev/null || echo 1; \
elif command -v sysctl >/dev/null 2>&1; then \
printf '===BSD===\\n'; \
uname -s 2>/dev/null; \
printf '===SYSCTL===\\n'; \
sysctl -n machdep.cpu.brand_string 2>/dev/null || sysctl -n hw.model 2>/dev/null; \
printf '===CORES===\\n'; \
sysctl -n hw.ncpu 2>/dev/null; \
printf '===MEMSIZE===\\n'; \
sysctl -n hw.memsize 2>/dev/null || sysctl -n hw.physmem 2>/dev/null; \
printf '===LOAD===\\n'; \
sysctl -n vm.loadavg 2>/dev/null; \
printf '===BOOT===\\n'; \
sysctl -n kern.boottime 2>/dev/null; \
printf '===VMSTAT===\\n'; \
vm_stat 2>/dev/null; \
printf '===TOP===\\n'; \
top -l 1 -n 0 2>/dev/null | head -n 12; \
printf '===NETSTAT===\\n'; \
netstat -ibn 2>/dev/null; \
else \
printf '===UNSUPPORTED===\\n'; \
fi";

/// Subsequent lightweight Linux poll skipping static `/proc/cpuinfo` and `nproc` reads.
pub const REMOTE_LINUX_FAST_PROBE: &str = "\
printf '===LINUX===\\n'; \
head -n 1 /proc/stat; \
printf '===MEM===\\n'; \
cat /proc/meminfo 2>/dev/null; \
printf '===NET===\\n'; \
cat /proc/net/dev 2>/dev/null; \
printf '===LOAD===\\n'; \
cat /proc/loadavg 2>/dev/null; \
printf '===UP===\\n'; \
cat /proc/uptime 2>/dev/null";

/// Computes CPU utilization (%) and network RX/TX rates (bytes/sec) from two samples.
///
/// Completely safe against 32-bit/64-bit counter wrap, host reboot counter resets, zero/negative
/// elapsed durations, and missing prior baselines (zero heap allocations).
#[inline]
pub fn compute_rate_delta(
    prev: Option<&DeltaBaseline>,
    curr_cpu: Option<CpuJiffies>,
    curr_net: Option<NetTotals>,
    now_ms: u64,
    fallback_cpu_pct: Option<f32>,
) -> RateDelta {
    let Some(prev) = prev else {
        return RateDelta {
            cpu_usage_pct: fallback_cpu_pct.unwrap_or(0.0).clamp(0.0, 100.0),
            net_rx_bytes_per_sec: 0,
            net_tx_bytes_per_sec: 0,
        };
    };

    let cpu_usage_pct = match (prev.cpu, curr_cpu) {
        (Some(p), Some(c)) => {
            if c.total > p.total && c.idle >= p.idle {
                let d_total = c.total - p.total;
                let d_idle = c.idle - p.idle;
                let busy = d_total.saturating_sub(d_idle);
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "CPU usage percentage is clamped to [0.0, 100.0] where f32 precision is sufficient"
                )]
                let pct = ((busy as f64 / d_total as f64) * 100.0).clamp(0.0, 100.0) as f32;
                pct
            } else {
                fallback_cpu_pct.unwrap_or(0.0).clamp(0.0, 100.0)
            }
        }
        _ => fallback_cpu_pct.unwrap_or(0.0).clamp(0.0, 100.0),
    };

    let dt_ms = now_ms.saturating_sub(prev.timestamp_ms);
    let (net_rx_bytes_per_sec, net_tx_bytes_per_sec) = match (prev.net, curr_net) {
        (Some(p), Some(c)) if dt_ms > 0 => {
            let rx_delta = c.rx_bytes.saturating_sub(p.rx_bytes);
            let tx_delta = c.tx_bytes.saturating_sub(p.tx_bytes);
            let rx_rate = u64::try_from((u128::from(rx_delta) * 1000) / u128::from(dt_ms))
                .unwrap_or(u64::MAX);
            let tx_rate = u64::try_from((u128::from(tx_delta) * 1000) / u128::from(dt_ms))
                .unwrap_or(u64::MAX);
            (rx_rate, tx_rate)
        }
        _ => (0, 0),
    };

    RateDelta {
        cpu_usage_pct,
        net_rx_bytes_per_sec,
        net_tx_bytes_per_sec,
    }
}

/// Parses output from [`REMOTE_PROBE_COMMAND`] or [`REMOTE_LINUX_FAST_PROBE`].
pub fn parse_remote_probe(raw: &str, now_unix_secs: u64) -> RawRemoteSample {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("===UNSUPPORTED===") {
        return RawRemoteSample::default();
    }
    if trimmed.contains("===BSD===") {
        return parse_bsd_snapshot(trimmed, now_unix_secs);
    }
    if trimmed.contains("===LINUX===") || trimmed.starts_with("cpu ") {
        return parse_linux_proc_snapshot(trimmed);
    }
    RawRemoteSample::default()
}

/// Fast single-pass parser for combined Linux `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`,
/// `/proc/loadavg`, `/proc/uptime`, and CPU metadata sections.
pub fn parse_linux_proc_snapshot(raw: &str) -> RawRemoteSample {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Stat,
        Mem,
        Net,
        Load,
        Up,
        Cpu,
        Cores,
    }

    let mut out = RawRemoteSample {
        is_linux: true,
        supported: false,
        ..RawRemoteSample::default()
    };

    let mut section = Section::Stat;
    let mut mem_total_kib: u64 = 0;
    let mut mem_available_kib: Option<u64> = None;
    let mut mem_free_kib: u64 = 0;
    let mut buffers_kib: u64 = 0;
    let mut cached_kib: u64 = 0;
    let mut sreclaimable_kib: u64 = 0;
    let mut shmem_kib: u64 = 0;

    let mut net_rx: u64 = 0;
    let mut net_tx: u64 = 0;
    let mut saw_net = false;

    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("===") && line.ends_with("===") {
            section = match line {
                "===LINUX===" => Section::Stat,
                "===MEM===" => Section::Mem,
                "===NET===" => Section::Net,
                "===LOAD===" => Section::Load,
                "===UP===" => Section::Up,
                "===CPU===" => Section::Cpu,
                "===CORES===" => Section::Cores,
                _ => section,
            };
            continue;
        }

        match section {
            Section::Stat => {
                if let Some(rest) = line.strip_prefix("cpu ")
                    && let Some(jiffies) = parse_proc_stat_cpu_line(rest)
                {
                    out.cpu_jiffies = Some(jiffies);
                    out.supported = true;
                }
            }
            Section::Mem => {
                if let Some((key, val_rest)) = line.split_once(':') {
                    match key {
                        "MemTotal" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                mem_total_kib = v;
                            }
                        }
                        "MemAvailable" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                mem_available_kib = Some(v);
                            }
                        }
                        "MemFree" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                mem_free_kib = v;
                            }
                        }
                        "Buffers" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                buffers_kib = v;
                            }
                        }
                        "Cached" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                cached_kib = v;
                            }
                        }
                        "SReclaimable" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                sreclaimable_kib = v;
                            }
                        }
                        "Shmem" => {
                            if let Some(v) = parse_first_u64(val_rest) {
                                shmem_kib = v;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Section::Net => {
                if let Some((iface, stats)) = line.split_once(':') {
                    let iface = iface.trim();
                    if iface.is_empty() || iface == "lo" || iface.contains('|') {
                        continue;
                    }
                    if let Some((rx, tx)) = parse_proc_net_dev_counters(stats) {
                        net_rx = net_rx.saturating_add(rx);
                        net_tx = net_tx.saturating_add(tx);
                        saw_net = true;
                    }
                }
            }
            Section::Load => {
                if out.load_avg.is_none() {
                    out.load_avg = parse_three_f32s(line);
                }
            }
            Section::Up => {
                if out.uptime_secs.is_none()
                    && let Some(first) = line.split_whitespace().next()
                    && let Ok(secs) = first.parse::<f64>()
                    && secs.is_finite()
                    && secs >= 0.0
                {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "uptime seconds are checked finite and non-negative before truncating to whole seconds"
                    )]
                    let whole_secs = secs as u64;
                    out.uptime_secs = Some(whole_secs);
                }
            }
            Section::Cpu => {
                if out.cpu_model.is_none() && !line.is_empty() {
                    out.cpu_model = Some(line.to_string());
                }
            }
            Section::Cores => {
                if out.cpu_cores == 0
                    && let Some(c) = parse_first_u64(line)
                {
                    out.cpu_cores = usize::try_from(c).unwrap_or(usize::MAX);
                }
            }
        }
    }

    if mem_total_kib > 0 {
        let used_kib = if let Some(avail) = mem_available_kib {
            mem_total_kib.saturating_sub(avail)
        } else {
            let reclaimable = mem_free_kib
                .saturating_add(buffers_kib)
                .saturating_add(cached_kib)
                .saturating_add(sreclaimable_kib)
                .saturating_sub(shmem_kib);
            mem_total_kib.saturating_sub(reclaimable)
        };
        out.mem_total_bytes = mem_total_kib.saturating_mul(1024);
        out.mem_used_bytes = used_kib.saturating_mul(1024);
        out.supported = true;
    }

    if saw_net {
        out.net_totals = Some(NetTotals {
            rx_bytes: net_rx,
            tx_bytes: net_tx,
        });
    }

    out
}

/// Fallback parser for macOS / FreeBSD hosts probed via `sysctl`, `vm_stat`, `top`, and `netstat`.
pub fn parse_bsd_snapshot(raw: &str, now_unix_secs: u64) -> RawRemoteSample {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Header,
        Sysctl,
        Cores,
        MemSize,
        Load,
        Boot,
        VmStat,
        Top,
        NetStat,
    }

    let mut out = RawRemoteSample {
        is_linux: false,
        supported: false,
        ..RawRemoteSample::default()
    };

    let mut section = Section::Header;
    let mut page_size: u64 = 4096;
    let mut pages_active: u64 = 0;
    let mut pages_wired: u64 = 0;
    let mut pages_compressed: u64 = 0;
    let mut saw_vmstat = false;

    let mut net_rx: u64 = 0;
    let mut net_tx: u64 = 0;
    let mut saw_net = false;
    let mut net_header_cols: usize = 0;
    let mut net_ibytes_col: Option<usize> = None;
    let mut net_obytes_col: Option<usize> = None;

    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("===") && line.ends_with("===") {
            section = match line {
                "===BSD===" => Section::Header,
                "===SYSCTL===" => Section::Sysctl,
                "===CORES===" => Section::Cores,
                "===MEMSIZE===" => Section::MemSize,
                "===LOAD===" => Section::Load,
                "===BOOT===" => Section::Boot,
                "===VMSTAT===" => Section::VmStat,
                "===TOP===" => Section::Top,
                "===NETSTAT===" => Section::NetStat,
                _ => section,
            };
            continue;
        }

        match section {
            Section::Header => {}
            Section::Sysctl => {
                if out.cpu_model.is_none() {
                    out.cpu_model = Some(line.to_string());
                    out.supported = true;
                }
            }
            Section::Cores => {
                if out.cpu_cores == 0
                    && let Some(c) = parse_first_u64(line)
                {
                    out.cpu_cores = usize::try_from(c).unwrap_or(usize::MAX);
                    out.supported = true;
                }
            }
            Section::MemSize => {
                if out.mem_total_bytes == 0
                    && let Some(total) = parse_first_u64(line)
                {
                    out.mem_total_bytes = total;
                    out.supported = true;
                }
            }
            Section::Load => {
                if out.load_avg.is_none() {
                    let cleaned =
                        line.trim_matches(|c: char| c == '{' || c == '}' || c.is_whitespace());
                    out.load_avg = parse_three_f32s(cleaned);
                }
            }
            Section::Boot => {
                // `{ sec = 1700000000, usec = 123456 } ...`
                if out.uptime_secs.is_none()
                    && let Some(idx) = line.find("sec =")
                    && let Some(boot_sec) = parse_first_u64(&line[idx + 5..])
                    && now_unix_secs >= boot_sec
                {
                    out.uptime_secs = Some(now_unix_secs - boot_sec);
                }
            }
            Section::VmStat => {
                if let Some(pos) = line.find("page size of ")
                    && let Some(ps) = parse_first_u64(&line[pos + 13..])
                    && ps >= 512
                {
                    page_size = ps;
                } else if let Some((label, val)) = line.split_once(':') {
                    let clean_val = val.trim().trim_end_matches('.');
                    if let Some(pages) = parse_first_u64(clean_val) {
                        match label.trim() {
                            "Pages active" => {
                                pages_active = pages;
                                saw_vmstat = true;
                            }
                            "Pages wired down" => {
                                pages_wired = pages;
                                saw_vmstat = true;
                            }
                            "Pages occupied by compressor" => {
                                pages_compressed = pages;
                                saw_vmstat = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
            Section::Top => {
                // macOS: `CPU usage: 12.50% user, 6.25% sys, 81.25% idle`
                if out.direct_cpu_usage_pct.is_none()
                    && let Some(rest) = line.strip_prefix("CPU usage:")
                {
                    let mut user = 0.0f32;
                    let mut sys = 0.0f32;
                    let mut idle = None;
                    for part in rest.split(',') {
                        let p = part.trim();
                        if let Some(pct) = parse_leading_pct(p) {
                            if p.contains("user") {
                                user = pct;
                            } else if p.contains("sys") {
                                sys = pct;
                            } else if p.contains("idle") {
                                idle = Some(pct);
                            }
                        }
                    }
                    let used = idle.map_or(user + sys, |i| (100.0 - i).clamp(0.0, 100.0));
                    out.direct_cpu_usage_pct = Some(used.clamp(0.0, 100.0));
                    out.supported = true;
                }
            }
            Section::NetStat => {
                if line.starts_with("Name") {
                    let headers: Vec<&str> = line.split_whitespace().collect();
                    net_header_cols = headers.len();
                    for (idx, col) in headers.into_iter().enumerate() {
                        if col == "Ibytes" {
                            net_ibytes_col = Some(idx);
                        } else if col == "Obytes" {
                            net_obytes_col = Some(idx);
                        }
                    }
                    continue;
                }
                if !line.contains("<Link#") {
                    continue;
                }
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.is_empty() || cols[0].starts_with("lo") {
                    continue;
                }
                // `netstat -ibn` `<Link#N>` rows omit the `Address` column on interfaces without
                // a link-layer MAC (e.g. `utun0`), shifting subsequent column indices left.
                let (ib, ob) = if let (Some(ic), Some(oc)) = (net_ibytes_col, net_obytes_col) {
                    let shift = net_header_cols.saturating_sub(cols.len());
                    let rx = ic
                        .checked_sub(shift)
                        .and_then(|i| cols.get(i))
                        .and_then(|s| parse_first_u64(s));
                    let tx = oc
                        .checked_sub(shift)
                        .and_then(|i| cols.get(i))
                        .and_then(|s| parse_first_u64(s));
                    (rx, tx)
                } else {
                    (None, None)
                };
                if let (Some(rx), Some(tx)) = (ib, ob) {
                    net_rx = net_rx.saturating_add(rx);
                    net_tx = net_tx.saturating_add(tx);
                    saw_net = true;
                }
            }
        }
    }

    if saw_vmstat {
        let used = pages_active
            .saturating_add(pages_wired)
            .saturating_add(pages_compressed)
            .saturating_mul(page_size);
        out.mem_used_bytes = if out.mem_total_bytes > 0 {
            used.min(out.mem_total_bytes)
        } else {
            used
        };
        out.supported = true;
    }

    if saw_net {
        out.net_totals = Some(NetTotals {
            rx_bytes: net_rx,
            tx_bytes: net_tx,
        });
    }

    out
}

#[inline]
fn parse_proc_stat_cpu_line(rest: &str) -> Option<CpuJiffies> {
    let mut total: u64 = 0;
    let mut idle: u64 = 0;
    let mut idx = 0usize;
    for tok in rest.split_ascii_whitespace() {
        let val = parse_ascii_u64(tok.as_bytes())?;
        total = total.saturating_add(val);
        // Column 3 = idle, Column 4 = iowait
        if idx == 3 || idx == 4 {
            idle = idle.saturating_add(val);
        }
        idx += 1;
    }
    (idx >= 4).then_some(CpuJiffies { total, idle })
}

#[inline]
fn parse_proc_net_dev_counters(stats: &str) -> Option<(u64, u64)> {
    let mut rx: Option<u64> = None;
    let mut tx: Option<u64> = None;
    for (idx, tok) in stats.split_ascii_whitespace().enumerate() {
        if idx == 0 {
            rx = parse_ascii_u64(tok.as_bytes());
        } else if idx == 8 {
            tx = parse_ascii_u64(tok.as_bytes());
            break;
        }
    }
    Some((rx?, tx?))
}

#[inline]
fn parse_ascii_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc: u64 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(acc)
}

#[inline]
fn parse_first_u64(s: &str) -> Option<u64> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if start == i {
        None
    } else {
        parse_ascii_u64(&bytes[start..i])
    }
}

#[inline]
fn parse_three_f32s(s: &str) -> Option<(f32, f32, f32)> {
    let mut it = s.split_ascii_whitespace();
    let a = it.next()?.parse::<f32>().ok()?;
    let b = it.next()?.parse::<f32>().ok()?;
    let c = it.next()?.parse::<f32>().ok()?;
    (a.is_finite() && b.is_finite() && c.is_finite()).then_some((a, b, c))
}

#[inline]
fn parse_leading_pct(s: &str) -> Option<f32> {
    let token = s.split_whitespace().next()?.trim_end_matches('%');
    token.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_LINUX: &str = "\
===LINUX===
cpu  10132153 290696 3084719 46828483 16683 0 25195 0 0 0
===MEM===
MemTotal:       16384000 kB
MemFree:         2048000 kB
MemAvailable:    8192000 kB
Buffers:          512000 kB
Cached:          4096000 kB
===NET===
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 99999999   12345    0    0    0     0          0         0 99999999   12345    0    0    0     0       0          0
  eth0: 104857600   80000    0    0    0     0          0         0 52428800   40000    0    0    0     0       0          0
 wlan0:  10485760    9000    0    0    0     0          0         0  2097152    2000    0    0    0     0       0          0
===LOAD===
1.24 0.98 0.76 2/512 12345
===UP===
123456.78 987654.32
===CPU===
AMD EPYC 7763 64-Core Processor
===CORES===
16
";

    const SAMPLE_LINUX_LEGACY_MEM: &str = "\
===LINUX===
cpu  1000 0 500 8500 0 0 0 0
===MEM===
MemTotal:       8000000 kB
MemFree:        1000000 kB
Buffers:         500000 kB
Cached:         2000000 kB
SReclaimable:    500000 kB
Shmem:           200000 kB
";

    const SAMPLE_MACOS: &str = "\
===BSD===
Darwin
===SYSCTL===
Apple M3 Max
===CORES===
16
===MEMSIZE===
68719476736
===LOAD===
{ 2.15 1.85 1.60 }
===BOOT===
{ sec = 1700000000, usec = 0 } Tue Nov 14 22:13:20 2023
===VMSTAT===
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                             120000.
Pages active:                           900000.
Pages inactive:                         800000.
Pages wired down:                       300000.
Pages occupied by compressor:           200000.
===TOP===
Processes: 412 total, 3 running, 409 sleeping
CPU usage: 18.50% user, 6.50% sys, 75.00% idle
===NETSTAT===
Name       Mtu   Network       Address            Ipkts Ierrs     Ibytes    Opkts Oerrs     Obytes  Coll
lo0        16384 <Link#1>                        100000     0   99999999   100000     0   99999999     0
en0        1500  <Link#4>      aa:bb:cc:dd:ee:ff 500000     0  200000000   250000     0   50000000     0
en0        1500  192.168.1     192.168.1.10      500000     0  200000000   250000     0   50000000     0
utun0      1380  <Link#12>                         5000     0    1000000     2500     0     500000     0
";

    #[test]
    fn linux_proc_parser_extracts_all_metrics_and_skips_loopback() {
        let sample = parse_remote_probe(SAMPLE_LINUX, 1_700_000_000);
        assert!(sample.supported);
        assert!(sample.is_linux);

        let cpu = sample.cpu_jiffies.expect("cpu jiffies");
        assert_eq!(cpu.idle, 46_828_483 + 16_683);
        assert_eq!(
            cpu.total,
            10_132_153 + 290_696 + 3_084_719 + 46_828_483 + 16_683 + 25_195
        );

        assert_eq!(sample.mem_total_bytes, 16_384_000 * 1024);
        assert_eq!(sample.mem_used_bytes, 8_192_000 * 1024);

        let net = sample.net_totals.expect("net totals");
        // Excludes lo (99999999) and sums eth0 + wlan0
        assert_eq!(net.rx_bytes, 104_857_600 + 10_485_760);
        assert_eq!(net.tx_bytes, 52_428_800 + 2_097_152);

        assert_eq!(sample.load_avg, Some((1.24, 0.98, 0.76)));
        assert_eq!(sample.uptime_secs, Some(123_456));
        assert_eq!(
            sample.cpu_model.as_deref(),
            Some("AMD EPYC 7763 64-Core Processor")
        );
        assert_eq!(sample.cpu_cores, 16);
    }

    #[test]
    fn linux_legacy_meminfo_fallback_without_memavailable() {
        let sample = parse_linux_proc_snapshot(SAMPLE_LINUX_LEGACY_MEM);
        assert!(sample.supported);
        assert_eq!(sample.mem_total_bytes, 8_000_000 * 1024);
        // reclaimable = 1_000_000 + 500_000 + 2_000_000 + 500_000 - 200_000 = 3_800_000
        // used = 8_000_000 - 3_800_000 = 4_200_000 KiB
        assert_eq!(sample.mem_used_bytes, 4_200_000 * 1024);
    }

    #[test]
    fn bsd_macos_fallback_parser_extracts_all_metrics() {
        let now = 1_700_010_000;
        let sample = parse_remote_probe(SAMPLE_MACOS, now);
        assert!(sample.supported);
        assert!(!sample.is_linux);
        assert_eq!(sample.cpu_model.as_deref(), Some("Apple M3 Max"));
        assert_eq!(sample.cpu_cores, 16);
        assert_eq!(sample.mem_total_bytes, 68_719_476_736);
        // (900_000 + 300_000 + 200_000) * 16_384 = 22_937_600_000
        assert_eq!(sample.mem_used_bytes, 1_400_000 * 16_384);
        assert_eq!(sample.direct_cpu_usage_pct, Some(25.0));
        assert_eq!(sample.load_avg, Some((2.15, 1.85, 1.60)));
        assert_eq!(sample.uptime_secs, Some(10_000));

        let net = sample.net_totals.expect("net totals");
        // Excludes lo0 and non-<Link> IPv4 duplicate row; sums en0 + utun0
        assert_eq!(net.rx_bytes, 201_000_000);
        assert_eq!(net.tx_bytes, 50_500_000);
    }

    #[test]
    fn unsupported_output_returns_unsupported() {
        let sample = parse_remote_probe("===UNSUPPORTED===\n", 1_700_000_000);
        assert!(!sample.supported);
        assert!(!parse_remote_probe("CLI> % Invalid input", 1_700_000_000).supported);
    }

    #[test]
    fn rate_delta_computes_accurate_cpu_and_net_and_handles_resets_safely() {
        let base = DeltaBaseline {
            cpu: Some(CpuJiffies {
                total: 1000,
                idle: 800,
            }),
            net: Some(NetTotals {
                rx_bytes: 1_000_000,
                tx_bytes: 500_000,
            }),
            timestamp_ms: 10_000,
        };

        // 2 seconds later: +200 total jiffies, +150 idle -> 50/200 = 25% CPU
        // +2_000_000 rx -> 1_000_000 B/s; +500_000 tx -> 250_000 B/s
        let delta = compute_rate_delta(
            Some(&base),
            Some(CpuJiffies {
                total: 1200,
                idle: 950,
            }),
            Some(NetTotals {
                rx_bytes: 3_000_000,
                tx_bytes: 1_000_000,
            }),
            12_000,
            None,
        );
        assert!((delta.cpu_usage_pct - 25.0).abs() < 0.01);
        assert_eq!(delta.net_rx_bytes_per_sec, 1_000_000);
        assert_eq!(delta.net_tx_bytes_per_sec, 250_000);

        // Counter wrap / reboot reset (curr < prev) -> safe zero, no underflow!
        let wrapped = compute_rate_delta(
            Some(&base),
            Some(CpuJiffies {
                total: 100,
                idle: 90,
            }),
            Some(NetTotals {
                rx_bytes: 4096,
                tx_bytes: 2048,
            }),
            14_000,
            None,
        );
        assert_eq!(wrapped.cpu_usage_pct, 0.0);
        assert_eq!(wrapped.net_rx_bytes_per_sec, 0);
        assert_eq!(wrapped.net_tx_bytes_per_sec, 0);

        // Zero elapsed time -> safe zero net rate
        let zero_dt = compute_rate_delta(
            Some(&base),
            Some(CpuJiffies {
                total: 1200,
                idle: 950,
            }),
            Some(NetTotals {
                rx_bytes: 5_000_000,
                tx_bytes: 2_000_000,
            }),
            10_000,
            None,
        );
        assert_eq!(zero_dt.net_rx_bytes_per_sec, 0);
        assert_eq!(zero_dt.net_tx_bytes_per_sec, 0);
    }
}
