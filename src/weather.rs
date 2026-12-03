use serde_json::Value;
use std::{
    fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

const YANDEX_WEATHER: &str = "https://yandex.ru/pogoda/ru";
pub(crate) const DEFAULT_CITY: &str = "Тамбов";
use crate::widgets::Settings;
const RETRY: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, PartialEq)]
pub struct Weather {
    pub temperature: String,
    pub condition: String,
    pub icon: &'static str,
    pub tooltip: String,
    pub yandex_url: String,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            temperature: "— °C".into(),
            condition: crate::language::pick("Loading…", "Загрузка…").into(),
            icon: "☁",
            tooltip: crate::language::pick("Fetching weather…", "Получение погоды…").into(),
            yandex_url: YANDEX_WEATHER.into(),
        }
    }
}

pub(crate) fn parse_city(raw: &str) -> Option<&str> {
    raw.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
}

fn city_name() -> String {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("TaskbarKit/weather-city.txt"));
    if let Some(path) = path {
        match fs::read_to_string(&path) {
            Ok(raw) => {
                if let Some(city) = parse_city(&raw) {
                    return city.to_owned();
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(dir) = path.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                if let Ok(mut f) = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                {
                    use std::io::Write;
                    let _ = writeln!(f, "{DEFAULT_CITY}");
                }
            }
            Err(_) => (),
        }
    }
    DEFAULT_CITY.into()
}

fn get(url: &str) -> Option<String> {
    let curl = PathBuf::from(std::env::var_os("SystemRoot")?).join("System32/curl.exe");
    let out = Command::new(curl)
        .args([
            "-q",
            "--fail",
            "--silent",
            "--compressed",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
            "8388608",
            "--",
            url,
        ])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

struct Place {
    latitude: f64,
    longitude: f64,
}
impl Place {
    fn find(city: &str) -> Option<Self> {
        let encoded: String = city.bytes().map(|b| format!("%{b:02X}")).collect();
        let data = get(&format!(
            "https://geocoding-api.open-meteo.com/v1/search?name={encoded}&count=1&language=ru"
        ))?;
        let data: Value = serde_json::from_str(&data).ok()?;
        let place = data["results"].get(0)?;
        Some(Self {
            latitude: place["latitude"].as_f64()?,
            longitude: place["longitude"].as_f64()?,
        })
    }

    fn url(&self) -> String {
        format!(
            "{YANDEX_WEATHER}?lat={}&lon={}",
            self.latitude, self.longitude
        )
    }
}

fn icon(condition: &str, night: bool) -> &'static str {
    let s = condition.to_lowercase();
    if s.contains("гроз") {
        "⛈"
    } else if s.contains("снег") || s.contains("снеж") || s.contains("метел") || s.contains("град")
    {
        "🌨"
    } else if ["дожд", "лив", "морос", "осадки"]
        .iter()
        .any(|k| s.contains(k))
    {
        "🌧"
    } else if ["туман", "дым", "мгл"].iter().any(|k| s.contains(k)) {
        "🌫"
    } else if s.contains("прояснен") || s.contains("малооблач") || s.contains("перемен")
    {
        if night { "☁" } else { "⛅" }
    } else if s.contains("ясно") || s.contains("ясн") || s.contains("солнеч") {
        if night { "☾" } else { "☀" }
    } else {
        "☁"
    }
}

// Yandex publishes the current observation as a question and answer in JSON-LD.
fn yandex(html: &str) -> Option<(i32, String, bool)> {
    for chunk in html.split("application/ld+json").skip(1) {
        let Some((_, body)) = chunk.split_once('>') else {
            continue;
        };
        let Some((json, _)) = body.split_once("</script>") else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        let Some(questions) = value["mainEntity"].as_array() else {
            continue;
        };
        for q in questions {
            let question = q["name"].as_str().unwrap_or("").replace('\u{a0}', " ");
            let Some(location) = question
                .strip_prefix("Какая погода ")
                .and_then(|s| s.strip_suffix('?'))
            else {
                continue;
            };
            let answer = q["acceptedAnswer"]["text"].as_str()?.replace('\u{a0}', " ");
            let rest = answer.strip_prefix(&format!("Сейчас {location} "))?;
            let (condition, after) = rest.split_once(", температура воздуха ")?;
            let temperature: i32 = after
                .split_once('°')?
                .0
                .trim()
                .replace('−', "-")
                .parse()
                .ok()?;
            if !(-100..=70).contains(&temperature)
                || condition.is_empty()
                || condition.chars().count() > 80
            {
                return None;
            }
            let mut letters = condition.chars();
            let condition = letters.next()?.to_uppercase().collect::<String>() + letters.as_str();
            let night = html
                .split_once("AppFactTemperature_value")
                .and_then(|(before, _)| before.rsplit_once("/characters/"))
                .is_some_and(|(_, path)| {
                    path.starts_with("skc_n.")
                        || path.starts_with("bkn_n.")
                        || path.starts_with("few_n.")
                });
            return Some((temperature, condition, night));
        }
    }
    None
}

