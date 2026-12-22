//! Parser and delta calculator for the `PAWSH_TELEM_V1` lightweight remote telemetry wire format.
//!
//! Designed to consume tiny ~120-byte lines emitted from a single persistent SSH `exec` channel
//! across Linux (`/proc`), macOS (`sysctl`/`vm_stat`/`netstat`), and BSD hosts.

use std::time::{SystemTime, UNIX_EPOCH};

/// Wire prefix identifying valid Pawsh remote telemetry frames.
pub const TELEM_PREFIX: &str = "PAWSH_TELEM_V1";

/// Static remote host identity captured once per telemetry stream start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteHostStaticInfo {
    pub os: String,
    pub hostname: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_cores: u32,
}

/// Normalized point-in-time remote host resource telemetry sample.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteTelemetrySample {
    pub timestamp_unix_ms: u64,
    /// Aggregate CPU utilization percentage (`0.0..=100.0`), if available.
    pub cpu_percent: Option<f32>,
    /// Memory used in bytes.
    pub mem_used_bytes: u64,
    /// Total physical RAM in bytes.
    pub mem_total_bytes: u64,
    /// Swap used in bytes.
    pub swap_used_bytes: u64,
    /// Total swap in bytes.
    pub swap_total_bytes: u64,
    /// 1-, 5-, and 15-minute load averages (if available).
    pub load_avg: Option<[f32; 3]>,
    /// Host uptime in seconds (if available).
    pub uptime_secs: Option<u64>,
    /// Root filesystem (`/`) used bytes (if available).
    pub disk_root_used_bytes: Option<u64>,
    /// Root filesystem (`/`) total bytes (if available).
    pub disk_root_total_bytes: Option<u64>,
    /// Aggregate non-loopback network RX throughput in bytes/sec.
    pub net_rx_bytes_per_sec: u64,
    /// Aggregate non-loopback network TX throughput in bytes/sec.
    pub net_tx_bytes_per_sec: u64,
}

impl RemoteTelemetrySample {
    /// Memory usage fraction (`0.0..=1.0`).
    pub fn mem_ratio(&self) -> f32 {
        if self.mem_total_bytes == 0 {
            0.0
        } else {
            f64_to_f32_clamped(
                self.mem_used_bytes as f64 / self.mem_total_bytes as f64,
                0.0,
                1.0,
            )
        }
    }

    /// Root disk usage fraction (`0.0..=1.0`), if reported.
    pub fn disk_root_ratio(&self) -> Option<f32> {
        let (used, total) = (self.disk_root_used_bytes?, self.disk_root_total_bytes?);
        if total == 0 {
            Some(0.0)
        } else {
            Some(f64_to_f32_clamped(used as f64 / total as f64, 0.0, 1.0))
        }
    }
}

/// Raw cumulative counters parsed from a single `PAWSH_TELEM_V1|STAT|...` wire line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RawCounters {
    pub ts_ms: u64,
    pub cpu_busy: u64,
    pub cpu_total: u64,
    pub cpu_pct_x10: Option<u32>,
    pub mem_used_kb: u64,
    pub mem_total_kb: u64,
    pub swap_used_kb: u64,
    pub swap_total_kb: u64,
    pub load_avg: Option<[f32; 3]>,
    pub uptime_secs: Option<u64>,
    pub disk_used_kb: Option<u64>,
    pub disk_total_kb: Option<u64>,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
}

/// Decoded wire record from the remote probe script.
#[derive(Clone, Debug, PartialEq)]
pub enum TelemetryWireLine {
    Info(RemoteHostStaticInfo),
    Stat(RawCounters),
    Unsupported(String),
}

/// Stateful delta computer turning consecutive [`RawCounters`] frames into [`RemoteTelemetrySample`]s.
#[derive(Clone, Debug, Default)]
pub struct TelemetryDeltaState {
    prev: Option<RawCounters>,
}

impl TelemetryDeltaState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn push(&mut self, cur: RawCounters) -> RemoteTelemetrySample {
        let mut cpu_percent = cur
            .cpu_pct_x10
            .map(|x10| (x10 as f32 / 10.0).clamp(0.0, 100.0));
        let mut net_rx_bps = 0u64;
        let mut net_tx_bps = 0u64;

        if let Some(prev) = self.prev {
            if cur.cpu_total > prev.cpu_total {
                let d_total = cur.cpu_total - prev.cpu_total;
                let d_busy = cur.cpu_busy.saturating_sub(prev.cpu_busy);
                cpu_percent = Some(f64_to_f32_clamped(
                    (d_busy as f64 / d_total as f64) * 100.0,
                    0.0,
                    100.0,
                ));
            }

            let dt_ms = cur.ts_ms.saturating_sub(prev.ts_ms);
            if dt_ms >= 50 {
                let dt_secs = dt_ms as f64 / 1000.0;
                if cur.net_rx_bytes >= prev.net_rx_bytes {
                    net_rx_bps =
                        rate_to_u64((cur.net_rx_bytes - prev.net_rx_bytes) as f64 / dt_secs);
                }
                if cur.net_tx_bytes >= prev.net_tx_bytes {
                    net_tx_bps =
                        rate_to_u64((cur.net_tx_bytes - prev.net_tx_bytes) as f64 / dt_secs);
                }
            }
        }

