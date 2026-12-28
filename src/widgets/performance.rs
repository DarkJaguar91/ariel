use crate::config::Config;
use crate::format;
use crate::services::performance::{self, CpuTimes};
use crate::theme;
use iced::widget::mouse_area;
use iced::{Element, Subscription, time};
use std::path::PathBuf;
use std::time::Duration;

pub struct Performance {
    last_cpu: Option<CpuTimes>,
    cpu: Option<f64>,
    memory: Option<f64>,
    temp: Option<f64>,
    /// Resolved hwmon file, and the configured sensor name it was found for.
    sensor: Option<(Option<String>, Option<PathBuf>)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    /// Clicked; the app opens the control center's performance tab.
    Clicked,
}

impl Performance {
    pub fn new() -> Self {
        Self {
            last_cpu: CpuTimes::read(),
            cpu: None,
            memory: None,
            temp: None,
            sensor: None,
        }
    }

    pub fn subscription(&self, cfg: &Config) -> Subscription<Message> {
        time::every(Duration::from_secs(cfg.performance.interval.max(1))).map(|_| Message::Tick)
    }

    pub fn update(&mut self, message: Message, cfg: &Config) {
        match message {
            Message::Tick => {
                let now = CpuTimes::read();
                if let (Some(now), Some(last)) = (now, self.last_cpu) {
                    self.cpu = Some(now.usage_since(last));
                }
                self.last_cpu = now;
                self.memory = performance::memory_percent();

                let wanted = &cfg.performance.sensor;
                if self.sensor.as_ref().is_none_or(|(name, _)| name != wanted) {
                    self.sensor = Some((wanted.clone(), performance::find_sensor(wanted.as_deref())));
                }
                self.temp = self
                    .sensor
                    .as_ref()
                    .and_then(|(_, path)| path.as_ref())
                    .and_then(performance::read_temperature);
            }
            Message::Clicked => {}
        }
    }

    pub fn view(&self, cfg: &Config) -> Option<Element<'_, Message>> {
        let show = |v: Option<f64>| v.map_or_else(|| "–".to_owned(), |v| format!("{v:.0}"));
        let (cpu, memory, temp) = (show(self.cpu), show(self.memory), show(self.temp));
        let text = format::fill(
            &cfg.performance.format,
            &[("cpu", &cpu), ("memory", &memory), ("temp", &temp)],
        );
        Some(mouse_area(theme::label(text, cfg)).on_press(Message::Clicked).into())
    }
}
