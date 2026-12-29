//! Sound tab: pick the output and input device, set their volumes, and set
//! each app's volume.

use super::ui::{self, card, heading};
use crate::config::Config;
use crate::services::sound::{self, Audio, Device, Kind, Target};
use crate::theme;
use iced::widget::{Column, button, column, row, slider};
use iced::{Alignment, Element, Length};

const SPEAKER: &str = "\u{f057e}";
const SPEAKER_MUTED: &str = "\u{f0581}";
const MIC: &str = "\u{f036c}";
const MIC_MUTED: &str = "\u{f036d}";
const APP: &str = "\u{f0614}";
const CHECK: &str = "\u{f012c}";

#[derive(Default)]
pub struct SoundTab {
    /// Slider being dragged and its position, so server updates arriving
    /// mid-drag don't make the handle jump.
    drag: Option<(Target, f32)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    SetDefault(Kind, String),
    Volume(Target, f32),
    Released,
    ToggleMute(Target),
}

impl SoundTab {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::SetDefault(kind, name) => sound::set_default(kind, name),
            Message::Volume(target, v) => {
                sound::set_volume(target.clone(), v.round() as u32);
                self.drag = Some((target, v));
            }
            Message::Released => self.drag = None,
            Message::ToggleMute(target) => sound::toggle_mute(target),
        }
    }

    pub fn view<'a>(&'a self, cfg: &'a Config, audio: Option<&'a Audio>) -> Element<'a, super::Message> {
        let Some(audio) = audio else {
            return theme::label("No sound server", cfg).color(cfg.colors.muted).into();
        };
        let max = f32::from(cfg.sound.max.max(100));

        let output = self.devices(cfg, Kind::Output, &audio.outputs, audio.output(), max);
        let input = self.devices(cfg, Kind::Input, &audio.inputs, audio.input(), max);

        let apps: Element<'_, super::Message> = if audio.apps.is_empty() {
            theme::label("No apps are playing sound", cfg)
                .color(cfg.colors.muted)
                .into()
        } else {
            Column::with_children(audio.apps.iter().map(|a| {
                let target = Target::App(a.index);
                // What's playing tells streams of one app apart, so it comes
                // first.
                let (name, app) = match without_count(&a.title) {
                    "" => (a.app.as_str(), None),
                    title => (title, Some(a.app.as_str())),
                };
                let app = app.map(|app| heading(cfg, app));
                column![
                    row![
                        ui::icon(cfg, APP).size(cfg.font.size),
                        column![theme::label(ui::truncate(name, 38), cfg)].push(app)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    self.volume_row(cfg, target, a.volume, a.muted, max, (SPEAKER, SPEAKER_MUTED)),
                ]
                .spacing(4)
                .into()
            }))
            .spacing(10)
            .into()
        };

        theme::scroll(
            cfg,
            column![
                card(cfg, column![heading(cfg, "Output"), output].spacing(8)),
                card(cfg, column![heading(cfg, "Input"), input].spacing(8)),
                card(cfg, column![heading(cfg, "Applications"), apps].spacing(8)),
            ]
            .spacing(10),
        )
        .into()
    }

    /// Device list (click to make default), then the default's volume.
    fn devices<'a>(
        &'a self,
        cfg: &'a Config,
        kind: Kind,
        devices: &'a [Device],
        default: Option<&'a Device>,
        max: f32,
    ) -> Element<'a, super::Message> {
        if devices.is_empty() {
            let none = match kind {
                Kind::Output => "No output devices",
                Kind::Input => "No input devices",
            };
            return theme::label(none, cfg).color(cfg.colors.muted).into();
        }
        let list = Column::with_children(devices.iter().map(|d| {
            let selected = default.is_some_and(|def| def.name == d.name);
            let check = if selected { CHECK } else { "" };
            button(
                row![
                    theme::label(ui::truncate(&d.description, 36), cfg).width(Length::Fill),
                    ui::icon(cfg, check).size(cfg.font.size),
                ]
                .align_y(Alignment::Center),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(theme::choice(cfg, selected))
            .on_press_maybe((!selected).then(|| wrap(Message::SetDefault(kind, d.name.clone()))))
            .into()
        }))
        .spacing(4);

        let mut content = column![list].spacing(10);
        if let Some(d) = default {
            let glyphs = match kind {
                Kind::Output => (SPEAKER, SPEAKER_MUTED),
                Kind::Input => (MIC, MIC_MUTED),
            };
            let target = Target::Device(kind, d.name.clone());
            content = content.push(self.volume_row(cfg, target, d.volume, d.muted, max, glyphs));
        }
        content.into()
    }

    /// Mute button, slider and percentage for one target.
    fn volume_row<'a>(
        &'a self,
        cfg: &'a Config,
        target: Target,
        volume: u32,
        muted: bool,
        max: f32,
        (on, off): (&'a str, &'a str),
    ) -> Element<'a, super::Message> {
        let value = match &self.drag {
            Some((t, v)) if *t == target => *v,
            _ => volume as f32,
        }
        .min(max);
        let mute = button(
            // The glyphs differ in width; the sliders should line up.
            ui::icon(cfg, if muted { off } else { on })
                .size(cfg.font.size * 1.3)
                .width(20)
                .center(),
        )
        .padding([2, 6])
        .style(theme::icon_button(cfg))
        .on_press(wrap(Message::ToggleMute(target.clone())));
        let t = target.clone();
        row![
            mute,
            slider(0.0..=max, value, move |v| wrap(Message::Volume(t.clone(), v)))
                .step(1.0_f32)
                .on_release(wrap(Message::Released))
                .style(theme::slider(cfg)),
            theme::label(format!("{value:.0}%"), cfg)
                .width(44)
                .align_x(iced::alignment::Horizontal::Right)
                .color(if muted { cfg.colors.muted } else { cfg.colors.foreground }),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    }
}

/// "Song" for "(3) Song": browsers pass on page titles, which some sites
/// start with a count of unread notifications.
fn without_count(title: &str) -> &str {
    let title = title.trim();
    title
        .strip_prefix('(')
        .and_then(|t| t.split_once(") "))
        .filter(|(count, _)| {
            let digits = count.trim_end_matches('+');
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(title, |(_, rest)| rest.trim_start())
}

fn wrap(m: Message) -> super::Message {
    super::Message::Sound(m)
}

#[cfg(test)]
mod tests {
    use super::without_count;

    #[test]
    fn drops_unread_counts() {
        assert_eq!(without_count("(240) I Played 100%"), "I Played 100%");
        assert_eq!(without_count("(99+) Chat"), "Chat");
        assert_eq!(without_count("(Live) Song"), "(Live) Song");
        assert_eq!(without_count("() Song"), "() Song");
        assert_eq!(without_count("(7)"), "(7)");
        assert_eq!(without_count(""), "");
    }
}
