//! Prepare a still wallpaper for one output: scale it once to the output's
//! exact pixel size (cover / contain / fill), and cut it into tiles of at
//! most 2048 px, saved as PNGs under `$XDG_CACHE_HOME/ariel/wallpaper/`.
//!
//! Why tiles: iced's texture atlas works in 2048 px layers and silently
//! draws nothing for some larger images, and a 2880×1800 screen is larger.
//! Why files: an image handle made from a path lets iced decode it, upload
//! it and then drop the CPU copy; a handle made from pixels in memory would
//! keep ~20 MB per screen alive in our own state.
//!
//! Results are cached by source path, its mtime and size, the target size
//! and the fit, so later starts don't re-scale.

use crate::config::WallpaperFit;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, RgbaImage};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const TILE: u32 = 2048;

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// Tiles in rows, top to bottom, each row left to right.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub rows: Vec<Vec<Tile>>,
}

fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("ariel").join("wallpaper")
}

fn key(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> String {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    if let Ok(meta) = std::fs::metadata(src) {
        meta.len().hash(&mut h);
        meta.modified().ok().hash(&mut h);
    }
    (width, height, fit as u8).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Tile sizes along one axis: full tiles, then the remainder.
fn spans(total: u32) -> Vec<u32> {
    let mut out = vec![TILE; (total / TILE) as usize];
    if !total.is_multiple_of(TILE) {
        out.push(total % TILE);
    }
    out
}

fn layout(dir: &Path, width: u32, height: u32) -> Prepared {
    let rows = spans(height)
        .into_iter()
        .enumerate()
        .map(|(r, h)| {
            spans(width)
                .into_iter()
                .enumerate()
                .map(|(c, w)| Tile {
                    path: dir.join(format!("{r}-{c}.png")),
                    width: w,
                    height: h,
                })
                .collect()
        })
        .collect();
    Prepared { rows }
}

/// Blocking: decode, scale and write tiles (or reuse cached ones).
pub fn prepare(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> Result<Prepared, String> {
    if width == 0 || height == 0 {
        return Err("output has no size yet".into());
    }
    let dir = cache_dir().join(key(src, width, height, fit));
    let prepared = layout(&dir, width, height);
    if dir.join("done").exists() {
        return Ok(prepared);
    }
    // One at a time: decoding and scaling a 4K image briefly needs ~100 MB,
    // and doing several outputs at once multiplies that peak.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if dir.join("done").exists() {
        return Ok(prepared);
    }
    let result = render(src, &dir, &prepared, width, height, fit);
    // glibc keeps freed blocks this size around; hand them back.
    // SAFETY: malloc_trim only releases free memory.
    unsafe { libc::malloc_trim(0) };
    result.map(|()| prepared)
}

fn render(src: &Path, dir: &Path, prepared: &Prepared, width: u32, height: u32, fit: WallpaperFit) -> Result<(), String> {
    let img = image::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let scaled = scale(img, width, height, fit);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut y = 0;
    for row in &prepared.rows {
        let mut x = 0;
        for tile in row {
            let part = scaled.view(x, y, tile.width, tile.height).to_image();
            save_fast(&part, &tile.path).map_err(|e| format!("{}: {e}", tile.path.display()))?;
            x += tile.width;
        }
        y += row.first().map_or(0, |t| t.height);
    }
    std::fs::write(dir.join("done"), b"").map_err(|e| e.to_string())
}

/// A copy of `src` no larger than `max` px on either side (cached), for
/// places that show one image scaled by iced (the lock screen).
pub fn fit_within(src: &Path, max: u32) -> Result<PathBuf, String> {
    let dir = cache_dir().join(format!("fit-{}", key(src, max, max, WallpaperFit::Contain)));
    let out = dir.join("image.png");
    if out.exists() {
        return Ok(out);
    }
    let img = image::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let scaled = if img.width() > max || img.height() > max {
        img.resize(max, max, FilterType::CatmullRom)
    } else {
        img
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    save_fast(&scaled.to_rgba8(), &out)?;
    // SAFETY: malloc_trim only releases free memory.
    unsafe { libc::malloc_trim(0) };
    Ok(out)
}

/// A still frame from a video (10% in, past any fade from black), cached.
/// Uses mpv, which video wallpapers need anyway. Slow (seconds for 4K), so
/// the shell calls it when a video wallpaper starts, ahead of any lock.
pub fn video_still(src: &Path) -> Result<PathBuf, String> {
    let dir = cache_dir().join(format!("still-{}", key(src, 0, 0, WallpaperFit::Cover)));
    let out = dir.join("00000001.jpg");
    if out.exists() {
        return Ok(out);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("mpv")
        .args(["--no-config", "--really-quiet", "--no-audio", "--start=10%", "--frames=1", "--vo=image"])
        .args(["--vo-image-format=jpg", "--vo-image-jpeg-quality=92"])
        .arg(format!("--vo-image-outdir={}", dir.display()))
        .arg(src)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("mpv: {e}"))?;
    if !status.success() || !out.exists() {
        return Err(format!("mpv couldn't take a frame from {}", src.display()));
    }
    Ok(out)
}

/// PNG with fast compression: these are a local cache, written once.
fn save_fast(img: &RgbaImage, path: &Path) -> Result<(), String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    PngEncoder::new_with_quality(std::io::BufWriter::new(file), CompressionType::Fast, PngFilter::Adaptive)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())
}

fn scale(img: DynamicImage, width: u32, height: u32, fit: WallpaperFit) -> RgbaImage {
    // Catmull-Rom: sharp enough, much faster than Lanczos on 4K sources.
    let filter = FilterType::CatmullRom;
    match fit {
        WallpaperFit::Cover => img.resize_to_fill(width, height, filter).to_rgba8(),
        WallpaperFit::Fill => img.resize_exact(width, height, filter).to_rgba8(),
        WallpaperFit::Contain => {
            let fitted = img.resize(width, height, filter).to_rgba8();
            let mut canvas = RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
            let x = (width - fitted.width()) / 2;
            let y = (height - fitted.height()) / 2;
            image::imageops::overlay(&mut canvas, &fitted, i64::from(x), i64::from(y));
            canvas
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_sizes() {
        assert_eq!(spans(1800), vec![1800]);
        assert_eq!(spans(2048), vec![2048]);
        assert_eq!(spans(2880), vec![2048, 832]);
        assert_eq!(spans(5000), vec![2048, 2048, 904]);
    }

    #[test]
    fn layout_covers_everything() {
        let p = layout(Path::new("/x"), 2880, 1800);
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].iter().map(|t| t.width).sum::<u32>(), 2880);
    }

    #[test]
    fn prepares_and_caches() {
        let dir = std::env::temp_dir().join(format!("ariel-tiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: tests in this module don't read the variable concurrently.
        unsafe { std::env::set_var("XDG_CACHE_HOME", &dir) };
        let src = dir.join("src.png");
        RgbaImage::from_pixel(300, 200, image::Rgba([10, 20, 30, 255])).save(&src).unwrap();
        let p = prepare(&src, 2100, 100, WallpaperFit::Cover).unwrap();
        assert_eq!(p.rows[0].len(), 2);
        assert!(p.rows[0].iter().all(|t| t.path.exists()));
        // Second call reuses the cache.
        assert_eq!(prepare(&src, 2100, 100, WallpaperFit::Cover).unwrap(), p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
