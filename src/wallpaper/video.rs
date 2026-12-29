//! mpvpaper processes, and asking the mpv inside where it is.

use serde_json::{Value, json};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep, timeout};

/// Where a video's still frame is taken, and so where it starts.
pub const START: &str = "10%";

/// A playing video; stops when dropped.
pub struct Video {
    child: Child,
    pub file: PathBuf,
    /// mpv's control socket.
    pub socket: PathBuf,
}

impl Video {
    /// Play `file` on `output`, on the background layer, or on `layer` (the
    /// selector's preview, which doesn't auto-pause: it's under a mostly
    /// transparent overlay that might count as covering it).
    pub fn play(output: &str, file: &Path, start: &str, extra: &str, layer: Option<&str>) -> std::io::Result<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let socket = runtime.join(format!("ariel-mpv-{}-{n}.sock", std::process::id()));

        let options = format!(
            "no-audio loop-file=inf panscan=1.0 hwdec=auto-safe start={start} input-ipc-server={} {extra}",
            socket.display()
        );
        let mut cmd = Command::new("mpvpaper");
        match layer {
            Some(layer) => cmd.arg("--layer").arg(layer),
            None => cmd.arg("--auto-pause"),
        };
        cmd.arg("-o")
            .arg(options.trim())
            .arg(output)
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: prctl is async-signal-safe, which is all pre_exec requires.
        // Kills mpvpaper if ariel dies, so it never outlives the shell.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        Ok(Self {
            child: cmd.spawn()?,
            file: file.to_owned(),
            socket,
        })
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Seconds into the file, if mpv is up and has it loaded.
pub async fn position(socket: PathBuf) -> Option<f64> {
    let reply = command(&socket, json!(["get_property", "time-pos"]), Duration::from_millis(200)).await?;
    reply.get("data")?.as_f64()
}

/// Stop the video where it is and save the frame it shows to `path`.
pub async fn freeze(socket: PathBuf, path: PathBuf) -> Option<()> {
    let quick = Duration::from_millis(600);
    command(&socket, json!(["set_property", "pause", true]), quick).await?;
    let shot = json!(["screenshot-to-file", path.to_str()?, "video"]);
    let reply = command(&socket, shot, quick).await?;
    (reply.get("error")? == "success").then_some(())
}

/// Send one command and return the reply to it.
async fn command(socket: &Path, command: Value, limit: Duration) -> Option<Value> {
    let ask = async {
        let (r, mut w) = UnixStream::connect(socket).await.ok()?.into_split();
        let request = json!({"command": command, "request_id": 1});
        w.write_all(format!("{request}\n").as_bytes()).await.ok()?;
        let mut lines = BufReader::new(r).lines();
        // Events come down the same line.
        while let Some(line) = lines.next_line().await.ok()? {
            let reply: Value = serde_json::from_str(&line).ok()?;
            if reply.get("request_id").and_then(Value::as_i64) == Some(1) {
                return Some(reply);
            }
        }
        None
    };
    timeout(limit, ask).await.ok()?
}

/// Wait until the video moves, which means frames are on screen. If it's
/// loaded but holds still (paused, or a single frame), a moment is enough.
/// Gives up quietly after a while: a video that never starts shouldn't
/// keep anything else waiting.
pub async fn playing(socket: PathBuf) {
    const GIVE_UP: Duration = Duration::from_secs(8);
    const STILL: Duration = Duration::from_millis(900);
    let started = Instant::now();
    let mut first: Option<(f64, Instant)> = None;
    while started.elapsed() < GIVE_UP {
        if let Some(now) = position(socket.clone()).await {
            let (from, since) = *first.get_or_insert((now, Instant::now()));
            if (now - from).abs() > 0.06 || since.elapsed() > STILL {
                return;
            }
        }
        sleep(Duration::from_millis(30)).await;
    }
}
