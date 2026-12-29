//! Small versions of pictures from other apps (notification icons, copied
//! images). Big ones are decoded in a child process (`ariel __thumbnail`),
//! since the shell's heap doesn't give that memory back (see
//! wallpaper::tiles).

use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbaImage};
use std::io::{BufRead, Cursor, Read, Seek, Write};
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Pictures with more pixels than this go to a child.
const MAX_PIXELS_HERE: u64 = 1 << 20;
const CHILD_TIMEOUT: Duration = Duration::from_secs(5);

/// RGBA, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// `img` with its longest side at most `max` pixels.
pub fn shrink(img: DynamicImage, max: u32) -> Pixels {
    let img = if img.width() > max || img.height() > max {
        // Cheap pass first, then a good one.
        img.thumbnail(max * 3, max * 3).resize(max, max, FilterType::CatmullRom)
    } else {
        img
    };
    let img = img.into_rgba8();
    Pixels {
        width: img.width(),
        height: img.height(),
        data: img.into_raw(),
    }
}

/// Thumbnail of a picture file; `None` if it isn't one.
pub async fn of_file(path: &Path, max: u32) -> Option<Pixels> {
    let file = path.to_owned();
    let large = tokio::task::spawn_blocking(move || {
        // Regular files only: opening a FIFO would block for good.
        let size = file.is_file().then(|| size(ImageReader::open(&file).ok()?))??;
        Some(is_large(size))
    })
    .await
    .ok()??;
    if large {
        return in_child(&path.to_string_lossy(), None, max).await;
    }
    let file = path.to_owned();
    tokio::task::spawn_blocking(move || Some(shrink(decode(ImageReader::open(&file).ok()?).ok()?, max)))
        .await
        .ok()?
}

/// Thumbnail of an encoded picture; `None` if it can't be decoded.
pub async fn of_bytes(bytes: &[u8], max: u32) -> Option<Pixels> {
    if is_large(size_of_bytes(bytes)?) {
        return in_child("-", Some(bytes), max).await;
    }
    Some(shrink(decode(ImageReader::new(Cursor::new(bytes))).ok()?, max))
}

/// Width and height of an encoded picture, from its header.
pub fn size_of_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    size(ImageReader::new(Cursor::new(bytes)))
}

fn size<R: BufRead + Seek>(reader: ImageReader<R>) -> Option<(u32, u32)> {
    reader.with_guessed_format().ok()?.into_dimensions().ok()
}

fn is_large((w, h): (u32, u32)) -> bool {
    u64::from(w) * u64::from(h) > MAX_PIXELS_HERE
}

/// By content, not by file name.
fn decode<R: BufRead + Seek>(reader: ImageReader<R>) -> Result<DynamicImage, String> {
    reader
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())
}

async fn in_child(source: &str, stdin: Option<&[u8]>, max: u32) -> Option<Pixels> {
    let mut child = tokio::process::Command::new(std::env::current_exe().ok()?)
        .args(["__thumbnail", &max.to_string(), source])
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let run = async {
        // It reads everything before it writes, so this can't deadlock.
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(bytes).await.ok()?;
        }
        child.wait_with_output().await.ok()
    };
    let out = tokio::time::timeout(CHILD_TIMEOUT, run).await.ok()??;
    Some(shrink(image::load_from_memory(&out.stdout).ok()?, max))
}

/// `ariel __thumbnail <max> <path>`: the picture scaled down, as PNG on
/// stdout. `-` reads it from stdin.
pub fn child_main(args: &[String]) -> ExitCode {
    let result = (|| {
        let [max, source] = args else {
            return Err("usage: ariel __thumbnail <max> <path>".to_owned());
        };
        let max = max.parse().map_err(|_| "bad size")?;
        let img = if source == "-" {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            decode(ImageReader::new(Cursor::new(bytes)))?
        } else {
            decode(ImageReader::open(source).map_err(|e| e.to_string())?)?
        };
        let small = shrink(img, max);
        let img = RgbaImage::from_raw(small.width, small.height, small.data).ok_or("bad size")?;
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        std::io::stdout().write_all(&png).map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ariel __thumbnail: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks() {
        let small = shrink(DynamicImage::new_rgb8(400, 200), 96);
        assert_eq!((small.width, small.height, small.data.len()), (96, 48, 96 * 48 * 4));
        let same = shrink(DynamicImage::new_rgb8(20, 10), 96);
        assert_eq!((same.width, same.height), (20, 10));
    }

    #[test]
    fn reads_sizes() {
        let mut png = Vec::new();
        DynamicImage::new_rgb8(30, 20)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(size_of_bytes(&png), Some((30, 20)));
        assert_eq!(size_of_bytes(b"not a picture"), None);
    }
}
