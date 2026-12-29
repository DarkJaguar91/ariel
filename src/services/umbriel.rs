//! Client for umbriel's IPC socket: one JSON object per line.
//! See umbriel's docs/user/ipc.md.

use super::apps::shell_quote;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

#[derive(Debug, Clone, Deserialize)]
pub struct Workspace {
    pub index: u32,
    pub name: String,
    pub output: String,
    pub active: bool,
    pub focused: bool,
    pub occupied: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Output {
    pub name: String,
    pub enabled: bool,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub logical_size: Size,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

fn one() -> f64 {
    1.0
}

impl Output {
    /// Size in device pixels.
    pub fn physical_size(&self) -> (u32, u32) {
        let px = |v: u32| (f64::from(v) * self.scale).round() as u32;
        (px(self.logical_size.width), px(self.logical_size.height))
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Workspaces(Vec<Workspace>),
    Outputs(Vec<Output>),
    Disconnected,
}

/// Events ariel subscribes to. Payloads are full snapshots.
const EVENTS: &[&str] = &["workspaces", "outputs"];

#[derive(Deserialize)]
struct Envelope {
    event: Option<String>,
    data: Option<Value>,
}

/// `$UMBRIEL_SOCKET`, else `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("UMBRIEL_SOCKET") {
        return p.into();
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    PathBuf::from(runtime).join(format!("umbriel-{display}.sock"))
}

/// Send one request and return its `ok` payload.
pub async fn request(req: Value) -> Result<Value, String> {
    let stream = UnixStream::connect(socket_path())
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let (r, mut w) = stream.into_split();
    let mut line = req.to_string();
    line.push('\n');
    w.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;

    let reply = BufReader::new(r)
        .lines()
        .next_line()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("umbriel closed the connection")?;
    let mut reply: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if let Some(err) = reply.get("err") {
        // The message itself, not its JSON form with quotes around it.
        return Err(err.as_str().map_or_else(|| err.to_string(), str::to_owned));
    }
    Ok(reply.get_mut("ok").map(Value::take).unwrap_or(Value::Null))
}

pub async fn switch_workspace(index: u32, output: String) -> Result<(), String> {
    request(json!({
        "cmd": "action",
        "action": "workspace-switch",
        "workspace": index,
        "output": output,
    }))
    .await
    .map(|_| ())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Window {
    pub id: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub pid: i32,
    /// Has the keyboard right now. False while a popup holds it.
    #[serde(default)]
    pub focused: bool,
}

/// The window actions apply to: the focused one, or while a popup has the
/// keyboard, the one that had it before. `None` on an empty workspace.
pub async fn focused_window() -> Result<Option<Window>, String> {
    let reply = request(json!({"cmd": "focused-window"})).await?;
    // Anything without a window id means there's none.
    Ok(serde_json::from_value(reply).ok().filter(|w: &Window| !w.id.is_empty()))
}

pub async fn focus_window(id: &str) -> Result<(), String> {
    request(json!({"cmd": "action", "action": "window-focus", "window": id}))
        .await
        .map(|_| ())
}

/// Override a config value until umbriel exits; `value` is TOML. Its files
/// aren't changed.
pub async fn set_config(key: &'static str, value: String) -> Result<(), String> {
    request(json!({"cmd": "config-set", "args": [key, value]}))
        .await
        .map(|_| ())
}

/// Drop an override: the files count again.
pub async fn unset_config(key: &'static str) -> Result<(), String> {
    request(json!({"cmd": "config-unset", "args": [key]})).await.map(|_| ())
}

/// How long umbriel gets to start the token helper.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(1);

/// An activation token, which lets the app given it focus its window.
/// umbriel only hands them to programs it spawns, so have it spawn
/// `ariel __activation-token <socket>`, which sends its own back to us.
pub async fn activation_token() -> Result<String, String> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let runtime = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "no XDG_RUNTIME_DIR")?;
    let path = PathBuf::from(runtime).join(format!("ariel-token-{}-{n}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let token = tokio::time::timeout(TOKEN_TIMEOUT, spawn_for_token(&listener, &path)).await;
    let _ = std::fs::remove_file(&path);
    token.map_err(|_| "timed out".to_owned())?
}

async fn spawn_for_token(listener: &UnixListener, path: &Path) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = format!(
        "{} __activation-token {}",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(&path.to_string_lossy())
    );
    request(json!({"cmd": "action", "action": "spawn", "command": command})).await?;
    let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
    let mut token = String::new();
    stream.read_to_string(&mut token).await.map_err(|e| e.to_string())?;
    if token.is_empty() {
        return Err("umbriel gave none".into());
    }
    Ok(token)
}

/// `ariel __activation-token <socket>`: see [`activation_token`].
pub fn token_child_main(args: &[String]) -> std::process::ExitCode {
    use std::io::Write;
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let sent = args
        .first()
        .and_then(|path| std::os::unix::net::UnixStream::connect(path).ok())
        .is_some_and(|mut s| s.write_all(token.as_bytes()).is_ok());
    if sent {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

/// Live event stream. Reconnects if umbriel restarts.
pub fn events() -> impl Stream<Item = Event> {
    stream::channel(16, |mut out: Sender<Event>| async move {
        loop {
            let _ = listen(&mut out).await;
            if out.send(Event::Disconnected).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

fn decode(event: &str, data: Value) -> Option<Event> {
    fn parse<T: DeserializeOwned>(v: Value) -> Option<T> {
        serde_json::from_value(v)
            .inspect_err(|e| eprintln!("ariel: bad umbriel payload: {e}"))
            .ok()
    }
    match event {
        "workspaces" => parse(data).map(Event::Workspaces),
        "outputs" => parse(data).map(Event::Outputs),
        _ => None,
    }
}

async fn listen(out: &mut Sender<Event>) -> Result<(), String> {
    // A subscription starts with the current state of each family, so
    // there's no separate query (which raced with the subscribe: a change
    // in between was lost).
    let stream = UnixStream::connect(socket_path()).await.map_err(|e| e.to_string())?;
    let (r, mut w) = stream.into_split();
    let mut sub = json!({"cmd": "subscribe", "events": EVENTS}).to_string();
    sub.push('\n');
    w.write_all(sub.as_bytes()).await.map_err(|e| e.to_string())?;

    let mut lines = BufReader::new(r).lines();
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let Ok(Envelope {
            event: Some(name),
            data: Some(data),
        }) = serde_json::from_str(&line)
        else {
            continue;
        };
        if let Some(ev) = decode(&name, data) {
            out.send(ev).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
