//! Listens on [`super::socket_path`] and turns each line into a [`Command`].

use super::{Command, socket_path};
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

pub fn events() -> impl Stream<Item = Command> {
    stream::channel(8, |out: Sender<Command>| async move {
        if let Err(e) = serve(&out).await {
            eprintln!("ariel: command socket disabled: {e}");
        }
        std::future::pending::<()>().await;
    })
}

/// A client gets this long to send its line.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// Longer than any command (`screenshot-ready <dir>` is the longest).
const MAX_LINE: u64 = 4096;

async fn serve(out: &Sender<Command>) -> Result<(), String> {
    let path = socket_path();
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(format!("{} belongs to another running ariel", path.display()));
    }
    // Left over from a previous run that didn't clean up.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;

    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                // Out of file descriptors, say. Don't spin on it.
                eprintln!("ariel: command socket: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        // Each client on its own task, so one that connects and never
        // writes (a stray `nc -U`) can't hold up every keybind.
        tokio::spawn(handle(stream, out.clone()));
    }
}

/// Read one command (with a deadline and a size limit), queue it, reply.
async fn handle(stream: UnixStream, mut out: Sender<Command>) {
    let (r, mut w) = stream.into_split();
    let mut line = String::new();
    let mut reader = BufReader::new(r.take(MAX_LINE));
    match tokio::time::timeout(READ_TIMEOUT, reader.read_line(&mut line)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return eprintln!("ariel: command socket: {e}"),
        Err(_) => return,
    }
    let reply = match line.parse::<Command>() {
        // `ok` means queued: the shell carries it out right after.
        Ok(cmd) => match out.send(cmd).await {
            Ok(()) => "ok\n".to_owned(),
            Err(_) => "err shutting down\n".to_owned(),
        },
        Err(e) => format!("err {e}\n"),
    };
    let _ = w.write_all(reply.as_bytes()).await;
}
