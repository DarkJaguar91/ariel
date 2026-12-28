//! Screen recording with wf-recorder: the focused output, the focused
//! window's area (from umbriel; fixed once started), or an area picked
//! with slurp. `ariel msg record …` again (or a click on the bar's
//! `recording` widget) stops it: SIGINT, so wf-recorder finishes the file.
//! If ariel goes away, wf-recorder gets SIGINT too.

use super::{Mode, cache_dir};
use crate::app;
use crate::config::{Config, timestamped_path};
use crate::osd;
use crate::services::umbriel;
use iced::Task;
use serde::Deserialize;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

const VIDEO_ICON: &str = "\u{f0567}";
const ERROR_ICON: &str = "\u{f0026}";

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// Waiting for slurp or umbriel to say what to record.
    Picking,
    Recording {
        pid: u32,
        file: PathBuf,
        since: Instant,
    },
    /// SIGINT sent; wf-recorder is finishing the file.
    Stopping {
        pid: u32,
        file: PathBuf,
    },
}

/// What wf-recorder records.
#[derive(Debug, Clone)]
pub enum Target {
    Output(String),
    /// `x,y WxH` in layout coordinates.
    Area(String),
}

#[derive(Default)]
pub struct Recorder {
    state: State,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// The area to record; `None` when the pick was cancelled.
    Picked(Result<Option<Target>, String>),
    /// wf-recorder exited.
    Exited { pid: u32, result: Result<(), String> },
}

#[derive(Deserialize)]
struct Window {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Recorder {
    /// When the running recording started.
    pub fn since(&self) -> Option<Instant> {
        match self.state {
            State::Recording { since, .. } => Some(since),
            _ => None,
        }
    }

    /// Start recording `mode` (the screen if none), or stop the recording
    /// that's running.
    pub fn toggle(&mut self, mode: Option<Mode>, cfg: &Config, output: Option<&str>) -> Task<app::Message> {
        match self.state {
            State::Recording { pid, .. } => return self.stop(pid),
            State::Picking | State::Stopping { .. } => return Task::none(),
            State::Idle => {}
        }
        let picked = |r: Result<Option<Target>, String>| app::Message::Recorder(Message::Picked(r));
        match mode.unwrap_or(Mode::Screen) {
            Mode::Screen => match output {
                Some(output) => self.start(Target::Output(output.to_owned()), cfg),
                None => failed("record: no focused output"),
            },
            Mode::Window => {
                self.state = State::Picking;
                Task::perform(focused_window(), picked)
            }
            Mode::Region => {
                self.state = State::Picking;
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(slurp)
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    picked,
                )
            }
        }
    }

    pub fn update(&mut self, message: Message, cfg: &Config) -> Task<app::Message> {
        match message {
            Message::Picked(Ok(Some(target))) if matches!(self.state, State::Picking) => self.start(target, cfg),
            Message::Picked(Ok(_)) => {
                if matches!(self.state, State::Picking) {
                    self.state = State::Idle;
                }
                Task::none()
            }
            Message::Picked(Err(e)) => {
                self.state = State::Idle;
                failed(&format!("record: {e}"))
            }
            Message::Exited { pid, result } => match std::mem::take(&mut self.state) {
                State::Stopping { pid: p, file } if p == pid => {
                    let saved = std::fs::metadata(&file).is_ok_and(|m| m.len() > 0);
                    if saved {
                        notice(VIDEO_ICON, "Recording saved")
                    } else {
                        failed(&format!(
                            "record: nothing written to {} ({result:?}); see {}",
                            file.display(),
                            log_path().display()
                        ))
                    }
                }
                // Ended by itself: it never got going, or the output went away.
                State::Recording { pid: p, file, .. } if p == pid => {
                    let saved = std::fs::metadata(&file).is_ok_and(|m| m.len() > 0);
                    eprintln!(
                        "ariel: record: wf-recorder stopped by itself ({result:?}); see {}",
                        log_path().display()
                    );
                    if saved {
                        notice(VIDEO_ICON, "Recording stopped")
                    } else {
                        let _ = std::fs::remove_file(&file);
                        notice(ERROR_ICON, "Recording failed")
                    }
                }
                other => {
                    self.state = other;
                    Task::none()
                }
            },
        }
    }

    fn start(&mut self, target: Target, cfg: &Config) -> Task<app::Message> {
        let file = timestamped_path(&cfg.recording.path);
        if let Some(parent) = file.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            self.state = State::Idle;
            return failed(&format!("record: {}: {e}", parent.display()));
        }
        let mut cmd = Command::new("wf-recorder");
        cmd.arg("-y").arg("-f").arg(&file);
        match &target {
            Target::Output(name) => cmd.arg("-o").arg(name),
            Target::Area(geometry) => cmd.arg("-g").arg(geometry),
        };
        let r = &cfg.recording;
        if !r.codec.trim().is_empty() {
            cmd.arg("-c").arg(r.codec.trim());
        }
        if r.audio {
            cmd.arg("-a");
        }
        cmd.args(r.options.split_whitespace());
        let log = std::fs::File::create(log_path())
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
        // SAFETY: prctl is async-signal-safe, which is all pre_exec requires.
        // SIGINT, not KILL: wf-recorder still finishes the file if we die.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
                Ok(())
            });
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                self.state = State::Idle;
                return failed(&format!("record: wf-recorder: {e}"));
            }
        };
        let pid = child.id();
        self.state = State::Recording {
            pid,
            file,
            since: Instant::now(),
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || match child.wait() {
                    Ok(status) if status.success() => Ok(()),
                    Ok(status) => Err(status.to_string()),
                    Err(e) => Err(e.to_string()),
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            move |result| app::Message::Recorder(Message::Exited { pid, result }),
        )
    }

    fn stop(&mut self, pid: u32) -> Task<app::Message> {
        if let State::Recording { file, .. } = std::mem::take(&mut self.state) {
            self.state = State::Stopping { pid, file };
        }
        // SAFETY: a plain signal to our own child, which hasn't been reaped
        // (its waiter reports back first), so the pid is still its.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGINT) };
        Task::none()
    }
}

async fn focused_window() -> Result<Option<Target>, String> {
    let reply = umbriel::request(serde_json::json!({"cmd": "focused-window"})).await?;
    if reply.is_null() {
        return Err("no focused window".into());
    }
    let w: Window = serde_json::from_value(reply).map_err(|e| e.to_string())?;
    Ok(Some(Target::Area(format!("{},{} {}x{}", w.x, w.y, w.w, w.h))))
}

/// Blocking: let the user drag an area. `None` if they pressed Esc.
fn slurp() -> Result<Option<Target>, String> {
    let out = Command::new("slurp")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("slurp: {e}"))?;
    let area = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok((out.status.success() && !area.is_empty()).then_some(Target::Area(area)))
}

fn log_path() -> PathBuf {
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("wf-recorder.log")
}

fn notice(icon: &'static str, text: &'static str) -> Task<app::Message> {
    Task::done(app::Message::Notice(osd::Content::Notice { icon, text }))
}

fn failed(error: &str) -> Task<app::Message> {
    eprintln!("ariel: {error}");
    notice(ERROR_ICON, "Recording failed")
}
