//! Prepare a still wallpaper for one output: scale it once to the output's
//! exact pixel size (cover / contain / fill), and cut it into tiles of at
//! most 1024 px, saved as PNGs under `$XDG_CACHE_HOME/ariel/wallpaper/`.
//!
//! Why tiles: iced's texture atlas works in 2048 px layers and silently
//! draws nothing for some larger images, and a 2880×1800 screen is larger.
//! Smaller still to suit how iced uploads them (see [`TILE`]).
//! Why files: an image handle made from a path lets iced decode it, upload
//! it and then drop the CPU copy; a handle made from pixels in memory would
//! keep ~20 MB per screen alive in our own state.
//!
//! Results are cached by source path, its mtime and size, the target size
//! and the fit, so later starts don't re-scale.

use crate::config::WallpaperFit;
use crate::palette::scheme::Scheme;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, RgbaImage};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// iced uploads images through a staging belt of 4 MiB chunks and keeps
/// every chunk it ever made for reuse; an image larger than a chunk gets a
/// new chunk its own size, and on the GL backend that's heap memory kept
/// for good (~80 MB after a few differently sized pictures). 1024² RGBA is
/// exactly 4 MiB.
const TILE: u32 = 1024;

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
    (width, height, fit as u8, TILE).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Tile sizes along one axis: full tiles, then the remainder.
fn spans(total: u32, tile: u32) -> Vec<u32> {
    let mut out = vec![tile; (total / tile) as usize];
    if !total.is_multiple_of(tile) {
        out.push(total % tile);
    }
    out
}

fn layout(dir: &Path, width: u32, height: u32, tile: u32, ext: &str) -> Prepared {
    let rows = spans(height, tile)
        .into_iter()
        .enumerate()
        .map(|(r, h)| {
            spans(width, tile)
                .into_iter()
                .enumerate()
                .map(|(c, w)| Tile {
                    path: dir.join(format!("{r}-{c}.{ext}")),
                    width: w,
                    height: h,
                })
                .collect()
        })
        .collect();
    Prepared { rows }
}

