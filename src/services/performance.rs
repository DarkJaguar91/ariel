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
        let fields: Vec<u64> = stat
            .lines()
            .next()?
            .strip_prefix("cpu ")?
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
    let field = |name: &str| -> Option<f64> {
        info.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let total = field("MemTotal")?;
    let available = field("MemAvailable")?;
    (total > 0.0).then(|| 100.0 * (total - available) / total)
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
    fn meminfo() {
        let info = "MemTotal:       1000 kB\nMemFree:  100 kB\nMemAvailable:    250 kB\n";
        assert_eq!(parse_meminfo(info), Some(75.0));
        assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), None);
    }
}