fn open_meteo(json: &str) -> Option<(i32, String, bool)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let now = &v["current"];
    let t = now["temperature_2m"].as_f64()?;
    if !(-100.0..=70.0).contains(&t) {
        return None;
    }
    let condition = match now["weather_code"].as_u64()? {
        0 => "Ясно",
        1 => "Преимущественно ясно",
        2 => "Переменная облачность",
        3 => "Пасмурно",
        45 | 48 => "Туман",
        51 | 53 | 55 => "Морось",
        56 | 57 => "Ледяная морось",
        61 => "Небольшой дождь",
        63 => "Дождь",
        65 => "Сильный дождь",
        66 | 67 => "Ледяной дождь",
        71 => "Небольшой снег",
        73 => "Снег",
        75 => "Сильный снег",
        77 => "Снежные зёрна",
        80..=82 => "Ливневый дождь",
        85 | 86 => "Снегопад",
        95 => "Гроза",
        96 | 99 => "Гроза с градом",
        _ => return None,
    };
    Some((
        t.round() as i32,
        condition.into(),
        now["is_day"].as_u64()? == 0,
    ))
}
fn english_condition(condition: &str) -> &'static str {
    match condition.to_lowercase().as_str() {
        "ясно" => "Clear",
        "преимущественно ясно" => "Mostly clear",
        "малооблачно" | "переменная облачность" => "Partly cloudy",
        "облачно с прояснениями" => "Cloudy with sunny spells",
        "облачно" => "Cloudy",
        "пасмурно" => "Overcast",
        "туман" => "Fog",
        "морось" => "Drizzle",
        "ледяная морось" => "Freezing drizzle",
        "слабый дождь" | "небольшой дождь" => "Light rain",
        "дождь" => "Rain",
        "сильный дождь" => "Heavy rain",
        "ледяной дождь" => "Freezing rain",
        "дождь со снегом" | "мокрый снег" => "Sleet",
        "слабый снег" | "небольшой снег" => "Light snow",
        "снег" => "Snow",
        "сильный снег" => "Heavy snow",
        "снежные зёрна" => "Snow grains",
        "ливневый дождь" | "ливень" => "Rain showers",
        "снегопад" => "Snow showers",
        "гроза" => "Thunderstorm",
        "гроза с градом" => "Thunderstorm with hail",
        _ => match icon(condition, false) {
            "⛈" => "Thunderstorm",
            "🌨" => "Snow or ice",
            "🌧" => "Rain",
            "🌫" => "Low visibility",
            "⛅" => "Partly cloudy",
            "☀" => "Clear",
            _ => "Current conditions",
        },
    }
}

fn forecast(city: &str, place: &Place, provider: &str) -> Option<Weather> {
    let yandex_url = place.url();
    let (source, (t, condition, night)) = if provider == "open-meteo" {
        let api = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code,is_day",
            place.latitude, place.longitude
        );
        ("Open-Meteo", open_meteo(&get(&api)?)?)
    } else {
        (
            crate::language::pick("Yandex Weather", "Яндекс Погода"),
            yandex(&get(&yandex_url)?)?,
        )
    };
    let temperature = if t < 0 {
        format!("−{} °C", -t)
    } else {
        format!("{t} °C")
    };
    let icon = icon(&condition, night);
    let condition = if crate::language::is_russian() {
        condition
    } else {
        english_condition(&condition).to_owned()
    };
    Some(Weather {
        icon,
        tooltip: format!("{city} · {temperature} · {condition}\n{source}"),
        temperature,
        condition,
        yandex_url,
    })
}

pub fn run(
    provider: &'static str,
    refresh: Receiver<()>,
    mut publish: impl FnMut(&'static str, Weather) -> bool,
) {
    let mut city = String::new();
    let mut place = None;
    let mut locale = crate::language::pick("en", "ru");
    let mut previous: Option<(Instant, Weather)> = None;
    loop {
        let Some(minutes) = Settings::load().weather_interval(provider) else {
            if refresh.recv().is_err() {
                break;
            }
            continue;
        };
        let requested = city_name();
        let next_locale = crate::language::pick("en", "ru");
        if requested != city || locale != next_locale {
            locale = next_locale;
            city = requested;
            place = None;
            previous = None;
        }
        if place.is_none() {
            place = Place::find(&city)
        }
        let current = place.as_ref().and_then(|p| forecast(&city, p, provider));
        let delay = if current.is_some() {
            Duration::from_secs(minutes * 60)
        } else {
            RETRY
        };
        let shown = if let Some(w) = current {
            previous = Some((Instant::now(), w.clone()));
            w
        } else if let Some((_, w)) = previous
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(3600))
        {
            let mut w = w.clone();
            w.tooltip.push_str(crate::language::pick(
                "\nRefresh failed",
                "\nНе удалось обновить",
            ));
            w
        } else {
            Weather {
                condition: crate::language::pick("No data", "Нет данных").into(),
                tooltip: format!(
                    "{city} · {}",
                    crate::language::pick("Weather unavailable", "Погода недоступна")
                ),
                yandex_url: place
                    .as_ref()
                    .map(Place::url)
                    .unwrap_or_else(|| YANDEX_WEATHER.into()),
                ..Default::default()
            }
        };
        if !publish(provider, shown)
            || matches!(
                refresh.recv_timeout(delay),
                Err(RecvTimeoutError::Disconnected)
            )
        {
            break;
        }
        while refresh.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_open_meteo_weather_uses_wmo_and_local_daylight() {
        let json = r#"{"current":{"weather_code":0,"is_day":0,"temperature_2m":-4.5}}"#;
        assert_eq!(open_meteo(json), Some((-5, "Ясно".into(), true)));
        assert!(open_meteo(r#"{"current":{"temperature_2m":null}}"#).is_none());
    }
    #[test]
    fn uses_actual_temperature_not_feels_like_or_forecast() {
        let page = r#"<script type="application/ld+json">{"mainEntity":[{"name":"Какая погода в Тамбове?","acceptedAnswer":{"text":"Сейчас в Тамбове облачно с прояснениями, температура воздуха −5°, ощущается как −10°. Завтра снег."}}]}</script>"#;
        assert_eq!(
            yandex(page),
            Some((-5, "Облачно с прояснениями".into(), false))
        );
        assert_eq!(yandex("нет погоды"), None);
        assert_eq!(icon("Слабый снег", false), "🌨");
    }
}
