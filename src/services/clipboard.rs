//! Watches the clipboard and sets it, through `ext-data-control-v1` on a
//! Wayland connection of our own (as in `idle.rs`).
//!
//! ariel serves what it puts on the clipboard itself rather than through
//! wl-copy, which writes it to a temporary file: nothing copied should
//! reach the disk.

use super::thumbnail;
use iced::futures::channel::mpsc::{Sender, UnboundedSender, unbounded};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use std::io::{PipeReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1 as Device},
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1 as Manager},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1 as Offer},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1 as Source},
};

/// Bigger copies are left out of the history.
const MAX_TEXT: usize = 1 << 20;
pub const MAX_IMAGE: usize = 16 << 20;
/// How long the copying app may take to hand its data over.
const READ_TIMEOUT: Duration = Duration::from_secs(3);

/// Password managers add this type to what they copy.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Added to what we offer, to recognise it. Reading our own offer back
/// would deadlock: the thread that reads is the one that serves it.
const OURS: &str = "application/x-ariel-clipboard";

const URI_LIST: &str = "text/uri-list";
const GNOME_FILES: &str = "x-special/gnome-copied-files";
/// Text types, best first.
const TEXT: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain;charset=UTF-8",
    "UTF8_STRING",
    "text/plain",
];
/// Older names some X11 apps ask for.
const TEXT_ALIASES: &[&str] = &["STRING", "TEXT"];
const IMAGES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/bmp", "image/tiff"];

/// Cheap to clone: the data is shared.
#[derive(Clone, PartialEq)]
pub enum Content {
    Text(Arc<str>),
    /// Copied files, as a `text/uri-list`.
    Files(Arc<str>),
    Image {
        mime: &'static str,
        data: Arc<[u8]>,
        size: (u32, u32),
    },
}

/// Never prints what was copied: messages can end up in a log.
impl std::fmt::Debug for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            Self::Text(_) => "Text",
            Self::Files(_) => "Files",
            Self::Image { .. } => "Image",
        };
        write!(f, "{kind}({} bytes)", self.len())
    }
}

impl Content {
    /// Bytes of data held.
    pub fn len(&self) -> usize {
        match self {
            Self::Text(s) | Self::Files(s) => s.len(),
            Self::Image { data, .. } => data.len(),
        }
    }

    /// Types to offer, with our own marker last.
    fn mimes(&self) -> Vec<&'static str> {
        let mut mimes = match self {
            Self::Text(_) => [TEXT, TEXT_ALIASES].concat(),
            Self::Files(_) => [&[URI_LIST, GNOME_FILES], TEXT, TEXT_ALIASES].concat(),
            Self::Image { mime, .. } => vec![*mime],
        };
        mimes.push(OURS);
        mimes
    }

    /// What an app that asks for `mime` gets.
    fn bytes(&self, mime: &str) -> Vec<u8> {
        match self {
            _ if mime == OURS => Vec::new(),
            Self::Text(s) => s.as_bytes().to_vec(),
            Self::Image { data, .. } => data.to_vec(),
            Self::Files(list) if mime == URI_LIST => list.as_bytes().to_vec(),
            Self::Files(list) => {
                let uris: Vec<&str> = uris(list).collect();
                if mime == GNOME_FILES {
                    format!("copy\n{}", uris.join("\n")).into_bytes()
                } else {
                    uris.join("\n").into_bytes()
                }
            }
        }
    }
}

/// The entries of a `text/uri-list` (`#` lines are comments).
pub fn uris(list: &str) -> impl Iterator<Item = &str> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Connection to set the clipboard with, while the watcher runs.
struct Handle {
    conn: Connection,
    manager: Manager,
    device: Device,
    queue: QueueHandle<State>,
}

static HANDLE: Mutex<Option<Handle>> = Mutex::new(None);

/// Put `content` on the clipboard. ariel keeps serving it until something
/// else is copied.
pub fn copy(content: Content) -> Result<(), String> {
    let handle = HANDLE.lock().unwrap();
    let h = handle.as_ref().ok_or("the clipboard isn't available")?;
    let mimes = content.mimes();
    let source = h.manager.create_data_source(&h.queue, content);
    for mime in mimes {
        source.offer(mime.to_owned());
    }
    h.device.set_selection(Some(&source));
    h.conn.flush().map_err(|e| e.to_string())
}

/// Everything copied from now on, and what's on the clipboard already.
pub fn events() -> impl Stream<Item = Content> {
    stream::channel(8, |mut out: Sender<Content>| async move {
        let (tx, mut rx) = unbounded();
        std::thread::Builder::new()
            .name("ariel-clipboard".into())
            .spawn(move || {
                if let Err(e) = watch(tx) {
                    eprintln!("ariel: clipboard history disabled: {e}");
                }
            })
            .expect("spawn clipboard thread");
        while let Some(content) = rx.next().await {
            if out.send(content).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}

struct State {
    tx: UnboundedSender<Content>,
    conn: Connection,
}

fn watch(tx: UnboundedSender<Content>) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("wl_seat: {e}"))?;
    let manager: Manager = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("ext_data_control_manager_v1: {e}"))?;
    let device = manager.get_data_device(&seat, &qh, ());
    *HANDLE.lock().unwrap() = Some(Handle {
        conn: conn.clone(),
        manager,
        device,
        queue: qh,
    });
    let mut state = State { tx, conn };
    loop {
        queue.blocking_dispatch(&mut state).map_err(|e| e.to_string())?;
        // The subscription went away (turned off, or the shell is quitting).
        if state.tx.is_closed() {
            return Ok(());
        }
    }
}

