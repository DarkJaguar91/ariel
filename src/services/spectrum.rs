//! How loud each part of the sound spectrum is right now, for the bar's
//! visualizer. Records what an output plays (its *monitor*, never a
//! microphone) and splits it into bands, about 30 times a second.
//!
//! The latest levels are shared through [`levels`] rather than sent as
//! messages: a message per frame would rebuild every ariel surface.

use iced::futures::Stream;
use iced::stream;
use libpulse_binding as pulse;
use pulse::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pulse::def::BufferAttr;
use pulse::mainloop::standard::Mainloop;
use pulse::sample::{Format, Spec};
use pulse::stream::{FlagSet, PeekResult, State as StreamState, Stream as PulseStream};
use pulse::time::MicroSeconds;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const BANDS: usize = 32;

/// Enough for the 10 kHz we show, and half the work of 44.1 kHz.
const RATE: u32 = 22_050;
/// Samples per analysis (46 ms); a power of two.
const WINDOW: usize = 1024;
/// New samples between analyses.
const HOP: usize = (RATE / 30) as usize;
const LOWEST: f32 = 50.0;
const HIGHEST: f32 = 10_000.0;
/// Decibels below the loudest recent band that count as silence.
const RANGE: f32 = 36.0;
/// Never amplify beyond this, or noise would fill the display.
const QUIETEST_PEAK: f32 = -45.0;
/// How fast the loudness reference falls, in dB per analysis.
const PEAK_FALL: f32 = 0.05;
/// Part of the drop kept each analysis: bars fall gently.
const FALL: f32 = 0.8;
const RETRY: Duration = Duration::from_secs(2);

static LEVELS: Mutex<[f32; BANDS]> = Mutex::new([0.0; BANDS]);

/// Each band's level, low to high notes, 0–1. All 0 while not running.
pub fn levels() -> [f32; BANDS] {
    *LEVELS.lock().unwrap()
}

fn publish(levels: [f32; BANDS]) {
    *LEVELS.lock().unwrap() = levels;
}

/// Listen to the output named `sink` for as long as the stream is alive.
/// It yields nothing; see [`levels`].
// `&String`: `Subscription::run_with` hands us `&D` with `D = String`.
#[allow(clippy::ptr_arg)]
pub fn run(sink: &String) -> impl Stream<Item = ()> + use<> {
    let monitor = format!("{sink}.monitor");
    stream::channel(1, move |_out| async move {
        let stop = StopOnDrop(Arc::new(AtomicBool::new(false)));
        let stopped = stop.0.clone();
        std::thread::Builder::new()
            .name("ariel-spectrum".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    if let Err(e) = listen(&monitor, &stopped) {
                        eprintln!("ariel: visualizer: {e}");
                        std::thread::sleep(RETRY);
                    }
                }
            })
            .expect("spawn spectrum thread");
        // Holds `stop` until the subscription ends.
        std::future::pending::<()>().await;
        drop(stop);
    })
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        publish([0.0; BANDS]);
    }
}

fn listen(monitor: &str, stopped: &AtomicBool) -> Result<(), String> {
    let mut mainloop = Mainloop::new().ok_or("can't create mainloop")?;
    let mut ctx = Context::new(&mainloop, "ariel visualizer").ok_or("can't create context")?;
    ctx.connect(None, ContextFlags::NOFLAGS, None)
        .map_err(|e| format!("{e}"))?;
    // Everything runs on this thread; wakes up often enough to notice a
    // stop while there's no sound.
    let mut step = || -> Result<bool, String> {
        mainloop
            .prepare(Some(MicroSeconds(100_000)))
            .and_then(|_| mainloop.poll())
            .and_then(|_| mainloop.dispatch())
            .map_err(|e| format!("{e}"))?;
        Ok(!stopped.load(Ordering::Relaxed))
    };
    loop {
        match ctx.get_state() {
            ContextState::Ready => break,
            ContextState::Failed | ContextState::Terminated => return Err(format!("{}", ctx.errno())),
            _ if step()? => {}
            _ => return Ok(()),
        }
    }

    let spec = Spec {
        format: Format::FLOAT32NE,
        channels: 1,
        rate: RATE,
    };
    let mut stream = PulseStream::new(&mut ctx, "visualizer", &spec, None).ok_or("can't create stream")?;
    let fragment = (HOP * size_of::<f32>()) as u32;
    let buffer = BufferAttr {
        maxlength: u32::MAX,
        tlength: u32::MAX,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: fragment,
    };
    // Listening mustn't keep an idle device awake.
    let flags = FlagSet::ADJUST_LATENCY | FlagSet::DONT_INHIBIT_AUTO_SUSPEND | FlagSet::DONT_MOVE;
    stream
        .connect_record(Some(monitor), Some(&buffer), flags)
        .map_err(|e| format!("{e}"))?;

    let mut analyser = Analyser::new();
    while step()? {
        match stream.get_state() {
            StreamState::Failed | StreamState::Terminated => return Err(format!("{}", ctx.errno())),
            StreamState::Ready => {}
            _ => continue,
        }
        loop {
            match stream.peek().map_err(|e| format!("{e}"))? {
                PeekResult::Empty => break,
                PeekResult::Hole(_) => {}
                PeekResult::Data(bytes) => {
                    let samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b));
                    if let Some(levels) = analyser.feed(samples)
                        // A stopped one mustn't overwrite the final zeros.
                        && !stopped.load(Ordering::Relaxed)
                    {
                        publish(levels);
                    }
                }
            }
            stream.discard().map_err(|e| format!("{e}"))?;
        }
    }
    Ok(())
}

