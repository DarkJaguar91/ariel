//! Screen backlight. Read from /sys/class/backlight; written through
//! logind's `Session.SetBrightness`, which lets a session user change it
//! without root or udev rules.

use std::fs;
use std::path::{Path, PathBuf};
use zbus::Connection;

const BACKLIGHT: &str = "/sys/class/backlight";

/// `device` by name, else the first backlight.
fn find(device: Option<&str>) -> Result<PathBuf, String> {
    if let Some(name) = device {
        let path = Path::new(BACKLIGHT).join(name);
        return path
            .exists()
            .then_some(path)
            .ok_or_else(|| format!("no backlight {name:?}"));
    }
    let mut all: Vec<_> = fs::read_dir(BACKLIGHT)
        .map_err(|e| format!("{BACKLIGHT}: {e}"))?
        .flatten()
        .map(|e| e.path())
        .collect();
    all.sort();
    all.into_iter().next().ok_or_else(|| "no backlight device".into())
}

fn read(path: &Path, file: &str) -> Result<u32, String> {
    fs::read_to_string(path.join(file))
        .map_err(|e| e.to_string())?
        .trim()
        .parse()
        .map_err(|e| format!("{file}: {e}"))
}

/// New raw value after moving `delta` percent from `raw`, never below 1%
/// (0 turns some panels fully off) and always at least one step, so small
/// `max` values can't get stuck by rounding.
fn step(raw: u32, max: u32, delta: i32) -> u32 {
    let pct = f64::from(raw) * 100.0 / f64::from(max);
    let target = (pct + f64::from(delta)).clamp(1.0, 100.0);
    let mut new = (target * f64::from(max) / 100.0).round() as u32;
    if new == raw && target != pct.clamp(1.0, 100.0) {
        new = match delta.signum() {
            1 => raw + 1,
            -1 => raw.saturating_sub(1),
            _ => raw,
        };
    }
    new.clamp(1.min(max), max)
}

struct Device {
    name: String,
    raw: u32,
    max: u32,
}

fn device(device: Option<&str>) -> Result<Device, String> {
    let path = find(device)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad device name")?
        .to_owned();
    let max = read(&path, "max_brightness")?;
    if max == 0 {
        return Err(format!("{name}: max_brightness is 0"));
    }
    Ok(Device {
        raw: read(&path, "brightness")?,
        name,
        max,
    })
}

fn percent(raw: u32, max: u32) -> u8 {
    (f64::from(raw) * 100.0 / f64::from(max)).round() as u8
}

/// Current brightness in percent.
pub fn get(device_name: Option<&str>) -> Result<u8, String> {
    let d = device(device_name)?;
    Ok(percent(d.raw, d.max))
}

async fn write(name: &str, raw: u32) -> Result<(), String> {
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    conn.call_method(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1/session/auto",
        Some("org.freedesktop.login1.Session"),
        "SetBrightness",
        &("backlight", name, raw),
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("logind SetBrightness: {e}"))
}

/// Change brightness by `delta` percent; returns the new percentage.
pub async fn adjust(delta: i32, device_name: Option<String>) -> Result<u8, String> {
    let d = device(device_name.as_deref())?;
    let new = step(d.raw, d.max, delta);
    write(&d.name, new).await?;
    Ok(percent(new, d.max))
}

/// Set brightness to `target` percent (at least 1%); returns the new percentage.
pub async fn set(target: u8, device_name: Option<String>) -> Result<u8, String> {
    let d = device(device_name.as_deref())?;
    let target = f64::from(target.clamp(1, 100));
    let new = ((target * f64::from(d.max) / 100.0).round() as u32).max(1);
    write(&d.name, new).await?;
    Ok(percent(new, d.max))
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn steps() {
        assert_eq!(step(140_000, 400_000, 5), 160_000);
        assert_eq!(step(140_000, 400_000, -5), 120_000);
        assert_eq!(step(400_000, 400_000, 5), 400_000);
        // Floors at 1%, not 0.
        assert_eq!(step(4_000, 400_000, -5), 4_000);
        // Coarse panels still move.
        assert_eq!(step(3, 7, 5), 4);
        assert_eq!(step(3, 7, -5), 2);
    }
}
