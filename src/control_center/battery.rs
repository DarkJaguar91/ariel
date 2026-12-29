//! Battery tab: charge, health and power stats, the charge limit, and the
//! power profile.

use super::ui::{self, card, heading, heading_text, stat};
use crate::config::Config;
use crate::services::battery::{self, Details, Limit, State};
use crate::services::power_profile::Profiles;
use crate::theme;
use iced::widget::{Row, button, column, row, slider};
use iced::{Alignment, Element, Length, Task};

/// The charge limit slider's range and step.
const LIMIT_MIN: f32 = 75.0;
const LIMIT_STEP: f32 = 5.0;

#[derive(Default)]
pub struct BatteryTab {
    details: Option<Details>,
    /// Set once the first load finished, so "no battery" isn't shown
    /// while still loading.
    loaded: bool,
    /// Slider position while dragging; written on release.
    limit_drag: Option<f32>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    Loaded(Box<Option<Details>>),
    LimitDrag(f32),
    LimitRelease,
    FullOnce,
    SetUPowerLimit(bool),
    Done(Result<(), String>),
}

fn load() -> Task<Message> {
    Task::perform(battery::details(), |d| Message::Loaded(Box::new(d)))
}

impl BatteryTab {
    pub fn start(&mut self) -> Task<Message> {
        load()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Refresh => return load(),
            Message::Loaded(d) => {
                self.details = *d;
                self.loaded = true;
            }
            Message::LimitDrag(v) => self.limit_drag = Some(v),
            Message::LimitRelease => {
                if let Some(v) = self.limit_drag {
                    let end = v.round() as u8;
                    return Task::perform(battery::set_asus_limit(end), Message::Done);
                }
            }
            Message::FullOnce => return Task::perform(battery::asus_full_charge_once(), Message::Done),
            Message::SetUPowerLimit(on) => {
                if let Some(d) = &self.details {
                    return Task::perform(battery::set_upower_limit(d.path.clone(), on), Message::Done);
                }
            }
            Message::Done(result) => {
                if let Err(e) = result {
                    eprintln!("ariel: battery: {e}");
                }
                // Re-read so the panel shows what actually took effect.
                self.limit_drag = None;
                return load();
            }
        }
        Task::none()
    }

    pub fn view<'a>(&'a self, cfg: &'a Config, profiles: Option<&'a Profiles>) -> Element<'a, super::Message> {
        let wrap = super::Message::Battery;
        let Some(d) = &self.details else {
            let msg = if self.loaded { "No battery found" } else { "Loading…" };
            return theme::label(msg, cfg).color(cfg.colors.muted).into();
        };

        let state = match d.state {
            State::Charging => "Charging",
            State::Discharging => "On battery",
            State::Full => "Fully charged",
            State::NotCharging => match held_at(&d.limit, d.percent) {
                // It's meant to stop there.
                Some(end) => &format!("Plugged in, holding at {end}%"),
                None => "Plugged in, not charging",
            },
            State::Unknown => "Unknown",
        };
        let left = ui::duration(d.seconds_left.max(0) as u64);
        let left = match (d.state, left.is_empty()) {
            (_, true) => String::new(),
            (State::Charging, _) => format!("{left} until full"),
            (_, _) => format!("{left} left"),
        };
        let low = d.state == State::Discharging && d.percent <= f64::from(cfg.battery.warning);
        let summary = column![
            row![
                theme::label(format!("{:.0}%", d.percent), cfg).size(cfg.font.size * 2.2),
                column![theme::label(state.to_owned(), cfg)]
                    .push((!left.is_empty()).then(|| theme::label(left, cfg).color(cfg.colors.muted)))
                    .spacing(2),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
            ui::meter(cfg, d.percent as f32, low),
        ]
        .spacing(10);

        let rate = match d.state {
            State::Charging => format!("+{:.1} W", d.rate_w),
            State::Discharging => format!("−{:.1} W", d.rate_w),
            _ => format!("{:.1} W", d.rate_w),
        };
        let health = d
            .health()
            .map(|h| format!("{h:.0}%  ({:.1} of {:.1} Wh)", d.energy_full_wh, d.energy_design_wh))
            .unwrap_or_else(|| "–".into());
        let stats = column![
            stat(cfg, "Health", health),
            stat(cfg, "Energy", format!("{:.1} Wh", d.energy_wh)),
            stat(cfg, "Power", rate),
            stat(cfg, "Voltage", format!("{:.2} V", d.voltage)),
        ]
        // Not every battery counts them.
        .push(d.cycles.map(|c| stat(cfg, "Cycles", c.to_string())))
        .push(stat(cfg, "Type", d.technology.to_owned()))
        .push(stat(cfg, "Model", ui::truncate(&d.model, 28)))
        .spacing(4);

        // The slider doesn't start at 0, so its value is spelled out here and
        // its ends are labelled.
        let mut limit_title = row![heading(cfg, "Charge limit").width(Length::Fill)].align_y(Alignment::Center);
        if let Limit::Asus { end } = &d.limit {
            let value = self.limit_drag.unwrap_or(f32::from(*end)).clamp(LIMIT_MIN, 100.0);
            limit_title = limit_title.push(theme::label(format!("Stops at {value:.0}%"), cfg));
        }
        let limit: Element<'_, super::Message> = match &d.limit {
            Limit::Asus { end } => {
                let value = self.limit_drag.unwrap_or(f32::from(*end)).clamp(LIMIT_MIN, 100.0);
                let end = |v: f32| heading_text(cfg, format!("{v:.0}%"));
                column![
                    row![
                        end(LIMIT_MIN),
                        slider(LIMIT_MIN..=100.0, value, |v| super::Message::Battery(
                            Message::LimitDrag(v)
                        ))
                        .step(LIMIT_STEP)
                        .on_release(wrap(Message::LimitRelease))
                        .style(theme::slider(cfg)),
                        end(100.0),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                    button(theme::label("Charge to 100% once", cfg))
                        .padding([6, 12])
                        .style(theme::tile(cfg, false))
                        .on_press(wrap(Message::FullOnce)),
                ]
                .spacing(10)
                .into()
            }
            Limit::UPower { enabled, start, end } => {
                button(theme::label(format!("Limit charging to {start}–{end}%"), cfg))
                    .padding([6, 12])
                    .width(Length::Fill)
                    .style(theme::tile(cfg, *enabled))
                    .on_press(wrap(Message::SetUPowerLimit(!enabled)))
                    .into()
            }
            Limit::Unsupported => theme::label("Not supported on this machine", cfg)
                .color(cfg.colors.muted)
                .into(),
        };

        let mut content = column![
            summary,
            card(cfg, stats),
            card(cfg, column![limit_title, limit].spacing(8)),
        ]
        .spacing(10);

        if let Some(p) = profiles {
            let buttons = Row::with_children(p.available.iter().map(|name| {
                let (glyph, label) = ui::profile_label(name);
                button(
                    row![
                        ui::icon(cfg, glyph).size(cfg.font.size * 1.2),
                        theme::label(label, cfg).size(cfg.font.size * 0.85)
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .style(theme::choice(cfg, *name == p.active))
                .on_press(super::Message::SetProfile(name.clone()))
                .into()
            }))
            .spacing(6);
            content = content.push(card(cfg, column![heading(cfg, "Power profile"), buttons].spacing(8)));
        }
        content.into()
    }
}

/// The charge limit, if that's why the battery isn't charging.
fn held_at(limit: &Limit, percent: f64) -> Option<u32> {
    let end = match limit {
        Limit::Asus { end } => u32::from(*end),
        Limit::UPower { enabled: true, end, .. } => *end,
        _ => return None,
    };
    // It settles a little below the limit.
    (end < 100 && percent + 2.0 >= f64::from(end)).then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_the_limit_holds_it() {
        assert_eq!(held_at(&Limit::Asus { end: 80 }, 80.0), Some(80));
        assert_eq!(held_at(&Limit::Asus { end: 80 }, 78.4), Some(80));
        assert_eq!(held_at(&Limit::Asus { end: 80 }, 60.0), None);
        assert_eq!(held_at(&Limit::Asus { end: 100 }, 99.0), None);
        assert_eq!(held_at(&Limit::Unsupported, 80.0), None);
    }
}
