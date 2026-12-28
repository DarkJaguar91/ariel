//! Notifications tab: the history, do-not-disturb, clear all.

use super::{Context, Message, ui};
use crate::notifications::{Message as Notify, card};
use crate::theme::{self, Pill};
use iced::widget::{Column, Space, button, column, container, row, scrollable};
use iced::{Alignment, Element, Length, Padding};

const DND_ON: &str = "\u{f009b}";
const DND_OFF: &str = "\u{f009a}";

pub fn view<'a>(ctx: &Context<'a>) -> Element<'a, Message> {
    let cfg = ctx.cfg;
    let state = ctx.notifications;
    let (glyph, kind) = if state.dnd() {
        (DND_ON, Pill::Focused)
    } else {
        (DND_OFF, Pill::Occupied)
    };
    let mut top = row![
        button(
            row![theme::label(glyph, cfg), theme::label("Do not disturb", cfg)]
                .spacing(8)
                .align_y(Alignment::Center)
        )
        .padding([5, 12])
        .style(theme::pill(cfg, kind))
        .on_press(Message::Notifications(Notify::ToggleDnd)),
        Space::new().width(Length::Fill),
    ]
    .align_y(Alignment::Center);
    if state.items().len() > 0 {
        top = top.push(
            button(theme::label("Clear all", cfg))
                .padding([5, 12])
                .style(theme::icon_button(cfg))
                .on_press(Message::Notifications(Notify::Clear)),
        );
    }

    let mut page = column![top].spacing(12).height(Length::Fill);
    let off = if !cfg.notifications.enabled {
        Some("Turned off in the config")
    } else if !state.serving() {
        Some("Another program is showing notifications")
    } else {
        None
    };
    if let Some(reason) = off {
        page = page.push(ui::heading(cfg, reason));
    }
    if state.items().len() == 0 {
        let empty = theme::label("No notifications", cfg).color(cfg.colors.muted);
        return page.push(container(empty).center(Length::Fill)).into();
    }
    let cards = state
        .items()
        .map(|item| card::history(item, cfg).map(Message::Notifications));
    page.push(scrollable(Column::with_children(cards).spacing(8).padding(Padding::ZERO.right(12))).height(Length::Fill))
        .into()
}
