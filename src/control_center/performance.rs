//! Performance tab: CPU (total, history, per core), memory, swap,
//! temperatures, load and uptime. Sampled once a second while visible.

use super::ui::{self, card, heading, stat};
use crate::config::Config;
use crate::services::performance::{self as perf, CpuTimes, Memory};
use crate::theme;
use iced::widget::{Row, column, row, text};
use iced::{Alignment, Element, Length};
use std::collections::VecDeque;

/// Seconds of CPU history in the graph.
const HISTORY: usize = 60;

#[derive(Default)]
pub struct Performance {
    last: Vec<CpuTimes>,
    total: f64,
    cores: Vec<f64>,
    history: VecDeque<f64>,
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
                    self.history.push_back(self.total);
                    while self.history.len() > HISTORY {
                        self.history.pop_front();
                    }
                }
                self.last = now;
                self.read_slow();
            }
        }
    }

    fn read_slow(&mut self) {
        self.memory = Memory::read().unwrap_or_default();
        self.temps = perf::temperatures();
        self.load = perf::load_average();
        self.uptime = perf::uptime_seconds().unwrap_or(0);
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, super::Message> {
        let big = |s: String| theme::label(s, cfg).size(cfg.font.size * 1.8);

        // History: oldest on the left, padded with empty bars until full.
        let pad = HISTORY.saturating_sub(self.history.len());
        let history = Row::with_children(
            std::iter::repeat_n(0.0, pad)
                .chain(self.history.iter().copied())
                .map(|v| ui::column_meter(cfg, v as f32, 3.0, 36.0)),
        )
        .spacing(1)
        .align_y(Alignment::End);

        let cores = Row::with_children(self.cores.iter().map(|v| ui::column_meter(cfg, *v as f32, 8.0, 28.0)))
            .spacing(3)
            .align_y(Alignment::End);

        let model = self.model.as_deref().map(|m| ui::truncate(m, 40)).unwrap_or_default();
        let cpu = card(
            cfg,
            column![
                heading(cfg, "CPU"),
                theme::label(model, cfg).size(cfg.font.size * 0.85),
                row![big(format!("{:.0}%", self.total)).width(72), history]
                    .spacing(8)
                    .align_y(Alignment::Center),
                cores,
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
