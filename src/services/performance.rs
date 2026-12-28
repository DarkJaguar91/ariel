//! CPU, memory and temperature, read straight from /proc and /sys.

use std::fs;
use std::path::PathBuf;

/// Cumulative CPU time from the first line of /proc/stat.
#[derive(Debug, Clone, Copy, Default)]
pub struct CpuTimes {
    idle: u64,
    total: u64,
}

impl CpuTimes {
    pub fn read() -> Option<Self> {
        Self::parse(&fs::read_to_string("/proc/stat").ok()?)
    }

    fn parse(stat: &str) -> Option<Self> {
        Self::parse_line(stat.lines().next()?.strip_prefix("cpu ")?)
    }

    /// Aggregate first, then one entry per core (`cpu0`, `cpu1`, …).
    pub fn read_all() -> Vec<Self> {
        fs::read_to_string("/proc/stat")
            .map(|s| Self::parse_all(&s))
            .unwrap_or_default()
    }

    fn parse_all(stat: &str) -> Vec<Self> {
        stat.lines()
            .take_while(|l| l.starts_with("cpu"))
            .filter_map(|l| Self::parse_line(l.split_once(' ')?.1))
            .collect()
    }

    fn parse_line(line: &str) -> Option<Self> {
        let fields: Vec<u64> = line
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect();
        // user nice system idle iowait irq softirq steal (guest is already in user)
        let total = fields.iter().take(8).sum();
        let idle = fields.get(3)? + fields.get(4).unwrap_or(&0);
        Some(Self { idle, total })
    }

    /// Busy percentage between two readings.
    pub fn usage_since(self, earlier: Self) -> f64 {
        let total = self.total.saturating_sub(earlier.total);
        let idle = self.idle.saturating_sub(earlier.idle);
        if total == 0 {
            return 0.0;
        }
        100.0 * (total - idle.min(total)) as f64 / total as f64
    }
}

/// Used memory as a percentage of total (from MemAvailable, like `free`).
pub fn memory_percent() -> Option<f64> {
    parse_meminfo(&fs::read_to_string("/proc/meminfo").ok()?)
}

fn parse_meminfo(info: &str) -> Option<f64> {
    let m = Memory::parse(info)?;
    (m.total_kb > 0.0).then(|| 100.0 * m.used_kb / m.total_kb)
}

/// Memory and swap in KiB.
#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    pub used_kb: f64,
    pub total_kb: f64,
    pub swap_used_kb: f64,
    pub swap_total_kb: f64,
}

impl Memory {
    pub fn read() -> Option<Self> {
        Self::parse(&fs::read_to_string("/proc/meminfo").ok()?)
    }

    fn parse(info: &str) -> Option<Self> {
        let field = |name: &str| -> Option<f64> {
            info.lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        };
        let total = field("MemTotal")?;
        let swap_total = field("SwapTotal").unwrap_or(0.0);
        Some(Self {
            used_kb: total - field("MemAvailable")?,
            total_kb: total,
            swap_used_kb: swap_total - field("SwapFree").unwrap_or(swap_total),
            swap_total_kb: swap_total,
        })
    }
}

/// 1, 5 and 15 minute load averages.
pub fn load_average() -> Option<[f64; 3]> {
    let s = fs::read_to_string("/proc/loadavg").ok()?;
    let mut it = s.split_whitespace().map(|f| f.parse::<f64>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

pub fn uptime_seconds() -> Option<u64> {
    let s = fs::read_to_string("/proc/uptime").ok()?;
    s.split_whitespace().next()?.parse::<f64>().ok().map(|s| s as u64)
}

pub fn cpu_model() -> Option<String> {
    fs::read_to_string("/proc/cpuinfo")
        .ok()?
        .lines()
        .find_map(|l| Some(l.strip_prefix("model name")?.split_once(':')?.1.trim().to_owned()))
}

/// Every hwmon temperature worth showing, labelled for people:
/// (label, °C). Sensors that report nothing are skipped.
pub fn temperatures() -> Vec<(String, f64)> {
    let Ok(dir) = fs::read_dir("/sys/class/hwmon") else { return Vec::new() };
    let mut out: Vec<(String, f64)> = dir
        .flatten()
        .filter_map(|e| {
            let name = fs::read_to_string(e.path().join("name")).ok()?;
            let label = match name.trim() {
                "k10temp" | "zenpower" | "coretemp" | "cpu_thermal" => "CPU",
                "amdgpu" | "nouveau" | "radeon" => "GPU",
                "nvme" => "SSD",
                "acpitz" => "System",
                n if n.starts_with("mt79") || n.starts_with("iwlwifi") => "Wi-Fi",
                _ => return None,
            };
            Some((label.to_owned(), read_temperature(&e.path().join("temp1_input"))?))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// hwmon drivers that report CPU temperature, most specific first.
const CPU_SENSORS: &[&str] = &["k10temp", "zenpower", "coretemp", "cpu_thermal", "acpitz"];

/// Find the hwmon `temp1_input` for `sensor` (a hwmon `name`), or the first
/// known CPU sensor when `sensor` is `None`.
pub fn find_sensor(sensor: Option<&str>) -> Option<PathBuf> {
    let hwmons: Vec<(String, PathBuf)> = fs::read_dir("/sys/class/hwmon")
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = fs::read_to_string(e.path().join("name")).ok()?;
            Some((name.trim().to_owned(), e.path().join("temp1_input")))
        })
        .collect();
    let wanted: &[&str] = match sensor {
        Some(s) => &[s][..],
        None => CPU_SENSORS,
    };
    wanted
        .iter()
        .find_map(|w| hwmons.iter().find(|(name, _)| name == w))
        .map(|(_, path)| path.clone())
}

/// Degrees Celsius from a hwmon `temp*_input` file (millidegrees).
pub fn read_temperature(path: &PathBuf) -> Option<f64> {
    let milli: f64 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    Some(milli / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage() {
        let a = CpuTimes::parse("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3").unwrap();
        let b = CpuTimes::parse("cpu  150 0 150 750 150 0 0 0 0 0\n").unwrap();
        // 200 ticks elapsed, 100 of them idle/iowait.
        assert_eq!(b.usage_since(a), 50.0);
        assert_eq!(a.usage_since(a), 0.0);
    }

    #[test]
    fn per_core() {
        let all = CpuTimes::parse_all("cpu  1 0 1 8 0 0 0 0\ncpu0 1 0 0 4\ncpu1 0 0 1 4\nintr 5\n");
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].total, 5);
    }

    #[test]
    fn swap() {
        let m = Memory::parse("MemTotal: 100 kB\nMemAvailable: 40 kB\nSwapTotal: 50 kB\nSwapFree: 30 kB\n").unwrap();
        assert_eq!((m.used_kb, m.swap_used_kb), (60.0, 20.0));
    }

    #[test]
    fn meminfo() {
        let info = "MemTotal:       1000 kB\nMemFree:  100 kB\nMemAvailable:    250 kB\n";
        assert_eq!(parse_meminfo(info), Some(75.0));
        assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), None);
    }
}