/// Fetch what the user just copied, unless it's secret, ours, too big or
/// of no type we keep.
fn read(offer: &Offer, conn: &Connection) -> Option<Content> {
    let mimes = offer.data::<Mutex<Vec<String>>>()?.lock().unwrap().clone();
    let wanted = choose(&mimes)?;
    let limit = if wanted.starts_with("image/") {
        MAX_IMAGE
    } else {
        MAX_TEXT
    };

    let (reader, writer) = std::io::pipe().ok()?;
    offer.receive(wanted.to_owned(), writer.as_fd());
    conn.flush().ok()?;
    // Ours must close, or the pipe never ends.
    drop(writer);
    let data = read_pipe(reader, limit, READ_TIMEOUT)?;

    if wanted.starts_with("image/") {
        let size = thumbnail::size_of_bytes(&data)?;
        return Some(Content::Image {
            mime: wanted,
            data: data.into(),
            size,
        });
    }
    let text = String::from_utf8(data).ok()?;
    if text.trim().is_empty() {
        return None;
    }
    if wanted == URI_LIST {
        uris(&text).next()?;
        return Some(Content::Files(text.into()));
    }
    Some(Content::Text(text.into()))
}

/// Which type to keep. Files come with a text version, so they go first;
/// text before images, since copied spreadsheet cells and the like also
/// offer a picture of themselves.
fn choose(mimes: &[String]) -> Option<&'static str> {
    let has = |m: &str| mimes.iter().any(|x| x == m);
    if has(SECRET) || has(OURS) {
        return None;
    }
    [&[URI_LIST], TEXT, IMAGES].concat().into_iter().find(|m| has(m))
}

/// Everything from the pipe, or `None` on an error, a stall or too much.
fn read_pipe(mut pipe: PipeReader, limit: usize, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut data = Vec::new();
    let mut chunk = vec![0; 64 << 10];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let mut fd = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd that outlives the call.
        let ready = unsafe { libc::poll(&mut fd, 1, left.as_millis() as libc::c_int) };
        if ready <= 0 {
            return None;
        }
        match pipe.read(&mut chunk).ok()? {
            0 => return Some(data),
            n if data.len() + n > limit => return None,
            n => data.extend_from_slice(&chunk[..n]),
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<Manager, ()> for State {
    fn event(
        _: &mut Self,
        _: &Manager,
        _: ext_data_control_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<Device, ()> for State {
    fn event(
        state: &mut Self,
        _: &Device,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id: Some(offer) } => {
                if !state.tx.is_closed()
                    && let Some(content) = read(&offer, &state.conn)
                {
                    let _ = state.tx.unbounded_send(content);
                }
                offer.destroy();
            }
            // Selected (middle-click) text isn't history.
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(State, Device, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (Offer, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<Offer, Mutex<Vec<String>>> for State {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: ext_data_control_offer_v1::Event,
        mimes: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            mimes.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<Source, Content> for State {
    fn event(
        _: &mut Self,
        source: &Source,
        event: ext_data_control_source_v1::Event,
        content: &Content,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                let bytes = content.bytes(&mime_type);
                // The app may read slowly, or never: not on this thread.
                let _ = std::thread::Builder::new()
                    .name("ariel-paste".into())
                    .spawn(move || std::fs::File::from(fd).write_all(&bytes));
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(mimes: &[&str]) -> Option<&'static str> {
        choose(&mimes.iter().map(|m| m.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn chooses_a_type() {
        assert_eq!(pick(&["text/html", "text/plain", "UTF8_STRING"]), Some("UTF8_STRING"));
        assert_eq!(pick(&["image/png", "text/plain"]), Some("text/plain"));
        assert_eq!(pick(&["text/html", "image/png"]), Some("image/png"));
        assert_eq!(pick(&["text/plain", "text/uri-list"]), Some("text/uri-list"));
        assert_eq!(pick(&["text/plain", SECRET]), None);
        assert_eq!(pick(&["text/plain", OURS]), None);
        assert_eq!(pick(&["application/x-thing"]), None);
    }

    #[test]
    fn serves_files_in_each_form() {
        let c = Content::Files("# from an app\r\nfile:///a%20b\r\nfile:///c\r\n".into());
        assert_eq!(c.bytes(GNOME_FILES), b"copy\nfile:///a%20b\nfile:///c");
        assert_eq!(c.bytes("text/plain"), b"file:///a%20b\nfile:///c");
        assert!(c.mimes().contains(&OURS));
    }

    #[test]
    fn debug_hides_content() {
        assert_eq!(format!("{:?}", Content::Text("hunter2".into())), "Text(7 bytes)");
    }

    #[test]
    fn pipes() {
        let send = |bytes: &'static [u8]| {
            let (r, mut w) = std::io::pipe().unwrap();
            w.write_all(bytes).unwrap();
            (r, w)
        };
        let short = Duration::from_millis(30);
        let (r, w) = send(b"hello");
        drop(w);
        assert_eq!(read_pipe(r, 5, short).as_deref(), Some(&b"hello"[..]));
        let (r, w) = send(b"hello");
        drop(w);
        assert_eq!(read_pipe(r, 4, short), None);
        // Never closed: gives up.
        let (r, _w) = send(b"hello");
        assert_eq!(read_pipe(r, 5, short), None);
    }
}
