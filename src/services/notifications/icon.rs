//! A notification's picture. Apps send pixels (`image-data`), a file, or
//! an icon name; pixels and photos are scaled down on arrival so a full
//! history stays small.

use crate::services::apps;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbImage, RgbaImage};
use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::Duration;
use zbus::{OwnedVariant, Structure};

/// Longest side kept, in pixels: drawn at 40, up to 2.4× scale.
const MAX_SIDE: u32 = 96;
/// Files with more pixels than this are decoded in a child process, since
/// the shell's heap doesn't give that memory back (see wallpaper::tiles).
const MAX_PIXELS_HERE: u64 = 1 << 20;
const CHILD_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Icon {
    /// A themed icon file (PNG or SVG).
    File(PathBuf),
    /// Pixels the app sent, scaled down.
    Rgba { width: u32, height: u32, pixels: Vec<u8> },
}

/// Pick the picture in the spec's order: `image-data`, `image-path`,
/// `app_icon`, `icon_data`; then the sending app's own icon.
pub async fn resolve(app_icon: &str, app_name: &str, hints: &mut HashMap<String, OwnedVariant>) -> Option<Icon> {
    // The underscore names are from older versions of the spec.
    for key in ["image-data", "image_data"] {
        if let Some(icon) = hints.remove(key).and_then(from_data) {
            return Some(icon);
        }
    }
    let mut hint = |key: &str| -> Option<String> { hints.remove(key)?.try_into().ok() };
    let path = hint("image-path").or_else(|| hint("image_path"));
    let entry = hint("desktop-entry");
    for source in [path.as_deref(), Some(app_icon)].into_iter().flatten() {
        if let Some(icon) = from_name(source).await {
            return Some(icon);
        }
    }
    if let Some(icon) = hints.remove("icon_data").and_then(from_data) {
        return Some(icon);
    }
    let app = app_name.to_owned();
    let find = move || {
        [entry, Some(app.to_lowercase())]
            .into_iter()
            .flatten()
            .filter(|n| !n.is_empty() && !n.contains('/'))
            .find_map(|n| apps::app_icon(&n))
    };
    tokio::task::spawn_blocking(find).await.ok()?.map(Icon::File)
}

/// A path, `file://` URI, or icon name.
async fn from_name(source: &str) -> Option<Icon> {
    if source.is_empty() {
        return None;
    }
    let path = match source.strip_prefix("file://") {
        Some(uri) => PathBuf::from(percent_decode(uri)?),
        None if source.starts_with('/') => PathBuf::from(source),
        None => {
            let name = source.to_owned();
            return tokio::task::spawn_blocking(move || apps::icon(&name))
                .await
                .ok()?
                .map(Icon::File);
        }
    };
    let (probe, large) = tokio::task::spawn_blocking(move || {
        // Regular files only: opening a FIFO would block for good.
        let large = path.is_file().then(|| is_large(&path));
        (path, large)
    })
    .await
    .ok()?;
    match large? {
        None => (probe.extension()? == "svg").then_some(Icon::File(probe)),
        Some(true) => from_child(&probe).await,
        Some(false) => tokio::task::spawn_blocking(move || open(&probe).ok().map(shrink))
            .await
            .ok()?,
    }
}

/// Whether a picture is too big to decode here; `None` if it isn't one.
fn is_large(path: &Path) -> Option<bool> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    Some(u64::from(w) * u64::from(h) > MAX_PIXELS_HERE)
}

fn open(path: &Path) -> Result<DynamicImage, String> {
    ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())
}

fn shrink(img: DynamicImage) -> Icon {
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        // Cheap pass first, then a good one.
        img.thumbnail(MAX_SIDE * 3, MAX_SIDE * 3)
            .resize(MAX_SIDE, MAX_SIDE, FilterType::CatmullRom)
    } else {
        img
    };
    let img = img.into_rgba8();
    Icon::Rgba {
        width: img.width(),
        height: img.height(),
        pixels: img.into_raw(),
    }
}

async fn from_child(path: &Path) -> Option<Icon> {
    let run = tokio::process::Command::new(std::env::current_exe().ok()?)
        .arg("__notification-icon")
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(CHILD_TIMEOUT, run).await.ok()?.ok()?;
    let png = image::load_from_memory(&out.stdout).ok()?;
    Some(shrink(png))
}

/// `ariel __notification-icon <path>`: the picture, scaled down, as PNG on
/// stdout.
pub fn child_main(args: &[String]) -> ExitCode {
    let result = (|| {
        let path = args.first().ok_or("missing path")?;
        let Icon::Rgba { width, height, pixels } = shrink(open(Path::new(path))?) else {
            return Err("not pixels".to_owned());
        };
        let img = RgbaImage::from_raw(width, height, pixels).ok_or("bad size")?;
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        std::io::stdout().write_all(&png).map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel __notification-icon: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The spec's raw image: width, height, rowstride, has_alpha, bits per
/// sample, channels, bytes.
fn from_data(value: OwnedVariant) -> Option<Icon> {
    let structure = Structure::try_from(value).ok()?;
    let (w, h, stride, _alpha, bits, channels, data): (i32, i32, i32, bool, i32, i32, Vec<u8>) =
        structure.try_into().ok()?;
    if bits != 8 {
        return None;
    }
    let size = |v: i32| usize::try_from(v).ok().filter(|v| *v > 0);
    raw_image(size(w)?, size(h)?, size(stride)?, size(channels)?, &data).map(shrink)
}

/// Rows without their padding. `None` unless `data` really holds that much.
fn raw_image(w: usize, h: usize, stride: usize, channels: usize, data: &[u8]) -> Option<DynamicImage> {
    let row = w.checked_mul(channels)?;
    // The last row may come without padding.
    let needed = stride.checked_mul(h - 1)?.checked_add(row)?;
    if stride < row || data.len() < needed {
        return None;
    }
    let mut pixels = Vec::with_capacity(row * h);
    for line in data.chunks(stride).take(h) {
        pixels.extend_from_slice(&line[..row]);
    }
    let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    match channels {
        3 => RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8),
        4 => RgbaImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgba8),
        _ => None,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_images() {
        // 2×2 RGB, rows padded to 8 bytes, the last one not.
        let data = [1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
        let img = raw_image(2, 2, 8, 3, &data).unwrap().into_rgb8();
        assert_eq!(img.into_raw(), (1..=12).collect::<Vec<u8>>());
        // Claims more than it has, or rows shorter than their pixels.
        assert!(raw_image(2, 3, 8, 3, &data).is_none());
        assert!(raw_image(3, 1, 8, 3, &data).is_none());
        assert!(raw_image(usize::MAX, 2, 8, 4, &data).is_none());
        assert!(raw_image(2, 2, 2, 1, &data).is_none());
    }

    #[test]
    fn shrinks() {
        let Icon::Rgba { width, height, pixels } = shrink(DynamicImage::new_rgb8(400, 200)) else {
            panic!("not pixels");
        };
        assert_eq!((width, height, pixels.len()), (96, 48, 96 * 48 * 4));
    }

    #[test]
    fn uris() {
        assert_eq!(percent_decode("/a%20b/%C3%A9.png").as_deref(), Some("/a b/é.png"));
        assert_eq!(percent_decode("/bad%2"), None);
    }
}
