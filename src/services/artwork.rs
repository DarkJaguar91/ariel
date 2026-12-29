//! Album covers from the address a player gives: a local file, or a web
//! address (Spotify), fetched with curl.

use super::thumbnail::{self, Pixels};
use crate::format::percent_decode;
use std::path::Path;
use std::process::Stdio;

const MAX_BYTES: usize = 10 << 20;
const TIMEOUT: &str = "10";

/// The cover at `url` with its longest side at most `max` pixels.
pub async fn load(url: String, max: u32) -> Option<Pixels> {
    if let Some(path) = url.strip_prefix("file://") {
        return thumbnail::of_file(Path::new(&percent_decode(path)?), max).await;
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let out = tokio::process::Command::new("curl")
        .args(["--silent", "--fail", "--location", "--max-time", TIMEOUT])
        // Redirects can't lead to file:// and the like.
        .args(["--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--max-filesize", &MAX_BYTES.to_string(), "--", &url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .inspect_err(|e| eprintln!("ariel: artwork: curl: {e}"))
        .ok()?;
    if !out.status.success() || out.stdout.len() > MAX_BYTES {
        return None;
    }
    thumbnail::of_bytes(&out.stdout, max).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read, Write};

    /// Needs curl, which the package build doesn't have:
    /// `cargo test artwork -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn fetches_from_the_web() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(300, 150)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        std::thread::spawn(move || {
            for reply in [&png[..], b"<html>not a picture</html>"] {
                let (mut client, _) = server.accept().unwrap();
                let _ = client.read(&mut [0; 4096]);
                let _ = write!(
                    client,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.len()
                );
                let _ = client.write_all(reply);
            }
        });
        let cover = load(format!("http://{address}/cover"), 100).await.expect("a cover");
        assert_eq!((cover.width, cover.height), (100, 50));
        assert_eq!(load(format!("http://{address}/page"), 100).await, None);
        assert_eq!(load("ftp://example.com/x.png".into(), 100).await, None);
    }
}
