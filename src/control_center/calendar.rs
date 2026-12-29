//! Calendar tab: the weather now, in the next hours and days, above a month
//! to page through. The weather is fetched only while the tab is open, and
//! kept for a while.

use super::ui::{self, card, heading, heading_text};
use crate::config::{Config, Units, WeekStart};
use crate::services::weather::{self, Sky, Weather};
use crate::theme;
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime};
use iced::widget::{Column, Row, Space, button, column, container, row};
use iced::{Alignment, Background, Border, Element, Length, Task};
use std::time::{Duration, SystemTime};

/// Weather older than this is fetched again.
const FRESH: Duration = Duration::from_secs(15 * 60);
/// Hours shown, and the step between them.
const HOURS: usize = 6;
const HOUR_STEP: usize = 2;
/// Days shown after today.
const DAYS: usize = 5;
/// Always six weeks, so the panel's height fits every month.
const WEEKS: u64 = 6;
const DAY_HEIGHT: f32 = 26.0;

const PREVIOUS: &str = "\u{f0141}";
const NEXT: &str = "\u{f0142}";
const SUNRISE: &str = "\u{f059c}";
const SUNSET: &str = "\u{f059b}";
/// Before a chance of rain.
const RAIN: &str = "\u{f058c}";
const HUMIDITY: &str = "\u{f058e}";
const WIND: &str = "\u{f059d}";

#[derive(Default)]
pub struct CalendarTab {
    /// First day of the month shown; `None` for the current one.
    month: Option<NaiveDate>,
    weather: Option<Weather>,
    /// When it was fetched; `Instant` would stand still during sleep.
    fetched: Option<SystemTime>,
    /// What it's for, or what's being fetched.
    source: Option<Source>,
    loading: bool,
    error: Option<String>,
}

/// The settings a forecast depends on.
type Source = (String, Units);

#[derive(Debug, Clone)]
pub enum Message {
    /// Page by this many months.
    Page(i32),
    /// Back to the current month.
    Today,
    /// Time passes: the weather may be stale.
    Tick,
    Loaded(Source, Result<Weather, String>),
}

impl CalendarTab {
    /// The tab came on screen.
    pub fn show(&mut self, cfg: &Config) -> Task<Message> {
        self.month = None;
        self.refresh(cfg)
    }

    pub fn update(&mut self, message: Message, cfg: &Config) -> Task<Message> {
        match message {
            Message::Page(by) => {
                let month = self.month.unwrap_or_else(|| first_of_month(Local::now().date_naive()));
                self.month = page(month, by);
            }
            Message::Today => self.month = None,
            Message::Tick => return self.refresh(cfg),
            // The settings changed meanwhile; another one is on its way.
            Message::Loaded(source, _) if self.source.as_ref() != Some(&source) => {}
            Message::Loaded(_, result) => {
                self.loading = false;
                match result {
                    Ok(weather) => {
                        self.weather = Some(weather);
                        self.fetched = Some(SystemTime::now());
                        self.error = None;
                    }
                    Err(e) => {
                        eprintln!("ariel: weather: {e}");
                        self.error = Some(e);
                    }
                }
            }
        }
        Task::none()
    }

    fn refresh(&mut self, cfg: &Config) -> Task<Message> {
        if !cfg.weather.enabled {
            return Task::none();
        }
        let source = (cfg.weather.location.clone(), cfg.weather.units);
        if self.source.as_ref() != Some(&source) {
            *self = Self {
                month: self.month,
                source: Some(source.clone()),
                ..Self::default()
            };
        }
        let fresh = |t: SystemTime| t.elapsed().is_ok_and(|age| age < FRESH);
        if self.loading || self.fetched.is_some_and(fresh) {
            return Task::none();
        }
        self.loading = true;
        let known = self.weather.as_ref().map(|w| w.place.clone());
        Task::perform(weather::load(source.0.clone(), source.1, known), move |result| {
            Message::Loaded(source.clone(), result)
        })
    }

    pub fn view<'a>(&'a self, cfg: &'a Config) -> Element<'a, super::Message> {
        let mut page = Column::new().spacing(10);
        if cfg.weather.enabled {
            page = page.push(card(cfg, self.weather_view(cfg)));
        }
        page.push(card(cfg, self.month_view(cfg))).into()
    }

