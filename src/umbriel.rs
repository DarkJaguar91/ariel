//! Client for umbriel's IPC socket: one JSON object per line.
//! See umbriel's docs/user/ipc.md.

use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Debug, Clone, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub index: u32,
    pub name: String,
    pub output: String,
    pub active: bool,
    pub focused: bool,
    pub occupied: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    Workspaces(Vec<Workspace>),
    Disconnected,
}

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
        return Err(err.to_string());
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

async fn listen(out: &mut Sender<Event>) -> Result<(), String> {
    // Snapshot first, so the bar fills in without waiting for a change.
    if let Ok(ws) = request(json!({"cmd": "workspaces"})).await {
        if let Ok(ws) = serde_json::from_value(ws) {
            let _ = out.send(Event::Workspaces(ws)).await;
        }
    }

    let stream = UnixStream::connect(socket_path())
        .await
        .map_err(|e| e.to_string())?;
    let (r, mut w) = stream.into_split();
    w.write_all(b"{\"cmd\":\"subscribe\",\"events\":[\"workspaces\"]}\n")
        .await
        .map_err(|e| e.to_string())?;

    let mut lines = BufReader::new(r).lines();
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let Ok(env) = serde_json::from_str::<Envelope>(&line) else {
            continue;
        };
        // Payloads are full snapshots: replace, don't merge.
        if env.event.as_deref() == Some("workspaces") {
            if let Some(Ok(ws)) = env.data.map(serde_json::from_value) {
                out.send(Event::Workspaces(ws))
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}