        self.prev = Some(cur);

        RemoteTelemetrySample {
            timestamp_unix_ms: cur.ts_ms,
            cpu_percent,
            mem_used_bytes: cur.mem_used_kb.saturating_mul(1024),
            mem_total_bytes: cur.mem_total_kb.saturating_mul(1024),
            swap_used_bytes: cur.swap_used_kb.saturating_mul(1024),
            swap_total_bytes: cur.swap_total_kb.saturating_mul(1024),
            load_avg: cur.load_avg,
            uptime_secs: cur.uptime_secs,
            disk_root_used_bytes: cur.disk_used_kb.map(|kb| kb.saturating_mul(1024)),
            disk_root_total_bytes: cur.disk_total_kb.map(|kb| kb.saturating_mul(1024)),
            net_rx_bytes_per_sec: net_rx_bps,
            net_tx_bytes_per_sec: net_tx_bps,
        }
    }
}

/// Parses a single stdout line emitted by the Pawsh remote telemetry collector script.
///
/// Unrelated shell noise (e.g. login MOTD/profile lines) cleanly returns `None`.
pub fn parse_telemetry_line(line: &str) -> Option<TelemetryWireLine> {
    let trimmed = line.trim();
    if !trimmed.starts_with(TELEM_PREFIX) {
        return None;
    }

    let fields: Vec<&str> = trimmed.split('|').collect();
    if fields.len() < 3 || fields[0] != TELEM_PREFIX {
        return None;
    }

    match fields[1] {
        "INFO" => {
            if fields.len() < 7 {
                return None;
            }
            Some(TelemetryWireLine::Info(RemoteHostStaticInfo {
                os: fields[2].trim().to_string(),
                hostname: fields[3].trim().to_string(),
                kernel: fields[4].trim().to_string(),
                arch: fields[5].trim().to_string(),
                cpu_cores: fields[6].trim().parse::<u32>().unwrap_or(1).max(1),
            }))
        }
        "STAT" => {
            if fields.len() < 18 {
                return None;
            }
            let ts_ms = parse_u64_opt(fields[2]).unwrap_or_else(now_unix_ms);
            let cpu_busy = parse_u64_opt(fields[3]).unwrap_or(0);
            let cpu_total = parse_u64_opt(fields[4]).unwrap_or(0);
            let cpu_pct_x10 = parse_u32_opt(fields[5]);
            let mem_used_kb = parse_u64_opt(fields[6]).unwrap_or(0);
            let mem_total_kb = parse_u64_opt(fields[7]).unwrap_or(0);
            let swap_used_kb = parse_u64_opt(fields[8]).unwrap_or(0);
            let swap_total_kb = parse_u64_opt(fields[9]).unwrap_or(0);
            let load_avg = match (
                parse_f32_opt(fields[10]),
                parse_f32_opt(fields[11]),
                parse_f32_opt(fields[12]),
            ) {
                (Some(a), Some(b), Some(c)) => Some([a, b, c]),
                _ => None,
            };
            let uptime_secs = parse_u64_opt(fields[13]);
            let disk_used_kb = parse_u64_opt(fields[14]);
            let disk_total_kb = parse_u64_opt(fields[15]);
            let net_rx_bytes = parse_u64_opt(fields[16]).unwrap_or(0);
            let net_tx_bytes = parse_u64_opt(fields[17]).unwrap_or(0);

            Some(TelemetryWireLine::Stat(RawCounters {
                ts_ms,
                cpu_busy,
                cpu_total,
                cpu_pct_x10,
                mem_used_kb,
                mem_total_kb,
                swap_used_kb,
                swap_total_kb,
                load_avg,
                uptime_secs,
                disk_used_kb,
                disk_total_kb,
                net_rx_bytes,
                net_tx_bytes,
            }))
        }
        "UNSUPPORTED" => Some(TelemetryWireLine::Unsupported(fields[2..].join("|"))),
        _ => None,
    }
}

fn parse_u64_opt(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() || t == "-" {
        None
    } else {
        t.parse::<u64>().ok()
    }
}

fn parse_u32_opt(s: &str) -> Option<u32> {
    let t = s.trim();
    if t.is_empty() || t == "-" {
        None
    } else {
        t.parse::<u32>().ok()
    }
}

