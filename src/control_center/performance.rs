//! Performance tab: CPU (total, history, per core), memory, swap,
//! temperatures, load and uptime. Sampled once a second while visible.

use super::graph::{self, Graph};
use super::ui::{self, card, heading, heading_text, stat};
use crate::config::Config;
use crate::services::performance::{self as perf, CpuTimes, Memory};
use crate::theme;
use iced::widget::{Row, column, row, text};
use iced::{Alignment, Element, Length};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Seconds of CPU history in the graph.
const HISTORY: usize = 60;
/// History older than this would leave a gap before what's added next.
const STALE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Performance {
    last: Vec<CpuTimes>,
    total: f64,
    cores: Vec<f64>,
    /// One value a second. The bar's widget adds to it while this tab is
    /// closed, so there's something to see when it opens.
    history: VecDeque<f64>,
    /// When something was last added.
    sampled: Option<Instant>,
    memory: Memory,
    temps: Vec<(String, f64)>,
    load: Option<[f64; 3]>,
    uptime: u64,
    model: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
}

impl Performance {
    /// Called when the tab opens: take a baseline so the first tick has
    /// something to diff against.
    pub fn start(&mut self) {
        self.last = CpuTimes::read_all();
        if self.sampled.is_none_or(|t| t.elapsed() > STALE) {
            self.history.clear();
        }
        if self.model.is_none() {
            self.model = perf::cpu_model();
        }
        self.read_slow();
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Tick => {
                let now = CpuTimes::read_all();
                if now.len() == self.last.len() && !now.is_empty() {
                    let usage: Vec<f64> = now.iter().zip(&self.last).map(|(n, l)| n.usage_since(*l)).collect();
                    self.total = usage[0];
                    self.cores = usage[1..].to_vec();
                    self.sample(self.total, 1);
                }
                self.last = now;
                self.read_slow();
            }
        }
    }

    /// CPU use over the last `seconds`.
    pub fn sample(&mut self, percent: f64, seconds: usize) {
        self.history.extend(std::iter::repeat_n(percent, seconds.min(HISTORY)));
        let extra = self.history.len().saturating_sub(HISTORY);
        self.history.drain(..extra);
        self.sampled = Some(Instant::now());
    }

    fn read_slow(&mut self) {
        self.memory = Memory::read().unwrap_or_default();
        self.temps = perf::temperatures();
        self.load = perf::load_average();
        self.uptime = perf::uptime_seconds().unwrap_or(0);
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, super::Message> {
        let big = |s: String| theme::label(s, cfg).size(cfg.font.size * 1.8);

        // Mostly idle would be a flat line at the bottom of 0–100.
        let top = graph::scale(self.history.iter().copied());
        let history = Graph::new(
            self.history.iter().map(|v| (v / top) as f32).collect(),
            HISTORY,
            48.0,
            cfg.colors.accent,
        );
        let scale = heading_text(cfg, format!("Last minute, up to {top:.0}%"));

        let model = self.model.as_deref().map(|m| ui::truncate(m, 40)).unwrap_or_default();
        let cpu = card(
            cfg,
            column![
                row![heading(cfg, "CPU").width(Length::Fill), scale],
                theme::label(model, cfg).size(cfg.font.size * 0.85),
                row![big(format!("{:.0}%", self.total)).width(72), history]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ui::heat(cfg, &self.cores),
            ]
            .spacing(8),
        );

        let gib = |kb: f64| kb / 1024.0 / 1024.0;
        let m = &self.memory;
        let mem_pct = if m.total_kb > 0.0 {
            100.0 * m.used_kb / m.total_kb
        } else {
            0.0
        };
        let mut memory = column![
            heading(cfg, "Memory"),
            stat(
                cfg,
                "RAM",
                format!("{:.1} / {:.1} GiB", gib(m.used_kb), gib(m.total_kb))
            ),
            ui::meter(cfg, mem_pct as f32, mem_pct > 90.0),
        ]
        .spacing(6);
        if m.swap_total_kb > 0.0 {
            let swap_pct = 100.0 * m.swap_used_kb / m.swap_total_kb;
            memory = memory
                .push(stat(
                    cfg,
                    "Swap",
                    format!("{:.1} / {:.1} GiB", gib(m.swap_used_kb), gib(m.swap_total_kb)),
                ))
                .push(ui::meter(cfg, swap_pct as f32, false));
        }

        let temps = Row::with_children(self.temps.iter().map(|(name, t)| {
            column![
                theme::label(format!("{t:.0}°"), cfg).size(cfg.font.size * 1.3),
                text(name.as_str())
                    .font(cfg.font())
                    .size(cfg.font.size * 0.85)
                    .color(cfg.colors.muted),
            ]
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .into()
        }));

        let load = self
            .load
            .map(|[a, b, c]| format!("{a:.2}  {b:.2}  {c:.2}"))
            .unwrap_or_else(|| "–".into());

        column![
            cpu,
            card(cfg, memory),
            card(cfg, column![heading(cfg, "Temperatures"), temps].spacing(6)),
            column![
                stat(cfg, "Load average", load),
                stat(cfg, "Uptime", ui::duration(self.uptime))
            ]
            .spacing(4),
        ]
        .spacing(10)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_minute() {
        let mut p = Performance::default();
        p.sample(5.0, 3);
        assert_eq!(p.history, [5.0, 5.0, 5.0]);
        p.sample(7.0, 500);
        p.sample(9.0, 1);
        assert_eq!(p.history.len(), HISTORY);
        assert_eq!((p.history[0], p.history[HISTORY - 1]), (7.0, 9.0));
    }
}
