//! Overview tab: quick toggles, volume and brightness, and the current player.

use super::ui::{self, icon, tile};
use super::{Context, ControlCenter, Message, media};
use crate::services::mpris::Action;
use crate::services::network::Network;
use crate::theme;
use iced::widget::{Column, Space, button, column, row, slider};
use iced::{Alignment, Element, Length};

const WIFI_ON: &str = "\u{f05a9}";
const WIFI_OFF: &str = "\u{f05aa}";
const BT_ON: &str = "\u{f00af}";
const BT_OFF: &str = "\u{f00b2}";
pub const VOLUME: &str = "\u{f057e}";
pub const MUTED: &str = "\u{f0581}";
const BRIGHTNESS: &str = "\u{f00e0}";
pub const PREVIOUS: &str = "\u{f04ae}";
pub const PLAY: &str = "\u{f040a}";
pub const PAUSE: &str = "\u{f03e4}";
pub const NEXT: &str = "\u{f04ad}";
pub const MUSIC: &str = "\u{f075a}";

pub fn view<'a>(cc: &'a ControlCenter, ctx: &Context<'a>) -> Element<'a, Message> {
    let cfg = ctx.cfg;
    let mut tile_rows = Column::new().spacing(8);
    let mut tiles = tiles(cc, ctx).into_iter();
    while let Some(first) = tiles.next() {
        let second = tiles.next().unwrap_or_else(|| Space::new().width(Length::Fill).into());
        tile_rows = tile_rows.push(row![first, second].spacing(8));
    }

    let mut sliders = Column::new().spacing(14);
    if let Some(sink) = ctx.audio.and_then(|a| a.output()) {
        let max = f32::from(cfg.sound.max.max(100));
        let value = cc.volume_drag.unwrap_or(sink.volume as f32).min(max);
        let glyph = if sink.muted { MUTED } else { VOLUME };
        let s = slider(0.0..=max, value, Message::Volume)
            .step(1.0_f32)
            .on_release(Message::VolumeReleased);
        sliders = sliders.push(ui::slider_row(cfg, glyph, s, value));
    }
    if let Some(b) = cc.brightness {
        let value = f32::from(b);
        let s = slider(1.0..=100.0, value, Message::Brightness).step(1.0_f32);
        sliders = sliders.push(ui::slider_row(cfg, BRIGHTNESS, s, value));
    }

    column![tile_rows, sliders, media_card(ctx)]
        .spacing(20)
        .width(Length::Fill)
        .into()
}

fn tiles<'a>(cc: &'a ControlCenter, ctx: &Context<'a>) -> Vec<Element<'a, Message>> {
    let cfg = ctx.cfg;
    let mut tiles = Vec::new();
    if let Some(net) = ctx.net.filter(|n| n.wifi_available) {
        let detail = match (&net.connection, net.wifi_enabled) {
            (_, false) => "Off".to_owned(),
            (Network::Wifi { ssid, .. }, true) => ssid.clone(),
            (Network::Connecting, true) => "Connecting…".to_owned(),
            (_, true) => "Not connected".to_owned(),
        };
        let glyph = if net.wifi_enabled { WIFI_ON } else { WIFI_OFF };
        tiles.push(tile(
            cfg,
            glyph,
            "Wi-Fi",
            detail,
            net.wifi_enabled,
            Message::SetWifi(!net.wifi_enabled),
        ));
    }
    if let Some(bt) = ctx.bt {
        let connected = bt.connected();
        let detail = match (bt.powered, connected.first()) {
            (false, _) => "Off".to_owned(),
            (true, Some(d)) if connected.len() > 1 => format!("{} +{}", d.name, connected.len() - 1),
            (true, Some(d)) => d.name.clone(),
            (true, None) => "On".to_owned(),
        };
        let glyph = if bt.powered { BT_ON } else { BT_OFF };
        let toggle = Message::SetBluetooth {
            adapter: bt.adapter.clone(),
            on: !bt.powered,
        };
        tiles.push(tile(cfg, glyph, "Bluetooth", detail, bt.powered, toggle));
    }
    if let Some(sink) = ctx.audio.and_then(|a| a.output()) {
        let glyph = if sink.muted { MUTED } else { VOLUME };
        let detail = if sink.muted {
            "Muted".to_owned()
        } else {
            ctx.audio.map_or_else(String::new, |a| a.short_name(sink).to_owned())
        };
        tiles.push(tile(cfg, glyph, "Sound", detail, !sink.muted, Message::ToggleMute));
    }
    if let Some(p) = &cc.profiles
        && let Some(next) = p.next()
    {
        let (glyph, name) = ui::profile_label(&p.active);
        let press = Message::SetProfile(next.to_owned());
        tiles.push(tile(
            cfg,
            glyph,
            "Power",
            name.to_owned(),
            // A choice between modes, none of which is "off".
            false,
            press,
        ));
    }
    tiles
}

fn media_card<'a>(ctx: &Context<'a>) -> Element<'a, Message> {
    let cfg = ctx.cfg;
    let Some(p) = ctx.players.first() else {
        return row![
            icon(cfg, MUSIC).color(cfg.colors.muted),
            theme::label("Nothing playing", cfg).color(cfg.colors.muted)
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into();
    };
    let control = |glyph, action, enabled: bool| {
        button(icon(cfg, glyph))
            .padding([4, 8])
            .style(theme::icon_button(cfg))
            .on_press_maybe(enabled.then(|| Message::Media(media::Message::Act(p.bus.clone(), action))))
    };
    let title = if p.title.is_empty() {
        "Unknown title"
    } else {
        p.title.as_str()
    };
    column![
        theme::label(ui::truncate(title, 40), cfg),
        theme::label(ui::truncate(&p.artist, 44), cfg).color(cfg.colors.muted),
        row![
            control(PREVIOUS, Action::Previous, p.can_previous),
            control(if p.playing() { PAUSE } else { PLAY }, Action::PlayPause, true),
            control(NEXT, Action::Next, p.can_next),
        ]
        .spacing(8),
    ]
    .spacing(4)
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .into()
}
