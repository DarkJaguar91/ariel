//! Listens on [`super::socket_path`] and turns each line into a [`Command`].

use super::{Command, socket_path};
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

pub fn events() -> impl Stream<Item = Command> {
    stream::channel(8, |mut out: Sender<Command>| async move {
        if let Err(e) = serve(&mut out).await {
            eprintln!("ariel: command socket disabled: {e}");
        }
        std::future::pending::<()>().await;
    })
}

async fn serve(out: &mut Sender<Command>) -> Result<(), String> {
    let path = socket_path();
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(format!("{} belongs to another running ariel", path.display()));
    }
    // Left over from a previous run that didn't clean up.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;

    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let (r, mut w) = stream.into_split();
        let mut line = String::new();
        if BufReader::new(r).read_line(&mut line).await.is_err() {
            continue;
        }
        let reply = match line.parse::<Command>() {
            Ok(cmd) => {
                out.send(cmd).await.map_err(|e| e.to_string())?;
                "ok\n".to_owned()
            }
            Err(e) => format!("err {e}\n"),
        };
        let _ = w.write_all(reply.as_bytes()).await;
    }
}