/// Turns samples into band levels.
struct Analyser {
    /// The last [`WINDOW`] samples.
    recent: Vec<f32>,
    /// Samples since the last analysis.
    fresh: usize,
    shape: Vec<f32>,
    /// FFT bins of each band.
    bands: [(usize, usize); BANDS],
    levels: [f32; BANDS],
    /// Loudest band lately, in dB: what counts as full height, so quiet
    /// music moves as much as loud.
    peak: f32,
}

impl Analyser {
    fn new() -> Self {
        let edge = |i: usize| {
            let hz = LOWEST * (HIGHEST / LOWEST).powf(i as f32 / BANDS as f32);
            (hz * WINDOW as f32 / RATE as f32).round() as usize
        };
        let mut bands = [(0, 0); BANDS];
        let mut next = edge(0).max(1);
        for (i, band) in bands.iter_mut().enumerate() {
            // At least one bin each, and none shared: the lowest bands
            // are narrower than a bin.
            let end = edge(i + 1).max(next + 1);
            *band = (next, end);
            next = end;
        }
        Self {
            recent: vec![0.0; WINDOW],
            fresh: 0,
            // Hann window: fades the edges so they don't add noise.
            shape: (0..WINDOW)
                .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / WINDOW as f32).cos())
                .collect(),
            bands,
            levels: [0.0; BANDS],
            peak: QUIETEST_PEAK,
        }
    }

    /// Add samples; new levels if there were enough for an analysis.
    fn feed(&mut self, samples: impl Iterator<Item = f32>) -> Option<[f32; BANDS]> {
        let before = self.recent.len();
        self.recent.extend(samples);
        self.fresh += self.recent.len() - before;
        self.recent.drain(..self.recent.len() - WINDOW);
        if self.fresh < HOP {
            return None;
        }
        self.fresh = 0;
        self.analyse();
        Some(self.levels)
    }

    fn analyse(&mut self) {
        let mut re: Vec<f32> = self.recent.iter().zip(&self.shape).map(|(s, w)| s * w).collect();
        let mut im = vec![0.0; WINDOW];
        fft(&mut re, &mut im);
        let mut decibels = [0.0; BANDS];
        for (i, (db, &(start, end))) in decibels.iter_mut().zip(&self.bands).enumerate() {
            let loudest = (start..end)
                .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt())
                .fold(0.0, f32::max);
            // 1.0 is a full-scale tone. High notes are naturally quieter:
            // lift them, or the right side would never move.
            let lift = 18.0 * i as f32 / BANDS as f32;
            *db = 20.0 * (loudest * 4.0 / WINDOW as f32).max(1e-6).log10() + lift;
        }
        let loudest = decibels.iter().copied().fold(f32::MIN, f32::max);
        self.peak = (self.peak - PEAK_FALL).max(loudest).max(QUIETEST_PEAK);
        for (level, db) in self.levels.iter_mut().zip(decibels) {
            let now = ((db - self.peak) / RANGE + 1.0).clamp(0.0, 1.0);
            *level = if now > *level { now } else { now + (*level - now) * FALL };
            if *level < 0.005 {
                *level = 0.0;
            }
        }
    }
}

/// In-place radix-2 FFT; the length is a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        for k in 0..half {
            let (sin, cos) = (-2.0 * PI * k as f32 / len as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                re[a] += x;
                im[a] += y;
            }
        }
        len *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, loudness: f32) -> impl Iterator<Item = f32> {
        (0..WINDOW * 2).map(move |i| loudness * (2.0 * PI * hz * i as f32 / RATE as f32).sin())
    }

    fn loudest(levels: &[f32; BANDS]) -> usize {
        (0..BANDS).max_by(|a, b| levels[*a].total_cmp(&levels[*b])).unwrap()
    }

    #[test]
    fn bands_cover_the_spectrum() {
        let bands = Analyser::new().bands;
        assert!(bands.iter().all(|(a, b)| a < b));
        assert!(bands.windows(2).all(|w| w[0].1 == w[1].0));
        assert!(bands[BANDS - 1].1 <= WINDOW / 2);
    }

    #[test]
    fn tones_light_their_band() {
        for hz in [120.0, 1000.0, 6000.0] {
            let mut a = Analyser::new();
            let levels = a.feed(tone(hz, 0.5)).unwrap();
            let bin = (hz * WINDOW as f32 / RATE as f32).round() as usize;
            let (start, end) = a.bands[loudest(&levels)];
            assert!((start..end).contains(&bin), "{hz} Hz lit {start}..{end}");
            assert!(levels.iter().any(|l| *l > 0.95));
            // A tone, not noise: most of the display stays low.
            assert!(levels.iter().filter(|l| **l > 0.5).count() <= 6);
        }
    }

    #[test]
    fn silence_and_falling() {
        let mut a = Analyser::new();
        assert_eq!(a.feed(std::iter::repeat_n(0.0, WINDOW)).unwrap(), [0.0; BANDS]);
        let loud = a.feed(tone(1000.0, 0.5)).unwrap();
        let i = loudest(&loud);
        let after = a.feed(std::iter::repeat_n(0.0, WINDOW)).unwrap();
        assert!(after[i] < loud[i] && after[i] > 0.0);
        for _ in 0..60 {
            a.feed(std::iter::repeat_n(0.0, HOP));
        }
        assert_eq!(a.levels, [0.0; BANDS]);
    }

    #[test]
    fn small_pieces_add_up() {
        let mut a = Analyser::new();
        assert!(a.feed(std::iter::repeat_n(0.1, HOP - 1)).is_none());
        assert!(a.feed(std::iter::once(0.1)).is_some());
    }
}
