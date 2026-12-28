//! Default output (sink) volume via the PulseAudio protocol, which
//! PipeWire serves through pipewire-pulse.
//!
//! libpulse runs its own event-loop thread. Everything we do with the
//! context happens on a worker thread while holding the mainloop lock, and
//! libpulse's callbacks only send a [`Cmd`] back to that worker. So no state
//! is shared between the two threads.

use iced::futures::channel::mpsc::{self as async_mpsc, Sender, UnboundedSender};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::subscribe::{Facility, InterestMaskSet};
use pulse::context::{Context, FlagSet, State};
use pulse::mainloop::threaded::Mainloop;
use pulse::volume::{ChannelVolumes, Volume};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Sink {
    /// Average across channels, in percent (100 = 0 dB).
    pub volume: u32,
    pub muted: bool,
    pub description: String,
}

/// Commands to the worker, from the UI and from libpulse callbacks.
enum Cmd {
    StateChanged,
    Refresh,
    DefaultSink(Option<String>),
    SinkInfo { name: String, volume: ChannelVolumes, sink: Sink },
    AdjustVolume { delta: i32, max: u32 },
    ToggleMute,
}

/// The running worker's command channel; `None` while disconnected.
static CONTROL: Mutex<Option<mpsc::Sender<Cmd>>> = Mutex::new(None);

fn control(cmd: Cmd) {
    if let Some(tx) = CONTROL.lock().unwrap().as_ref() {
        let _ = tx.send(cmd);
    }
}

/// Change the default sink's volume by `delta` percent, capped at `max`.
pub fn adjust_volume(delta: i32, max: u32) {
    control(Cmd::AdjustVolume { delta, max });
}

pub fn toggle_mute() {
    control(Cmd::ToggleMute);
}

/// `None` means no sound server, or no default sink.
pub fn events() -> impl Stream<Item = Option<Sink>> {
    stream::channel(4, |mut out: Sender<Option<Sink>>| async move {
        let (tx, mut rx) = async_mpsc::unbounded();
        std::thread::Builder::new()
            .name("ariel-pulse".into())
            .spawn(move || worker(tx))
            .expect("spawn pulse thread");
        while let Some(event) = rx.next().await {
            if out.send(event).await.is_err() {
                return;
            }
        }
    })
}

fn worker(events: UnboundedSender<Option<Sink>>) {
    loop {
        let (tx, rx) = mpsc::channel();
        *CONTROL.lock().unwrap() = Some(tx.clone());
        if let Err(e) = session(&tx, &rx, &events) {
            eprintln!("ariel: sound: {e}");
        }
        *CONTROL.lock().unwrap() = None;
        if events.unbounded_send(None).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Connect to the server and serve commands until the connection fails
/// (`Err`) or the UI goes away (`Ok`).
fn session(tx: &mpsc::Sender<Cmd>, rx: &mpsc::Receiver<Cmd>, events: &UnboundedSender<Option<Sink>>) -> Result<(), String> {
    let mut mainloop = Mainloop::new().ok_or("can't create mainloop")?;
    let mut ctx = Context::new(&mainloop, "ariel").ok_or("can't create context")?;
    let notify = tx.clone();
    ctx.set_state_callback(Some(Box::new(move || {
        let _ = notify.send(Cmd::StateChanged);
    })));
    ctx.connect(None, FlagSet::NOFAIL, None).map_err(|e| format!("{e}"))?;
    mainloop.start().map_err(|e| format!("{e}"))?;

    let result = serve(&mut mainloop, &mut ctx, tx, rx, events);

    mainloop.lock();
    ctx.set_state_callback(None);
    ctx.set_subscribe_callback(None);
    ctx.disconnect();
    mainloop.unlock();
    mainloop.stop();
    result
}

fn serve(
    mainloop: &mut Mainloop,
    ctx: &mut Context,
    tx: &mpsc::Sender<Cmd>,
    rx: &mpsc::Receiver<Cmd>,
    events: &UnboundedSender<Option<Sink>>,
) -> Result<(), String> {
    // Name and volume of the default sink, needed to change it.
    let mut current: Option<(String, ChannelVolumes, bool)> = None;

    for cmd in rx.iter() {
        mainloop.lock();
        let result = (|| -> Result<bool, String> {
            match cmd {
                Cmd::StateChanged => match ctx.get_state() {
                    State::Ready => {
                        let notify = tx.clone();
                        ctx.set_subscribe_callback(Some(Box::new(move |facility, _, _| {
                            if matches!(facility, Some(Facility::Sink | Facility::Server)) {
                                let _ = notify.send(Cmd::Refresh);
                            }
                        })));
                        ctx.subscribe(InterestMaskSet::SINK | InterestMaskSet::SERVER, |_| {});
                        let _ = tx.send(Cmd::Refresh);
                    }
                    State::Failed | State::Terminated => {
                        return Err(format!("disconnected: {}", ctx.errno()));
                    }
                    _ => {}
                },
                Cmd::Refresh => {
                    let notify = tx.clone();
                    ctx.introspect().get_server_info(move |info| {
                        let name = info.default_sink_name.as_ref().map(|n| n.to_string());
                        let _ = notify.send(Cmd::DefaultSink(name));
                    });
                }
                Cmd::DefaultSink(None) => {
                    current = None;
                    return Ok(events.unbounded_send(None).is_ok());
                }
                Cmd::DefaultSink(Some(name)) => {
                    let notify = tx.clone();
                    ctx.introspect().get_sink_info_by_name(&name, move |item| {
                        if let ListResult::Item(info) = item {
                            let _ = notify.send(Cmd::SinkInfo {
                                name: info.name.as_deref().unwrap_or_default().to_owned(),
                                volume: info.volume,
                                sink: Sink {
                                    volume: percent(info.volume.avg()),
                                    muted: info.mute,
                                    description: info.description.as_deref().unwrap_or_default().to_owned(),
                                },
                            });
                        }
                    });
                }
                Cmd::SinkInfo { name, volume, sink } => {
                    current = Some((name, volume, sink.muted));
                    return Ok(events.unbounded_send(Some(sink)).is_ok());
                }
                Cmd::AdjustVolume { delta, max } => {
                    if let Some((name, volume, _)) = &mut current {
                        let target = (percent(volume.avg()) as i32 + delta).clamp(0, max as i32);
                        if volume.scale(from_percent(target as u32)).is_some() {
                            ctx.introspect().set_sink_volume_by_name(name, volume, None);
                        }
                    }
                }
                Cmd::ToggleMute => {
                    if let Some((name, _, muted)) = &mut current {
                        *muted = !*muted;
                        ctx.introspect().set_sink_mute_by_name(name, *muted, None);
                    }
                }
            }
            Ok(true)
        })();
        mainloop.unlock();
        if !result? {
            return Ok(());
        }
    }
    Ok(())
}

fn percent(v: Volume) -> u32 {
    ((v.0 as f64 / Volume::NORMAL.0 as f64) * 100.0).round() as u32
}

fn from_percent(p: u32) -> Volume {
    Volume(((p as f64 / 100.0) * Volume::NORMAL.0 as f64).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_round_trips() {
        for p in [0, 1, 5, 37, 100, 150] {
            assert_eq!(percent(from_percent(p)), p);
        }
        assert_eq!(percent(Volume::NORMAL), 100);
    }
}