fn parse_f32_opt(s: &str) -> Option<f32> {
    let t = s.trim().trim_end_matches(',');
    if t.is_empty() || t == "-" {
        None
    } else {
        t.parse::<f32>().ok().filter(|v| v.is_finite())
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "telemetry ratios and percentages are clamped to finite ranges before narrowing to f32"
)]
fn f64_to_f32_clamped(value: f64, min: f64, max: f64) -> f32 {
    value.clamp(min, max) as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative throughput rate is clamped to >= 0.0 and saturates on f64-to-u64 conversion"
)]
fn rate_to_u64(rate: f64) -> u64 {
    rate.max(0.0).round() as u64
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Builds the POSIX shell probe command targeting Linux (`/proc`), macOS (`sysctl`/`vm_stat`/`netstat`),
/// and BSD (`sysctl`/`df`) with minimal CPU overhead and zero external dependencies.
///
/// When `oneshot == true`, emits one `INFO` line and one `STAT` line then exits cleanly.
pub fn build_probe_command(interval_secs: u64, oneshot: bool) -> String {
    let sleep_secs = interval_secs.clamp(1, 60);
    let loop_footer = if oneshot { "exit 0" } else { "sleep \"$IV\"" };

    // Compact POSIX `sh` script using only standard utilities (`uname`, `awk`, `df`, `sysctl`/`/proc`).
    format!(
        r#"sh -c '
IV={sleep_secs}
OS=$(uname -s 2>/dev/null || echo unknown)
HOST=$(hostname 2>/dev/null || uname -n 2>/dev/null || echo unknown)
KERN=$(uname -r 2>/dev/null || echo unknown)
ARCH=$(uname -m 2>/dev/null || echo unknown)
CORES=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)
printf "PAWSH_TELEM_V1|INFO|%s|%s|%s|%s|%s\n" "$OS" "$HOST" "$KERN" "$ARCH" "$CORES"

while true; do
  TS=$(date +%s 2>/dev/null || echo 0)000
  if [ -r /proc/stat ] && [ -r /proc/meminfo ]; then
    CPU=$(awk "/^cpu / {{ busy=\$2+\$3+\$4+\$7+\$8+\$9; total=busy+\$5+\$6; printf \"%s|%s|-\", busy, total; exit }}" /proc/stat)
    MEM=$(awk "/^MemTotal:/{{t=\$2}} /^MemAvailable:/{{a=\$2}} /^MemFree:/{{f=\$2}} /^Buffers:/{{b=\$2}} /^Cached:/{{c=\$2}} /^SwapTotal:/{{st=\$2}} /^SwapFree:/{{sf=\$2}} END {{ if (a==0) a=f+b+c; u=t-a; if (u<0) u=0; su=st-sf; if (su<0) su=0; printf \"%s|%s|%s|%s\", u, t, su, st }}" /proc/meminfo)
    LOAD=$(awk "{{ printf \"%s|%s|%s\", \$1, \$2, \$3; exit }}" /proc/loadavg 2>/dev/null || echo "-|-|-")
    UP=$(awk "{{ printf \"%d\", \$1; exit }}" /proc/uptime 2>/dev/null || echo "-")
    NET=$(awk -F"[: ]+" "NR>2 && \$1 != \"\" && \$1 != \"lo\" {{ rx+=\$2; tx+=\$10 }} END {{ printf \"%s|%s\", rx+0, tx+0 }}" /proc/net/dev 2>/dev/null || echo "0|0")
  elif [ "$OS" = "Darwin" ]; then
    CPUP=$(ps -A -o %cpu 2>/dev/null | awk -v c="$CORES" "NR>1 {{ s+=\$1 }} END {{ if (c<1) c=1; v=(s/c)*10; if (v>1000) v=1000; printf \"%d\", v }}")
    CPU="0|0|${{CPUP:--}}"
    MTOT=$(sysctl -n hw.memsize 2>/dev/null | awk "{{ printf \"%d\", \$1/1024 }}")
    MUSED=$(vm_stat 2>/dev/null | awk "/page size of/{{ps=\$8}} /Pages active:/{{a=\$3}} /Pages wired down:/{{w=\$4}} /Pages occupied by compressor:/{{c=\$5}} END {{ gsub(/\\./,\"\",a); gsub(/\\./,\"\",w); gsub(/\\./,\"\",c); if (ps==0) ps=4096; printf \"%d\", ((a+w+c)*ps)/1024 }}")
    MEM="${{MUSED:-0}}|${{MTOT:-0}}|0|0"
    LOAD=$(sysctl -n vm.loadavg 2>/dev/null | awk "{{ gsub(/[{{}}]/,\"\"); printf \"%s|%s|%s\", \$1, \$2, \$3 }}")
    [ -n "$LOAD" ] || LOAD="-|-|-"
    BOOT=$(sysctl -n kern.boottime 2>/dev/null | awk "{{ for(i=1;i<=NF;i++) if(\$i==\"sec\") {{ gsub(/,/,\"\",\$(i+2)); print \$(i+2); exit }} }}")
    NOW=$(date +%s 2>/dev/null || echo 0)
    if [ -n "$BOOT" ] && [ "$NOW" -ge "$BOOT" ]; then UP=$((NOW - BOOT)); else UP="-"; fi
    NET=$(netstat -ibn 2>/dev/null | awk "NR>1 && \$1 !~ /^lo/ && \$3 ~ /Link/ {{ rx+=\$7; tx+=\$10 }} END {{ printf \"%s|%s\", rx+0, tx+0 }}")
  else
    CPU="0|0|-"
    MTOT=$(sysctl -n hw.physmem 2>/dev/null | awk "{{ printf \"%d\", \$1/1024 }}")
    MEM="0|${{MTOT:-0}}|0|0"
    LOAD=$(uptime 2>/dev/null | awk -F"load average[s]*: " "{{ if (NF>1) {{ gsub(/,/,\"\",\$2); split(\$2,a,\" \"); printf \"%s|%s|%s\", a[1], a[2], a[3] }} else printf \"-|-|-\" }}")
    [ -n "$LOAD" ] || LOAD="-|-|-"
    UP="-"
    NET="0|0"
  fi
  DISK=$(df -Pk / 2>/dev/null | awk "NR==2 {{ printf \"%s|%s\", \$3, \$2; exit }}")
  [ -n "$DISK" ] || DISK="-|-"
  printf "PAWSH_TELEM_V1|STAT|%s|%s|%s|%s|%s|%s|%s\n" "$TS" "$CPU" "$MEM" "$LOAD" "$UP" "$DISK" "$NET"
  {loop_footer}
done
'"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_info_and_computes_accurate_cpu_and_net_deltas() {
        let info_line = "PAWSH_TELEM_V1|INFO|Linux|prod-api-01|6.8.0-45-generic|x86_64|8";
        let TelemetryWireLine::Info(info) = parse_telemetry_line(info_line).unwrap() else {
            panic!("expected Info");
        };
        assert_eq!(info.os, "Linux");
        assert_eq!(info.hostname, "prod-api-01");
        assert_eq!(info.cpu_cores, 8);

        let mut delta = TelemetryDeltaState::new();
        let s1 = "PAWSH_TELEM_V1|STAT|1700000000000|1000|4000|-|4194304|16777216|0|2097152|0.45|0.32|0.20|86400|10485760|52428800|100000|50000";
        let s2 = "PAWSH_TELEM_V1|STAT|1700000002000|1500|5000|-|4194304|16777216|0|2097152|0.50|0.35|0.22|86402|10485760|52428800|300000|150000";

        let TelemetryWireLine::Stat(r1) = parse_telemetry_line(s1).unwrap() else {
            panic!("expected Stat 1");
        };
        let sample1 = delta.push(r1);
        assert!(sample1.cpu_percent.is_none());
        assert_eq!(sample1.mem_total_bytes, 16 * 1024 * 1024 * 1024);
        assert!((sample1.mem_ratio() - 0.25).abs() < 1e-4);
        assert_eq!(sample1.load_avg, Some([0.45, 0.32, 0.20]));
        assert_eq!(sample1.uptime_secs, Some(86400));

        let TelemetryWireLine::Stat(r2) = parse_telemetry_line(s2).unwrap() else {
            panic!("expected Stat 2");
        };
        let sample2 = delta.push(r2);
        // Delta busy = 500, delta total = 1000 => 50.0%
        assert!((sample2.cpu_percent.unwrap() - 50.0).abs() < 0.01);
        // Delta net over 2.0s: RX = 200_000 / 2 = 100_000 B/s, TX = 100_000 / 2 = 50_000 B/s
        assert_eq!(sample2.net_rx_bytes_per_sec, 100_000);
        assert_eq!(sample2.net_tx_bytes_per_sec, 50_000);
        assert!((sample2.disk_root_ratio().unwrap() - 0.2).abs() < 1e-4);
    }

    #[test]
    fn parses_macos_direct_cpu_percentage_and_ignores_unrelated_noise() {
        assert!(parse_telemetry_line("Last login: Mon Dec 20 12:00:00").is_none());
        let line = "PAWSH_TELEM_V1|STAT|1700000000000|0|0|345|8388608|16777216|0|0|1.20|1.10|0.95|3600|200000|1000000|500|600";
        let TelemetryWireLine::Stat(raw) = parse_telemetry_line(line).unwrap() else {
            panic!("expected Stat");
        };
        let mut delta = TelemetryDeltaState::new();
        let sample = delta.push(raw);
        assert!((sample.cpu_percent.unwrap() - 34.5).abs() < 0.05);
    }
}
