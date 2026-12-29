//! Weather from Open-Meteo (free, no key): a place by name, then its
//! current weather and forecast. Nothing is sent but the place.

use super::http;
use crate::config::Units;
use chrono::{NaiveDate, NaiveDateTime};
use serde::Deserialize;
use serde::de::DeserializeOwned;

const PLACES: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";
const MAX_BYTES: usize = 1 << 20;
/// Today and the days after it.
const DAYS: &str = "6";

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub place: Place,
    pub now: Now,
    /// From the next hour on.
    pub hours: Vec<Hour>,
    /// From today on.
    pub days: Vec<Day>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub temperature: f64,
    pub feels_like: f64,
    /// Percent.
    pub humidity: f64,
    pub wind: f64,
    pub sky: Sky,
    pub day: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hour {
    pub at: NaiveDateTime,
    pub temperature: f64,
    /// Chance of rain or snow, percent.
    pub rain: Option<f64>,
    pub sky: Sky,
    pub day: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    pub date: NaiveDate,
    pub high: f64,
    pub low: f64,
    pub rain: Option<f64>,
    pub sky: Sky,
    pub sunrise: Option<NaiveDateTime>,
    pub sunset: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sky {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    HeavyRain,
    Sleet,
    Snow,
    HeavySnow,
    Thunder,
    Unknown,
}

impl Sky {
    /// From a WMO weather code.
    fn from_code(code: u8) -> Self {
        match code {
            0 | 1 => Sky::Clear,
            2 => Sky::PartlyCloudy,
            3 => Sky::Cloudy,
            45 | 48 => Sky::Fog,
            51 | 53 | 55 => Sky::Drizzle,
            61 | 63 | 80 | 81 => Sky::Rain,
            65 | 82 => Sky::HeavyRain,
            56 | 57 | 66 | 67 => Sky::Sleet,
            71 | 73 | 77 | 85 => Sky::Snow,
            75 | 86 => Sky::HeavySnow,
            95..=99 => Sky::Thunder,
            _ => Sky::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sky::Clear => "Clear",
            Sky::PartlyCloudy => "Partly cloudy",
            Sky::Cloudy => "Cloudy",
            Sky::Fog => "Fog",
            Sky::Drizzle => "Drizzle",
            Sky::Rain => "Rain",
            Sky::HeavyRain => "Heavy rain",
            Sky::Sleet => "Freezing rain",
            Sky::Snow => "Snow",
            Sky::HeavySnow => "Heavy snow",
            Sky::Thunder => "Thunderstorm",
            Sky::Unknown => "–",
        }
    }
}

/// The weather at `location` ("" for the timezone's city). `known` saves
/// looking the place up again.
pub async fn load(location: String, units: Units, known: Option<Place>) -> Result<Weather, String> {
    let place = match known {
        Some(place) => place,
        None => find(&location).await?,
    };
    let (temperature, wind) = match units {
        Units::Metric => ("celsius", "kmh"),
        Units::Imperial => ("fahrenheit", "mph"),
    };
    let query = [
        ("latitude", &*place.latitude.to_string()),
        ("longitude", &*place.longitude.to_string()),
        (
            "current",
            "temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day",
        ),
        ("hourly", "temperature_2m,precipitation_probability,weather_code,is_day"),
        (
            "daily",
            "temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code,sunrise,sunset",
        ),
        ("timezone", "auto"),
        ("forecast_days", DAYS),
        ("temperature_unit", temperature),
        ("wind_speed_unit", wind),
    ];
    let reply: Reply = json(FORECAST, &query).await?;
    reply.weather(place).ok_or_else(|| "incomplete forecast".into())
}

async fn json<T: DeserializeOwned>(url: &str, query: &[(&str, &str)]) -> Result<T, String> {
    let body = http::get(url, query, MAX_BYTES).await?;
    serde_json::from_slice(&body).map_err(|e| format!("unexpected reply: {e}"))
}

async fn find(location: &str) -> Result<Place, String> {
    let location = match location.trim() {
        "" => timezone_city().ok_or("set weather.location in the config")?,
        l => l.to_owned(),
    };
    if let Some(place) = coordinates(&location) {
        return Ok(place);
    }
    // The search only knows names; "Vancouver, Washington" is narrowed here.
    let (name, region) = location.split_once(',').unwrap_or((&location, ""));
    let query = [("name", name.trim()), ("count", "20"), ("language", "en")];
    let found: Places = json(PLACES, &query).await?;
    found
        .pick(region)
        .ok_or_else(|| format!("no place called “{location}”"))
}

/// "49.28, -123.12"
fn coordinates(location: &str) -> Option<Place> {
    let (latitude, longitude) = location.split_once(',')?;
    let (latitude, longitude): (f64, f64) = (latitude.trim().parse().ok()?, longitude.trim().parse().ok()?);
    let valid = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
    valid.then(|| Place {
        name: location.to_owned(),
        latitude,
        longitude,
    })
}

fn timezone_city() -> Option<String> {
    let zone = std::env::var("TZ").ok().filter(|z| z.contains('/'));
    let link = || Some(std::fs::read_link("/etc/localtime").ok()?.to_str()?.to_owned());
    city_of(&zone.or_else(link)?)
}

/// "/etc/zoneinfo/America/New_York" → "New York"; `None` for "UTC" etc.
fn city_of(zone: &str) -> Option<String> {
    let zone = zone.rsplit("zoneinfo/").next()?;
    let (area, city) = zone.trim_start_matches(':').rsplit_once('/')?;
    (area != "Etc").then(|| city.replace('_', " "))
}

#[derive(Deserialize)]
struct Places {
    /// Missing when nothing matches.
    #[serde(default)]
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct Found {
    name: String,
    latitude: f64,
    longitude: f64,
    admin1: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
}

impl Places {
    /// The best match, in `region` (a province, country or its code).
    fn pick(self, region: &str) -> Option<Place> {
        let region = region.trim();
        let within = |f: &Found| {
            region.is_empty()
                || [&f.admin1, &f.country, &f.country_code]
                    .into_iter()
                    .flatten()
                    .any(|r| r.eq_ignore_ascii_case(region))
        };
        self.results.into_iter().find(within).map(|f| Place {
            name: match f.admin1.or(f.country) {
                Some(area) if area != f.name => format!("{}, {area}", f.name),
                _ => f.name,
            },
            latitude: f.latitude,
            longitude: f.longitude,
        })
    }
}

/// Open-Meteo's reply: one list per value, all in the same order.
#[derive(Deserialize)]
struct Reply {
    current: Current,
    hourly: Hourly,
    daily: Daily,
}

#[derive(Deserialize)]
struct Current {
    time: String,
    temperature_2m: f64,
    apparent_temperature: f64,
    relative_humidity_2m: f64,
    wind_speed_10m: f64,
    weather_code: u8,
    is_day: u8,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    precipitation_probability: Vec<Option<f64>>,
    weather_code: Vec<Option<u8>>,
    is_day: Vec<Option<u8>>,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<String>,
    temperature_2m_max: Vec<Option<f64>>,
    temperature_2m_min: Vec<Option<f64>>,
    precipitation_probability_max: Vec<Option<f64>>,
    weather_code: Vec<Option<u8>>,
    sunrise: Vec<Option<String>>,
    sunset: Vec<Option<String>>,
}

fn time(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()
}

fn at<T: Clone>(list: &[Option<T>], i: usize) -> Option<T> {
    list.get(i).cloned().flatten()
}

fn sky(codes: &[Option<u8>], i: usize) -> Sky {
    at(codes, i).map_or(Sky::Unknown, Sky::from_code)
}

impl Reply {
    fn weather(self, place: Place) -> Option<Weather> {
        let (c, h, d) = (self.current, self.hourly, self.daily);
        let now = time(&c.time)?;
        // Hours and days with a hole in them are left out.
        let hours = h.time.iter().enumerate().filter_map(|(i, t)| {
            Some(Hour {
                at: time(t).filter(|t| *t > now)?,
                temperature: at(&h.temperature_2m, i)?,
                rain: at(&h.precipitation_probability, i),
                sky: sky(&h.weather_code, i),
                day: at(&h.is_day, i) != Some(0),
            })
        });
        let days = d.time.iter().enumerate().filter_map(|(i, t)| {
            Some(Day {
                date: t.parse().ok()?,
                high: at(&d.temperature_2m_max, i)?,
                low: at(&d.temperature_2m_min, i)?,
                rain: at(&d.precipitation_probability_max, i),
                sky: sky(&d.weather_code, i),
                sunrise: at(&d.sunrise, i).and_then(|t| time(&t)),
                sunset: at(&d.sunset, i).and_then(|t| time(&t)),
            })
        });
        Some(Weather {
            place,
            now: Now {
                temperature: c.temperature_2m,
                feels_like: c.apparent_temperature,
                humidity: c.relative_humidity_2m,
                wind: c.wind_speed_10m,
                sky: Sky::from_code(c.weather_code),
                day: c.is_day != 0,
            },
            hours: hours.collect(),
            days: days.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_from_timezones() {
        assert_eq!(city_of("/etc/zoneinfo/America/New_York").as_deref(), Some("New York"));
        assert_eq!(
            city_of("../usr/share/zoneinfo/America/Argentina/Ushuaia").as_deref(),
            Some("Ushuaia")
        );
        assert_eq!(city_of("Europe/Paris").as_deref(), Some("Paris"));
        assert_eq!(city_of("/usr/share/zoneinfo/UTC"), None);
        assert_eq!(city_of("Etc/GMT+7"), None);
    }

    #[test]
    fn reads_coordinates() {
        let place = coordinates("49.28, -123.12").unwrap();
        assert_eq!((place.latitude, place.longitude), (49.28, -123.12));
        assert_eq!(coordinates("Paris, France"), None);
        assert_eq!(coordinates("123, 45"), None);
    }

    #[test]
    fn picks_the_place_in_the_region() {
        let places = || -> Places {
            serde_json::from_str(
                r#"{"results":[
                {"name":"Paris","latitude":48.8,"longitude":2.3,"admin1":"Île-de-France","country":"France","country_code":"FR"},
                {"name":"Paris","latitude":33.6,"longitude":-95.5,"admin1":"Texas","country":"United States","country_code":"US"}]}"#,
            )
            .unwrap()
        };
        assert_eq!(places().pick("").unwrap().latitude, 48.8);
        assert_eq!(places().pick(" texas").unwrap().name, "Paris, Texas");
        assert_eq!(places().pick("us").unwrap().latitude, 33.6);
        assert_eq!(places().pick("Spain"), None);
        let none: Places = serde_json::from_str(r#"{"generationtime_ms":0.5}"#).unwrap();
        assert_eq!(none.pick(""), None);
    }

    #[test]
    fn reads_a_forecast() {
        let reply: Reply = serde_json::from_str(
            r#"{"latitude":1.0,"current":{"time":"2026-12-28T22:15","interval":900,"temperature_2m":4.6,
                "apparent_temperature":1.2,"relative_humidity_2m":87,"wind_speed_10m":11.2,"weather_code":61,"is_day":0},
            "hourly":{"time":["2026-12-28T22:00","2026-12-28T23:00","2026-12-29T00:00","2026-12-29T01:00"],
                "temperature_2m":[4.6,4.1,null,3.0],"precipitation_probability":[90,80,70,null],
                "weather_code":[61,3,3,0],"is_day":[0,0,0,0]},
            "daily":{"time":["2026-12-28","2026-12-29"],"temperature_2m_max":[6.0,7.5],"temperature_2m_min":[1.0,-0.4],
                "precipitation_probability_max":[95,null],"weather_code":[63,75],
                "sunrise":["2026-12-28T08:07",null],"sunset":["2026-12-28T16:20",null]}}"#,
        )
        .unwrap();
        let w = reply.weather(coordinates("1,2").unwrap()).unwrap();
        assert_eq!((w.now.sky, w.now.day), (Sky::Rain, false));
        // Past hours and ones without a temperature are left out.
        let hours: Vec<_> = w.hours.iter().map(|h| (h.temperature, h.rain)).collect();
        assert_eq!(hours, [(4.1, Some(80.0)), (3.0, None)]);
        assert_eq!(w.days[1].sky, Sky::HeavySnow);
        assert_eq!(w.days[0].sunset, time("2026-12-28T16:20"));
        assert_eq!(w.days[1].sunrise, None);
    }
}
