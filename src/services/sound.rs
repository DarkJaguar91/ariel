//! Audio devices and app streams via the PulseAudio protocol, which
//! PipeWire serves through pipewire-pulse.
//!
//! libpulse runs its own event-loop thread. Everything we do with the
//! context happens on a worker thread while holding the mainloop lock, and
//! libpulse's callbacks only send a [`Cmd`] back to that worker. So no state
//! is shared between the two threads.
//!
//! Like the D-Bus services, every change triggers a full re-read (server
//! info, outputs, inputs, app streams), published as one [`Audio`]
//! snapshot. Overlapping refreshes are coalesced: a change during a re-read
//! queues exactly one more.

use iced::futures::channel::mpsc::{self as async_mpsc, Sender, UnboundedSender};
use iced::futures::{SinkExt, StreamExt};
use iced::stream;
use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::subscribe::{Facility, InterestMaskSet};
use pulse::context::{Context, FlagSet, State};
use pulse::mainloop::threaded::Mainloop;
use pulse::volume::{ChannelVolumes, Volume};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

/// An output (sink) or input (source).
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    /// Average across channels, in percent (100 = 0 dB).
    pub volume: u32,
    pub muted: bool,
}

/// One app's playback stream (a sink input).
#[derive(Debug, Clone, PartialEq)]
pub struct AppStream {
    pub index: u32,
    pub app: String,
    /// What it's playing, e.g. a tab or track title; may be empty.
    pub title: String,
    pub volume: u32,
    pub muted: bool,
}

/// Everything at once. Replaces the previous snapshot entirely.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Audio {
    pub outputs: Vec<Device>,
    /// Real inputs only; monitor sources are left out.
    pub inputs: Vec<Device>,
    pub default_output: Option<String>,
    pub default_input: Option<String>,
    pub apps: Vec<AppStream>,
}

impl Audio {
    pub fn output(&self) -> Option<&Device> {
        let name = self.default_output.as_deref()?;
        self.outputs.iter().find(|d| d.name == name)
    }

    pub fn input(&self) -> Option<&Device> {
        let name = self.default_input.as_deref()?;
        self.inputs.iter().find(|d| d.name == name)
    }

    /// The part of an output's description that tells it from the others:
    /// "Speaker" when they're "Audio Coprocessor Speaker" and "Audio
    /// Coprocessor Headphones".
    pub fn short_name<'a>(&self, device: &'a Device) -> &'a str {
        let full = device.description.as_str();
        let others = self.outputs.iter().filter(|d| d.name != device.name);
        let shared = others.map(|d| shared_words(full, &d.description)).max().unwrap_or(0);
        &full[shared..]
    }
}

/// Bytes of `a` taken by the words both start with, always leaving one.
fn shared_words(a: &str, b: &str) -> usize {
    let mut end = 0;
    for (x, y) in a.split_inclusive(' ').zip(b.split_inclusive(' ')) {
        if x != y || end + x.len() >= a.len() {
            break;
        }
        end += x.len();
    }
    end
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Output,
    Input,
}

/// What a volume or mute change applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Whichever output is the default when the command runs.
    DefaultOutput,
    Device(Kind, String),
    App(u32),
}

/// Pieces of a refresh, sent back by libpulse callbacks.
enum Part {
    Server {
        output: Option<String>,
        input: Option<String>,
    },
    Output(Device, ChannelVolumes),
    Input(Device, ChannelVolumes),
    App(AppStream, ChannelVolumes),
    /// One of the three lists finished.
    ListDone,
}

/// Commands to the worker, from the UI and from libpulse callbacks.
enum Cmd {
    StateChanged,
    Refresh,
    Part(u64, Part),
    AdjustVolume { delta: i32, max: u32 },
    SetVolume(Target, u32),
    ToggleMute(Target),
    SetDefault(Kind, String),
}

/// The running worker's command channel; `None` while disconnected.
static CONTROL: Mutex<Option<mpsc::Sender<Cmd>>> = Mutex::new(None);

fn control(cmd: Cmd) {
    if let Some(tx) = CONTROL.lock().unwrap().as_ref() {
        let _ = tx.send(cmd);
    }
}

/// Change the default output's volume by `delta` percent, capped at `max`.
pub fn adjust_volume(delta: i32, max: u32) {
    control(Cmd::AdjustVolume { delta, max });
}

pub fn set_volume(target: Target, percent: u32) {
    control(Cmd::SetVolume(target, percent));
}

pub fn toggle_mute(target: Target) {
    control(Cmd::ToggleMute(target));
}

