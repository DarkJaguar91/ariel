//! Client for umbriel's IPC socket: one JSON object per line.
//! See umbriel's docs/user/ipc.md.

use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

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