    fn weather_view<'a>(&'a self, cfg: &'a Config) -> Element<'a, super::Message> {
        let muted = cfg.colors.muted;
        let small = cfg.font.size * 0.85;
        let Some(w) = &self.weather else {
            let text = match &self.error {
                Some(e) => format!("No weather: {}", ui::truncate(e, 120)),
                None => "Loading the weather…".into(),
            };
            return container(theme::label(text, cfg).color(muted))
                .center_x(Length::Fill)
                .center_y(WEATHER_HEIGHT)
                .into();
        };
        let twelve = twelve_hours(&cfg.clock.format);
        let note = match self.error {
            Some(_) => "Not up to date",
            None => "Open-Meteo",
        };
        let place = row![
            heading_text(cfg, ui::truncate(&w.place.name, 32)).width(Length::Fill),
            heading(cfg, note),
        ];

        let mut summary = column![theme::label(w.now.sky.name(), cfg)].spacing(2);
        if let Some(today) = w.days.first() {
            summary = summary.push(
                theme::label(format!("H {}  L {}", degrees(today.high), degrees(today.low)), cfg)
                    .size(small)
                    .color(muted),
            );
        }
        let detail = |glyph: &'a str, value: String| {
            row![
                theme::label(glyph, cfg).color(muted),
                theme::label(value, cfg).size(small),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
        };
        let speed = match cfg.weather.units {
            Units::Metric => "km/h",
            Units::Imperial => "mph",
        };
        let mut details = row![
            detail(HUMIDITY, format!("{:.0}%", w.now.humidity)),
            detail(WIND, format!("{:.0} {speed}", w.now.wind)),
        ]
        .spacing(14);
        if let Some((rise, set)) = w.days.first().and_then(|d| d.sunrise.zip(d.sunset)) {
            details = details
                .push(detail(SUNRISE, clock(rise, twelve)))
                .push(detail(SUNSET, clock(set, twelve)));
        }
        let now = row![
            theme::label(glyph(w.now.sky, w.now.day), cfg)
                .size(cfg.font.size * 2.6)
                .color(cfg.colors.accent),
            theme::label(degrees(w.now.temperature), cfg).size(cfg.font.size * 2.2),
            summary.width(Length::Fill),
            theme::label(format!("Feels like {}", degrees(w.now.feels_like)), cfg)
                .size(small)
                .color(muted),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let rain = |chance: Option<f64>| {
            // Below that it's noise.
            let text = chance
                .filter(|c| *c >= 10.0)
                .map_or(String::new(), |c| format!("{RAIN} {c:.0}%"));
            theme::label(text, cfg).size(small).color(cfg.colors.accent)
        };
        let forecast = |top: String, icon: &'a str, lines: Row<'a, super::Message>, chance| {
            column![
                theme::label(top, cfg).size(small).color(muted),
                theme::label(icon, cfg).size(cfg.font.size * 1.5),
                lines,
                rain(chance),
            ]
            .spacing(2)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .into()
        };
        let hours = w.hours.iter().step_by(HOUR_STEP).take(HOURS).map(|h| {
            let lines = row![theme::label(degrees(h.temperature), cfg).size(small)];
            forecast(hour(h.at, twelve), glyph(h.sky, h.day), lines, h.rain)
        });
        let days = w.days.iter().skip(1).take(DAYS).map(|d| {
            let lines = row![
                theme::label(degrees(d.high), cfg).size(small),
                theme::label(degrees(d.low), cfg).size(small).color(muted),
            ]
            .spacing(5);
            forecast(d.date.format("%a").to_string(), glyph(d.sky, true), lines, d.rain)
        });

        let surface = cfg.colors.surface;
        let line = container(Space::new().height(1))
            .width(Length::Fill)
            .style(move |_| container::background(surface));
        // The days stand apart from the hours; their rows look alike.
        let forecasts = column![Row::with_children(hours), line, Row::with_children(days)].spacing(12);
        column![place, now, details, forecasts]
            .spacing(10)
            .height(WEATHER_HEIGHT)
            .into()
    }

    fn month_view<'a>(&'a self, cfg: &'a Config) -> Element<'a, super::Message> {
        let today = Local::now().date_naive();
        let month = self.month.unwrap_or_else(|| first_of_month(today));
        let message = super::Message::Calendar;
        let arrow = |glyph, by| {
            button(ui::icon(cfg, glyph))
                .padding([0, 8])
                .style(theme::icon_button(cfg))
                .on_press(message(Message::Page(by)))
        };
        let title = button(theme::label(month.format("%B %Y").to_string(), cfg))
            .padding([2, 8])
            .style(theme::icon_button(cfg))
            .on_press(message(Message::Today));
        let header = row![
            title,
            Space::new().width(Length::Fill),
            arrow(PREVIOUS, -1),
            arrow(NEXT, 1),
        ]
        .align_y(Alignment::Center);

        let first = grid_start(month, cfg.calendar.week_start);
        let day = |n: u64| first.checked_add_days(Days::new(n)).unwrap_or(first);
        let names = Row::with_children((0..7).map(|n| {
            container(heading_text(cfg, day(n).format("%a").to_string()))
                .center_x(Length::Fill)
                .into()
        }));
        let weeks = (0..WEEKS)
            .map(|week| Row::with_children((0..7).map(|n| day_cell(cfg, day(week * 7 + n), month, today))).into());
        column![header, names, Column::with_children(weeks)].spacing(6).into()
    }
}

/// Room for all of the weather, so nothing moves when it arrives.
const WEATHER_HEIGHT: f32 = 277.0;
pub const HEIGHT: u32 = 601;
/// Without the weather; the rail needs this much.
pub const HEIGHT_CALENDAR: u32 = 370;

fn day_cell<'a>(cfg: &Config, date: NaiveDate, month: NaiveDate, today: NaiveDate) -> Element<'a, super::Message> {
    let c = &cfg.colors;
    let accent = c.accent;
    let color = match (date == today, date.month() == month.month()) {
        (true, _) => theme::on_accent(c),
        (_, true) => c.foreground,
        (_, false) => c.muted,
    };
    let number = container(theme::label(date.day().to_string(), cfg).color(color))
        .center_x(34)
        .center_y(DAY_HEIGHT)
        .style(move |_| container::Style {
            background: (date == today).then_some(Background::Color(accent)),
            border: Border::default().rounded(8),
            ..container::Style::default()
        });
    container(number).center_x(Length::Fill).into()
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

fn page(month: NaiveDate, by: i32) -> Option<NaiveDate> {
    let months = Months::new(by.unsigned_abs());
    if by < 0 {
        month.checked_sub_months(months)
    } else {
        month.checked_add_months(months)
    }
}

/// The first day of the week that `month` starts in.
fn grid_start(month: NaiveDate, start: WeekStart) -> NaiveDate {
    let weekday = month.weekday();
    let before = match start {
        WeekStart::Sunday => weekday.num_days_from_sunday(),
        WeekStart::Monday => weekday.num_days_from_monday(),
    };
    month.checked_sub_days(Days::new(before.into())).unwrap_or(month)
}

/// "-0" is no temperature.
fn degrees(t: f64) -> String {
    format!("{}°", t.round() as i64)
}

/// Whether the bar's clock counts to twelve; the times here follow it.
fn twelve_hours(format: &str) -> bool {
    ["%I", "%-I", "%l", "%p", "%P", "%r"].iter().any(|f| format.contains(f))
}

fn clock(t: NaiveDateTime, twelve: bool) -> String {
    t.format(if twelve { "%-I:%M %p" } else { "%H:%M" }).to_string()
}

fn hour(t: NaiveDateTime, twelve: bool) -> String {
    t.format(if twelve { "%-I %p" } else { "%H:%M" }).to_string()
}

fn glyph(sky: Sky, day: bool) -> &'static str {
    match (sky, day) {
        (Sky::Clear, true) => "\u{f0599}",
        (Sky::Clear, false) => "\u{f0594}",
        (Sky::PartlyCloudy, true) => "\u{f0595}",
        (Sky::PartlyCloudy, false) => "\u{f0f31}",
        (Sky::Cloudy, _) => "\u{f0590}",
        (Sky::Fog, _) => "\u{f0591}",
        (Sky::Drizzle | Sky::Rain, _) => "\u{f0597}",
        (Sky::HeavyRain, _) => "\u{f0596}",
        (Sky::Sleet, _) => "\u{f067f}",
        (Sky::Snow, _) => "\u{f0598}",
        (Sky::HeavySnow, _) => "\u{f0f36}",
        (Sky::Thunder, _) => "\u{f0593}",
        (Sky::Unknown, _) => "\u{f0f2f}",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn grid_covers_every_month() {
        // December 2026 starts on a Tuesday.
        let december = date("2026-12-01");
        assert_eq!(grid_start(december, WeekStart::Sunday), date("2026-11-29"));
        assert_eq!(grid_start(december, WeekStart::Monday), date("2026-11-30"));
        let mut month = date("2024-01-01");
        for _ in 0..60 {
            for start in [WeekStart::Sunday, WeekStart::Monday] {
                let first = grid_start(month, start);
                let end = first + Days::new(WEEKS * 7);
                assert!(first <= month && end >= month + Months::new(1), "{month}");
            }
            month = page(month, 1).unwrap();
        }
    }

    #[test]
    fn pages_across_years() {
        assert_eq!(page(date("2026-12-01"), 1), Some(date("2027-01-01")));
        assert_eq!(page(date("2026-01-01"), -1), Some(date("2025-12-01")));
    }

    #[test]
    fn times_follow_the_clock() {
        assert!(!twelve_hours("%a %b %-d  %H:%M"));
        assert!(twelve_hours("%-I:%M %p"));
        let t = date("2026-12-28").and_hms_opt(16, 5, 0).unwrap();
        assert_eq!((clock(t, false), clock(t, true)), ("16:05".into(), "4:05 PM".into()));
        assert_eq!(hour(t, true), "4 PM");
        assert_eq!(degrees(-0.4), "0°");
    }

    #[test]
    fn old_places_are_dropped() {
        let mut tab = CalendarTab::default();
        let mut cfg = Config::default();
        cfg.weather.location = "Paris".into();
        let _ = tab.show(&cfg);
        assert!(tab.loading);
        cfg.weather.location = "Rome".into();
        let _ = tab.update(Message::Tick, &cfg);
        // The answer for Paris comes too late.
        let _ = tab.update(Message::Loaded(("Paris".into(), Units::Metric), Err("x".into())), &cfg);
        assert!(tab.loading && tab.error.is_none());
        let _ = tab.update(Message::Loaded(("Rome".into(), Units::Metric), Err("x".into())), &cfg);
        assert!(!tab.loading && tab.error.is_some());
        cfg.weather.enabled = false;
        let _ = tab.show(&cfg);
        assert!(!tab.loading);
    }
}
