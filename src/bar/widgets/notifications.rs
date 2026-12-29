use crate::bar::item::item;
use crate::config::Config;
use crate::notifications::Notifications;
use crate::theme;
use iced::Element;
use iced::widget::mouse_area;

/// Nerd Font bell glyphs.
const BELL: &str = "\u{f009a}";
const UNREAD: &str = "\u{f116b}";
const SILENCED: &str = "\u{f009b}";

/// A bell with the number of unread notifications. Click opens the control
/// center's Notifications tab; middle-click toggles do-not-disturb.
pub struct NotificationsWidget;

#[derive(Debug, Clone)]
pub enum Message {
    Clicked,
    ToggleDnd,
}

impl NotificationsWidget {
    /// Hidden when ariel's notifications are turned off.
    pub fn view(&self, state: &Notifications, cfg: &Config) -> Option<Element<'_, Message>> {
        if !cfg.notifications.enabled {
            return None;
        }
        let unread = state.unread();
        let icon = match (state.dnd(), unread) {
            (true, _) => SILENCED,
            (false, 0) => BELL,
            (false, _) => UNREAD,
        };
        let text = match unread {
            0 => icon.to_owned(),
            1..=99 => format!("{icon} {unread}"),
            _ => format!("{icon} 99+"),
        };
        let mut label = theme::label(text, cfg);
        if state.dnd() {
            label = label.color(cfg.colors.muted);
        }
        Some(
            mouse_area(item(label, Message::Clicked, cfg))
                .on_middle_press(Message::ToggleDnd)
                .into(),
        )
    }
}
