//! Reload the config when its file changes (inotify via `notify`).
//!
//! Watches the config *directory*, not the file: editors save by writing a
//! new file and renaming it over the old one, and Nix-managed configs are
//! symlinks that get swapped, and both replace the file a direct watch holds.

use super::{Config, load, path};
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use notify::{RecursiveMode, Watcher};
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum Event {
    Loaded(Box<Config>),
    Failed(String),
}

/// Editors often emit several events per save; wait this long for the burst
/// to finish before reloading.
const DEBOUNCE: Duration = Duration::from_millis(100);

pub fn events() -> impl Stream<Item = Event> {
    stream::channel(4, |mut out: Sender<Event>| async move {
        if let Err(e) = watch(&mut out).await {
            eprintln!("ariel: config reload disabled: {e}");
        }
        // Keep the subscription alive without busy-looping.
        std::future::pending::<()>().await;
    })
}

async fn watch(out: &mut Sender<Event>) -> Result<(), String> {
    let file = path();
    let dir = file.parent().ok_or("config path has no parent")?.to_owned();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let (tx, mut rx) = tokio::sync::mpsc::channel::<notify::Event>(32);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            let _ = tx.blocking_send(ev);
        }
    })
    .map_err(|e| e.to_string())?;
    watcher
        .watch(&dir, RecursiveMode::NonRecursive)
        .map_err(|e| format!("{}: {e}", dir.display()))?;

    let name = file.file_name().map(ToOwned::to_owned);
    while let Some(ev) = rx.recv().await {
        if ev.kind.is_access() || !ev.paths.iter().any(|p| p.file_name() == name.as_deref()) {
            continue;
        }
        tokio::time::sleep(DEBOUNCE).await;
        while rx.try_recv().is_ok() {}

        let event = match load() {
            Ok(cfg) => Event::Loaded(Box::new(cfg)),
            Err(e) => Event::Failed(e),
        };
        out.send(event).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}