/// Make `name` the default output or input. PipeWire moves streams that
/// follow the default along with it.
pub fn set_default(kind: Kind, name: String) {
    control(Cmd::SetDefault(kind, name));
}

/// `None` means no sound server.
pub fn events() -> impl iced::futures::Stream<Item = Option<Audio>> {
    stream::channel(4, |mut out: Sender<Option<Audio>>| async move {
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

fn worker(events: UnboundedSender<Option<Audio>>) {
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
fn session(
    tx: &mpsc::Sender<Cmd>,
    rx: &mpsc::Receiver<Cmd>,
    events: &UnboundedSender<Option<Audio>>,
) -> Result<(), String> {
    let mut mainloop = Mainloop::new().ok_or("can't create mainloop")?;
    let mut ctx = Context::new(&mainloop, "ariel").ok_or("can't create context")?;
    let notify = tx.clone();
    ctx.set_state_callback(Some(Box::new(move || {
        let _ = notify.send(Cmd::StateChanged);
    })));
    ctx.connect(None, FlagSet::NOFAIL, None).map_err(|e| format!("{e}"))?;
    mainloop.start().map_err(|e| format!("{e}"))?;

    let mut worker = Worker::default();
    let mut result = Ok(());
    for cmd in rx.iter() {
        mainloop.lock();
        let step = worker.handle(cmd, &mut ctx, tx, events);
        mainloop.unlock();
        match step {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }

    mainloop.lock();
    ctx.set_state_callback(None);
    ctx.set_subscribe_callback(None);
    ctx.disconnect();
    mainloop.unlock();
    mainloop.stop();
    result
}

/// A refresh being assembled from callback parts.
#[derive(Default)]
struct Pending {
    audio: Audio,
    volumes: Volumes,
    /// Server info plus three lists.
    parts_left: u8,
}

/// Channel volumes, needed to change a volume without losing balance.
#[derive(Default)]
struct Volumes {
    outputs: HashMap<String, ChannelVolumes>,
    inputs: HashMap<String, ChannelVolumes>,
    apps: HashMap<u32, ChannelVolumes>,
}

#[derive(Default)]
struct Worker {
    /// Latest state, including volume changes we've asked for but the
    /// server hasn't reported back yet (so held keys build on each other).
    current: Audio,
    /// What the UI was last sent. Compared against instead of `current`:
    /// after an optimistic update `current` already matches the server's
    /// report, and the UI would never hear about the change.
    published: Audio,
    volumes: Volumes,
    /// Bumped per refresh; parts from older refreshes are dropped.
    generation: u64,
    pending: Option<Pending>,
    /// A change arrived during a refresh; run another when it finishes.
    again: bool,
}

impl Worker {
    /// Handle one command with the mainloop locked. `Ok(false)` means the UI
    /// is gone.
    fn handle(
        &mut self,
        cmd: Cmd,
        ctx: &mut Context,
        tx: &mpsc::Sender<Cmd>,
        events: &UnboundedSender<Option<Audio>>,
    ) -> Result<bool, String> {
        match cmd {
            Cmd::StateChanged => match ctx.get_state() {
                State::Ready => {
                    let notify = tx.clone();
                    ctx.set_subscribe_callback(Some(Box::new(move |facility, _, _| {
                        if matches!(
                            facility,
                            Some(Facility::Sink | Facility::Source | Facility::SinkInput | Facility::Server)
                        ) {
                            let _ = notify.send(Cmd::Refresh);
                        }
                    })));
                    let mask = InterestMaskSet::SINK
                        | InterestMaskSet::SOURCE
                        | InterestMaskSet::SINK_INPUT
                        | InterestMaskSet::SERVER;
                    ctx.subscribe(mask, |_| {});
                    self.refresh(ctx, tx);
                }
                State::Failed | State::Terminated => return Err(format!("disconnected: {}", ctx.errno())),
                _ => {}
            },
            Cmd::Refresh if self.pending.is_some() => self.again = true,
            Cmd::Refresh => self.refresh(ctx, tx),
            Cmd::Part(generation, part) => return Ok(self.part(generation, part, ctx, tx, events)),
            Cmd::AdjustVolume { delta, max } => {
                if let Some(out) = self.current.output() {
                    let target = stepped(out.volume, delta, max);
                    if target != out.volume {
                        self.set_volume(ctx, Target::DefaultOutput, target);
                    }
                }
            }
            Cmd::SetVolume(target, percent) => self.set_volume(ctx, target, percent),
            Cmd::ToggleMute(target) => match self.resolve(target) {
                Target::Device(Kind::Output, name) => {
                    if let Some(d) = self.current.outputs.iter().find(|d| d.name == name) {
                        ctx.introspect().set_sink_mute_by_name(&name, !d.muted, None);
                    }
                }
                Target::Device(Kind::Input, name) => {
                    if let Some(d) = self.current.inputs.iter().find(|d| d.name == name) {
                        ctx.introspect().set_source_mute_by_name(&name, !d.muted, None);
                    }
                }
                Target::App(index) => {
                    if let Some(a) = self.current.apps.iter().find(|a| a.index == index) {
                        ctx.introspect().set_sink_input_mute(index, !a.muted, None);
                    }
                }
                Target::DefaultOutput => {}
            },
            Cmd::SetDefault(Kind::Output, name) => {
                ctx.set_default_sink(&name, |_| {});
            }
            Cmd::SetDefault(Kind::Input, name) => {
                ctx.set_default_source(&name, |_| {});
            }
        }
        Ok(true)
    }

    /// Add one callback part to the pending refresh; publish it when
    /// complete. `false` means the UI is gone.
    fn part(
        &mut self,
        generation: u64,
        part: Part,
        ctx: &mut Context,
        tx: &mpsc::Sender<Cmd>,
        events: &UnboundedSender<Option<Audio>>,
    ) -> bool {
        if generation != self.generation {
            return true;
        }
        let Some(p) = &mut self.pending else { return true };
        match part {
            Part::Server { output, input } => {
                p.audio.default_output = output;
                p.audio.default_input = input;
                p.parts_left -= 1;
            }
            Part::Output(d, v) => {
                p.volumes.outputs.insert(d.name.clone(), v);
                p.audio.outputs.push(d);
            }
            Part::Input(d, v) => {
                p.volumes.inputs.insert(d.name.clone(), v);
                p.audio.inputs.push(d);
            }
            Part::App(a, v) => {
                p.volumes.apps.insert(a.index, v);
                p.audio.apps.push(a);
            }
            Part::ListDone => p.parts_left -= 1,
        }
        if p.parts_left > 0 {
            return true;
        }
        let p = self.pending.take().expect("checked above");
        self.volumes = p.volumes;
        self.current = p.audio;
        if self.current != self.published {
            self.published = self.current.clone();
            if events.unbounded_send(Some(self.published.clone())).is_err() {
                return false;
            }
        }
        if std::mem::take(&mut self.again) {
            self.refresh(ctx, tx);
        }
        true
    }

    fn resolve(&self, target: Target) -> Target {
        match target {
            Target::DefaultOutput => match &self.current.default_output {
                Some(name) => Target::Device(Kind::Output, name.clone()),
                None => Target::DefaultOutput,
            },
            t => t,
        }
    }

    fn set_volume(&mut self, ctx: &mut Context, target: Target, percent: u32) {
        let v = from_percent(percent);
        // Our copies are updated too, so quick successive changes (scroll,
        // drag, held volume key) build on each other before the server
        // reports back.
        match self.resolve(target) {
            Target::Device(Kind::Output, name) => {
                if let Some(cv) = self.volumes.outputs.get_mut(&name)
                    && cv.scale(v).is_some()
                {
                    ctx.introspect().set_sink_volume_by_name(&name, cv, None);
                }
                if let Some(d) = self.current.outputs.iter_mut().find(|d| d.name == name) {
                    d.volume = percent;
                }
            }
            Target::Device(Kind::Input, name) => {
                if let Some(cv) = self.volumes.inputs.get_mut(&name)
                    && cv.scale(v).is_some()
                {
                    ctx.introspect().set_source_volume_by_name(&name, cv, None);
                }
            }
            Target::App(index) => {
                if let Some(cv) = self.volumes.apps.get_mut(&index)
                    && cv.scale(v).is_some()
                {
                    ctx.introspect().set_sink_input_volume(index, cv, None);
                }
            }
            Target::DefaultOutput => {}
        }
    }

    fn refresh(&mut self, ctx: &mut Context, tx: &mpsc::Sender<Cmd>) {
        self.generation += 1;
        let generation = self.generation;
        self.pending = Some(Pending {
            parts_left: 4,
            ..Pending::default()
        });
        let sender = |tx: &mpsc::Sender<Cmd>| {
            let tx = tx.clone();
            move |part| {
                let _ = tx.send(Cmd::Part(generation, part));
            }
        };
        let introspect = ctx.introspect();

        let s = sender(tx);
        introspect.get_server_info(move |info| {
            s(Part::Server {
                output: info.default_sink_name.as_ref().map(|n| n.to_string()),
                input: info.default_source_name.as_ref().map(|n| n.to_string()),
            });
        });

        let s = sender(tx);
        introspect.get_sink_info_list(move |item| match item {
            ListResult::Item(i) => s(Part::Output(
                device(i.name.as_deref(), i.description.as_deref(), &i.volume, i.mute),
                i.volume,
            )),
            ListResult::End | ListResult::Error => s(Part::ListDone),
        });

        let s = sender(tx);
        introspect.get_source_info_list(move |item| match item {
            ListResult::Item(i) if i.monitor_of_sink.is_none() => s(Part::Input(
                device(i.name.as_deref(), i.description.as_deref(), &i.volume, i.mute),
                i.volume,
            )),
            ListResult::Item(_) => {}
            ListResult::End | ListResult::Error => s(Part::ListDone),
        });

        let s = sender(tx);
        introspect.get_sink_input_info_list(move |item| match item {
            ListResult::Item(i) if i.has_volume && i.volume_writable => {
                let prop = |k: &str| i.proplist.get_str(k).unwrap_or_default();
                let app = [prop("application.name"), prop("application.process.binary")]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown app".into());
                let title = prop("media.name");
                s(Part::App(
                    AppStream {
                        index: i.index,
                        title: if title == app { String::new() } else { title },
                        app,
                        volume: percent(i.volume.avg()),
                        muted: i.mute,
                    },
                    i.volume,
                ));
            }
            ListResult::Item(_) => {}
            ListResult::End | ListResult::Error => s(Part::ListDone),
        });
    }
}

fn device(name: Option<&str>, description: Option<&str>, volume: &ChannelVolumes, muted: bool) -> Device {
    Device {
        name: name.unwrap_or_default().to_owned(),
        description: description.unwrap_or_default().to_owned(),
        volume: percent(volume.avg()),
        muted,
    }
}

fn percent(v: Volume) -> u32 {
    ((v.0 as f64 / Volume::NORMAL.0 as f64) * 100.0).round() as u32
}

fn from_percent(p: u32) -> Volume {
    Volume(((p as f64 / 100.0) * Volume::NORMAL.0 as f64).round() as u32)
}

/// `volume` moved by `delta`. Going up stops at `max`, but a volume already
/// above it (another app set 150%) is left alone rather than pulled down.
fn stepped(volume: u32, delta: i32, max: u32) -> u32 {
    let moved = volume.saturating_add_signed(delta);
    if delta > 0 { moved.min(max).max(volume) } else { moved }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_respect_max() {
        assert_eq!(stepped(50, 5, 100), 55);
        assert_eq!(stepped(98, 5, 100), 100);
        assert_eq!(stepped(100, 5, 100), 100);
        // Above the cap: up does nothing, down still works.
        assert_eq!(stepped(150, 5, 100), 150);
        assert_eq!(stepped(150, -5, 100), 145);
        assert_eq!(stepped(3, -5, 100), 0);
    }

    #[test]
    fn short_names_drop_what_outputs_share() {
        let device = |d: &str| Device {
            name: d.to_lowercase(),
            description: d.to_owned(),
            volume: 50,
            muted: false,
        };
        let audio = Audio {
            outputs: [
                "Easy Effects Sink",
                "Audio Coprocessor Speaker",
                "Audio Coprocessor Headphones",
            ]
            .map(device)
            .to_vec(),
            inputs: Vec::new(),
            default_output: None,
            default_input: None,
            apps: Vec::new(),
        };
        let names: Vec<_> = audio.outputs.iter().map(|d| audio.short_name(d)).collect();
        assert_eq!(names, ["Easy Effects Sink", "Speaker", "Headphones"]);
        // One's whole name starts the other's, and two alike.
        assert_eq!(shared_words("USB Audio", "USB Audio Pro"), 4);
        assert_eq!(shared_words("USB Audio", "USB Audio"), 4);
        assert_eq!(shared_words("", "USB"), 0);
    }

    #[test]
    fn percent_round_trips() {
        for p in [0, 1, 5, 37, 100, 150] {
            assert_eq!(percent(from_percent(p)), p);
        }
        assert_eq!(percent(Volume::NORMAL), 100);
    }

    #[test]
    fn finds_defaults() {
        let dev = |name: &str| Device {
            name: name.into(),
            description: name.into(),
            volume: 50,
            muted: false,
        };
        let audio = Audio {
            outputs: vec![dev("a"), dev("b")],
            inputs: vec![dev("mic")],
            default_output: Some("b".into()),
            default_input: Some("gone".into()),
            apps: vec![],
        };
        assert_eq!(audio.output().map(|d| d.name.as_str()), Some("b"));
        assert!(audio.input().is_none());
    }
}
