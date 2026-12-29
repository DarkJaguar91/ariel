//! A notification's picture. Apps send pixels (`image-data`), a file, or
//! an icon name; pixels and photos are scaled down on arrival so a full
//! history stays small.

use crate::services::apps;
use crate::services::thumbnail::{self, Pixels};
use image::{DynamicImage, RgbImage, RgbaImage};
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::{OwnedVariant, Structure};

/// Longest side kept, in pixels: drawn at 40, up to 2.4× scale.
const MAX_SIDE: u32 = 96;

#[derive(Debug, Clone, PartialEq)]
pub enum Icon {
    /// A themed icon file (PNG or SVG).
    File(PathBuf),
    /// A picture the app sent, scaled down.
    Pixels(Pixels),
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
        Some(uri) => PathBuf::from(crate::format::percent_decode(uri)?),
        None if source.starts_with('/') => PathBuf::from(source),
        None => {
            let name = source.to_owned();
            return tokio::task::spawn_blocking(move || apps::icon(&name))
                .await
                .ok()?
                .map(Icon::File);
        }
    };
    if path.extension().is_some_and(|e| e == "svg") {
        return tokio::task::spawn_blocking(move || path.is_file().then_some(Icon::File(path)))
            .await
            .ok()?;
    }
    thumbnail::of_file(&path, MAX_SIDE).await.map(Icon::Pixels)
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
    raw_image(size(w)?, size(h)?, size(stride)?, size(channels)?, &data)
        .map(|img| Icon::Pixels(thumbnail::shrink(img, MAX_SIDE)))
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
}