/// Blocking: tiles of `src` for a `width`×`height` output, made by a child
/// process unless cached (see [`thumbnail_in_child`]).
pub fn prepare_in_child(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> Result<Prepared, String> {
    if width == 0 || height == 0 {
        return Err("output has no size yet".into());
    }
    let dir = cache_dir().join(key(src, width, height, fit));
    if !dir.join("done").exists() {
        // One at a time: decoding and scaling a 4K image briefly needs
        // ~100 MB, and several outputs at once would multiply that.
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let (w, h) = (width.to_string(), height.to_string());
        child(&["wallpaper", &src.to_string_lossy(), flag(false), &w, &h, fit_name(fit)])?;
    }
    Ok(layout(&dir, width, height, TILE, "png"))
}

/// Blocking: decode, scale and write tiles (or reuse cached ones).
fn prepare(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> Result<Prepared, String> {
    if width == 0 || height == 0 {
        return Err("output has no size yet".into());
    }
    let dir = cache_dir().join(key(src, width, height, fit));
    let prepared = layout(&dir, width, height, TILE, "png");
    if dir.join("done").exists() {
        return Ok(prepared);
    }
    render(src, &dir, &prepared, width, height, fit).map(|()| prepared)
}

fn render(
    src: &Path,
    dir: &Path,
    prepared: &Prepared,
    width: u32,
    height: u32,
    fit: WallpaperFit,
) -> Result<(), String> {
    let img = open(src)?;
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
    let img = open(src)?;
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
    // The lock screen's frame and the colours both ask when a video starts;
    // the second waits, rather than read a half-written file.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if out.exists() {
        return Ok(out);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("mpv")
        .args([
            "--no-config",
            "--really-quiet",
            "--no-audio",
            "--start=10%",
            "--frames=1",
            "--vo=image",
        ])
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

/// Selector thumbnails and previews are made by a short-lived child
/// process (`ariel __cache …`, see [`child_main`]): decoding a big picture
/// in the shell left ~100 MB in its heap that `malloc_trim` couldn't give
/// back (measured after browsing 16 new previews). A child's memory all
/// goes when it exits. These wrappers return at once when it's cached.
pub fn thumbnail_in_child(src: &Path, video: bool, width: u32, height: u32) -> Result<PathBuf, String> {
    if let Some(path) = cached_thumbnail(src, width, height) {
        return Ok(path);
    }
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    child(&[
        "thumbnail",
        &src.to_string_lossy(),
        flag(video),
        &width.to_string(),
        &height.to_string(),
    ])?;
    cached_thumbnail(src, width, height).ok_or_else(|| format!("{}: no thumbnail made", src.display()))
}

pub fn preview_in_child(
    src: &Path,
    video: bool,
    width: u32,
    height: u32,
    fit: WallpaperFit,
) -> Result<Prepared, String> {
    if let Some(prepared) = cached_preview(src, width, height, fit) {
        return Ok(prepared);
    }
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (w, h) = (width.to_string(), height.to_string());
    child(&["preview", &src.to_string_lossy(), flag(video), &w, &h, fit_name(fit)])?;
    cached_preview(src, width, height, fit).ok_or_else(|| format!("{}: no preview made", src.display()))
}

/// Bump when schemes are made differently, so cached ones aren't used.
const SCHEME_VERSION: u32 = 1;

fn scheme_path(src: &Path) -> PathBuf {
    let key = key(src, SCHEME_VERSION, 0, WallpaperFit::Cover);
    cache_dir().join("schemes").join(format!("{key}.json"))
}

fn last_scheme_path() -> PathBuf {
    cache_dir().join("schemes").join("last.json")
}

fn read_scheme(path: &Path) -> Option<Scheme> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The scheme of `src`, if it's been made already. Cheap.
pub fn cached_scheme(src: &Path) -> Option<Scheme> {
    read_scheme(&scheme_path(src))
}

/// The one used most recently.
pub fn last_scheme() -> Option<Scheme> {
    read_scheme(&last_scheme_path())
}

/// Blocking: colours for `src` (a video's still frame), cached.
pub fn scheme_in_child(src: &Path, video: bool) -> Result<Scheme, String> {
    let scheme = match cached_scheme(src) {
        Some(s) => s,
        None => {
            // Here rather than in the child, to share its lock.
            let image = if video { video_still(src)? } else { src.to_path_buf() };
            child(&["scheme", &src.to_string_lossy(), &image.to_string_lossy()])?;
            cached_scheme(src).ok_or_else(|| format!("{}: no colours made", src.display()))?
        }
    };
    if last_scheme() != Some(scheme) {
        // Only for the next start's first frames, so failing is fine.
        let _ = save_scheme(&scheme, &last_scheme_path());
    }
    Ok(scheme)
}

/// Written to a temporary name first, so a half-written file is never read.
fn save_scheme(scheme: &Scheme, path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().ok_or("no cache directory")?).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    let json = serde_json::to_vec(scheme).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Blocking: make and cache the scheme of `src` from `image`.
fn scheme(src: &Path, image: &Path) -> Result<(), String> {
    // Small is enough, and averages out noise.
    let small = open(image)?.thumbnail(160, 160).to_rgb8();
    save_scheme(&Scheme::from_pixels(small.pixels().map(|p| p.0)), &scheme_path(src))
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

fn fit_name(fit: WallpaperFit) -> &'static str {
    match fit {
        WallpaperFit::Cover => "cover",
        WallpaperFit::Contain => "contain",
        WallpaperFit::Fill => "fill",
    }
}

fn child(args: &[&str]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("__cache").args(args).stdin(std::process::Stdio::null());
    // SAFETY: prctl is async-signal-safe, which is all pre_exec requires.
    // The child dies with the shell rather than finishing for nobody.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let out = cmd.output().map_err(|e| format!("ariel __cache: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// `ariel __cache thumbnail <src> <video 0|1> <w> <h>` or
/// `ariel __cache preview|wallpaper <src> <video 0|1> <w> <h> <fit>`: make one cached
/// file and exit; or `ariel __cache scheme <src> <image>`. Only the shell
/// runs this.
pub fn child_main(args: &[String]) -> std::process::ExitCode {
    let result = (|| {
        let arg = |i: usize| args.get(i).map(String::as_str).ok_or("missing argument");
        let num = |i: usize| arg(i)?.parse::<u32>().map_err(|e| e.to_string());
        if arg(0)? == "scheme" {
            return scheme(Path::new(arg(1)?), Path::new(arg(2)?));
        }
        let (src, video) = (Path::new(arg(1)?), arg(2)? == "1");
        match arg(0)? {
            "thumbnail" => thumbnail(src, video, num(3)?, num(4)?).map(drop),
            job @ ("preview" | "wallpaper") => {
                let fit = match arg(5)? {
                    "contain" => WallpaperFit::Contain,
                    "fill" => WallpaperFit::Fill,
                    _ => WallpaperFit::Cover,
                };
                if job == "preview" {
                    preview(src, video, num(3)?, num(4)?, fit).map(drop)
                } else {
                    prepare(src, num(3)?, num(4)?, fit).map(drop)
                }
            }
            other => Err(format!("unknown cache job {other:?}")),
        }
    })();
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Where a selector card's thumbnail for `src` is (or will be) cached:
/// `width`×`height` px, cropped to that shape.
fn thumbnail_path(src: &Path, width: u32, height: u32) -> PathBuf {
    cache_dir()
        .join("thumbs")
        .join(format!("{}.jpg", key(src, width, height, WallpaperFit::Cover)))
}

/// The cached thumbnail, if it's been made already. Cheap (one stat).
pub fn cached_thumbnail(src: &Path, width: u32, height: u32) -> Option<PathBuf> {
    let path = thumbnail_path(src, width, height);
    path.exists().then_some(path)
}

/// Blocking: a `width`×`height` JPEG of `src` (a video's still frame),
/// cropped to fill, cached. Small (~100 KB), for selector cards.
fn thumbnail(src: &Path, video: bool, width: u32, height: u32) -> Result<PathBuf, String> {
    let out = thumbnail_path(src, width, height);
    if out.exists() {
        return Ok(out);
    }
    let image = if video { video_still(src)? } else { src.to_path_buf() };
    let img = open(&image)?;
    // A cheap pre-shrink first; resize_to_fill on a full 8K image is slow.
    let img = if img.width() > width * 3 && img.height() > height * 3 {
        img.thumbnail(width * 2, height * 2)
    } else {
        img
    };
    save_jpeg(
        &img.resize_to_fill(width, height, FilterType::CatmullRom).to_rgb8(),
        &out,
        88,
    )?;
    Ok(out)
}

/// Blocking: what `src` (a video's still frame) looks like as the
/// wallpaper of a `width`×`height` output, as JPEG tiles of at most
/// `TILE` px, cached. The selector draws it behind the cards.
fn preview(src: &Path, video: bool, width: u32, height: u32, fit: WallpaperFit) -> Result<Prepared, String> {
    if width == 0 || height == 0 {
        return Err("output has no size yet".into());
    }
    let (dir, prepared) = preview_layout(src, width, height, fit);
    if dir.join("done").exists() {
        return Ok(prepared);
    }
    let image = if video { video_still(src)? } else { src.to_path_buf() };
    let result = (|| {
        let img = open(&image)?;
        let scaled = DynamicImage::ImageRgba8(scale(img, width, height, fit)).to_rgb8();
        let mut y = 0;
        for row in &prepared.rows {
            let mut x = 0;
            for tile in row {
                let part = scaled.view(x, y, tile.width, tile.height).to_image();
                save_jpeg(&part, &tile.path, 90)?;
                x += tile.width;
            }
            y += row.first().map_or(0, |t| t.height);
        }
        std::fs::write(dir.join("done"), b"").map_err(|e| e.to_string())
    })();
    result.map(|()| prepared)
}

/// Forget a preview made of a picture that won't be needed again.
pub fn drop_preview(p: &Prepared) {
    if let Some(dir) = p.rows.first().and_then(|r| r.first()).and_then(|t| t.path.parent()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn preview_layout(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> (PathBuf, Prepared) {
    let dir = cache_dir().join("previews").join(key(src, width, height, fit));
    let prepared = layout(&dir, width, height, TILE, "jpg");
    (dir, prepared)
}

fn cached_preview(src: &Path, width: u32, height: u32, fit: WallpaperFit) -> Option<Prepared> {
    let (dir, prepared) = preview_layout(src, width, height, fit);
    dir.join("done").exists().then_some(prepared)
}

/// Written to a temporary name first, so a half-written file never looks cached.
fn save_jpeg(img: &image::RgbImage, path: &Path, quality: u8) -> Result<(), String> {
    use image::codecs::jpeg::JpegEncoder;
    let dir = path.parent().ok_or("no cache directory")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = path.with_extension("tmp");
    let file = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    JpegEncoder::new_with_quality(std::io::BufWriter::new(file), quality)
        .encode_image(img)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// A screenshot cut into PNG tiles of at most `TILE` px in `dir`,
/// for the review overlay to draw at full size (lossless, so text stays
/// sharp). Blocking; run by the `ariel __screenshot` child.
pub fn cut_screenshot(src: &Path, dir: &Path) -> Result<Prepared, String> {
    let img = open(src)?.to_rgba8();
    let prepared = screenshot_tiles(dir, img.width(), img.height());
    let mut y = 0;
    for row in &prepared.rows {
        let mut x = 0;
        for tile in row {
            let part = img.view(x, y, tile.width, tile.height).to_image();
            save_fast(&part, &tile.path).map_err(|e| format!("{}: {e}", tile.path.display()))?;
            x += tile.width;
        }
        y += row.first().map_or(0, |t| t.height);
    }
    Ok(prepared)
}

/// Where [`cut_screenshot`] put the tiles of a `width`×`height` image.
pub fn screenshot_tiles(dir: &Path, width: u32, height: u32) -> Prepared {
    layout(dir, width, height, TILE, "png")
}

/// Decode by content, not extension: some downloads are JPEGs named
/// `.png`.
fn open(path: &Path) -> Result<DynamicImage, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    image::ImageReader::open(path)
        .map_err(|e| fail(&e))?
        .with_guessed_format()
        .map_err(|e| fail(&e))?
        .decode()
        .map_err(|e| fail(&e))
}

/// PNG with fast compression: these are a local cache, written once.
fn save_fast(img: &RgbaImage, path: &Path) -> Result<(), String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    PngEncoder::new_with_quality(
        std::io::BufWriter::new(file),
        CompressionType::Fast,
        PngFilter::Adaptive,
    )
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
        assert_eq!(spans(1024, TILE), vec![1024]);
        assert_eq!(spans(1800, TILE), vec![1024, 776]);
        assert_eq!(spans(2880, TILE), vec![1024, 1024, 832]);
    }

    #[test]
    fn layout_covers_everything() {
        let p = layout(Path::new("/x"), 2880, 1800, TILE, "png");
        assert_eq!(p.rows.len(), 2);
        assert_eq!(p.rows[0].iter().map(|t| t.width).sum::<u32>(), 2880);
    }

    #[test]
    fn prepares_and_caches() {
        let dir = std::env::temp_dir().join(format!("ariel-tiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: tests in this module don't read the variable concurrently.
        unsafe { std::env::set_var("XDG_CACHE_HOME", &dir) };
        let src = dir.join("src.png");
        RgbaImage::from_pixel(300, 200, image::Rgba([10, 20, 30, 255]))
            .save(&src)
            .unwrap();
        let p = prepare(&src, 2100, 100, WallpaperFit::Cover).unwrap();
        assert_eq!(p.rows[0].len(), 3);
        assert!(p.rows[0].iter().all(|t| t.path.exists()));
        // Second call reuses the cache.
        assert_eq!(prepare(&src, 2100, 100, WallpaperFit::Cover).unwrap(), p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
