//! Direct answers for weather, news and scores. Only an explicit question
//! sends anything out: the city to Open-Meteo, the topic to Google News.

use std::io::Read;
use std::time::Duration;

use serde_json::Value;

#[derive(Debug, PartialEq)]
pub enum Ask {
    Weather { city: Option<String>, tomorrow: bool },
    News(Option<String>),
    City(String),
}

pub fn parse(request: &str) -> Option<Ask> {
    let body = crate::intent::command_body_raw(request).trim().trim_end_matches(['?', '.', '!']);
    let lower = body.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.len() > 14 {
        return None;
    }
    if let Some(city) = lower.strip_prefix("my city is ").or_else(|| lower.strip_prefix("set my city to ")) {
        return (!city.is_empty()).then(|| Ask::City(body[body.len() - city.len()..].to_string()));
    }
    let asks = matches!(
        words.first().copied(),
        Some("what" | "what's" | "whats" | "how" | "how's" | "hows" | "will" | "is" | "do" | "tell" | "show" | "check" | "any" | "who" | "give" | "weather" | "news" | "latest" | "today's" | "score" | "headlines")
    );
    if !asks {
        return None;
    }
    let has = |w: &str| words.contains(&w);
    let tomorrow = has("tomorrow");
    // The topic or city after the last "in", "for", "about", "on" or "of".
    let tail = |joiners: &[&str]| {
        joiners
            .iter()
            .filter_map(|j| lower.rfind(j).map(|at| at + j.len()))
            .max()
            .map(|at| {
                let mut value = body[at..].trim();
                for end in [" today", " tomorrow", " right now", " now"] {
                    if value.to_ascii_lowercase().ends_with(end) {
                        value = value[..value.len() - end.len()].trim();
                    }
                }
                value.to_string()
            })
            .filter(|value| {
                !value.is_empty()
                    && !matches!(value.to_ascii_lowercase().as_str(), "today" | "tomorrow" | "now" | "me" | "the day")
            })
    };
    if has("weather") || has("umbrella") || has("rain") || (has("temperature") && (has("outside") || has("in"))) {
        return Some(Ask::Weather { city: tail(&[" in ", " at ", " for "]), tomorrow });
    }
    if has("news") || has("headlines") {
        let topic = tail(&[" about ", " on ", " from ", " in "]).or_else(|| {
            // "cricket news", "tech headlines"
            let at = words.iter().position(|w| matches!(*w, "news" | "headlines"))?;
            let before = *words.get(at.checked_sub(1)?)?;
            (!matches!(before, "the" | "any" | "latest" | "today's" | "todays" | "me" | "some" | "top" | "my" | "is" | "what's" | "whats"))
                .then(|| before.to_string())
        });
        return Some(Ask::News(topic));
    }
    if has("score") || lower.starts_with("who won ") {
        let what: Vec<&str> = words
            .iter()
            .copied()
            .filter(|w| !matches!(*w, "what" | "what's" | "whats" | "is" | "the" | "tell" | "me" | "check" | "show" | "of" | "score" | "who" | "won" | "how's"))
            .collect();
        return (!what.is_empty()).then(|| Ask::News(Some(format!("{} score", what.join(" ")))));
    }
    None
}

fn get(url: &str, query: &[(&str, &str)]) -> Result<String, String> {
    let mut request = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .redirects(0)
        .build()
        .get(url)
        .set("User-Agent", "NyxieDesktop");
    for (key, value) in query {
        request = request.query(key, value);
    }
    let response = request.call().map_err(|_| "I couldn't reach the internet for that.")?;
    let mut text = String::new();
    response
        .into_reader()
        .take(512 * 1024)
        .read_to_string(&mut text)
        .map_err(|_| "I couldn't read that answer.")?;
    Ok(text)
}

fn sky(code: i64) -> &'static str {
    match code {
        0 => "clear",
        1 | 2 => "partly cloudy",
        3 => "overcast",
        45 | 48 => "foggy",
        51..=57 => "drizzling",
        61..=67 | 80..=82 => "rainy",
        71..=77 | 85 | 86 => "snowy",
        95..=99 => "stormy",
        _ => "mixed",
    }
}

fn describe(place: &str, data: &Value, tomorrow: bool) -> Option<String> {
    let daily = &data["daily"];
    let day = usize::from(tomorrow);
    let high = daily["temperature_2m_max"][day].as_f64()?.round();
    let low = daily["temperature_2m_min"][day].as_f64()?.round();
    let rain = daily["precipitation_probability_max"][day].as_f64().unwrap_or(0.0).round();
    if tomorrow {
        let sky = sky(daily["weather_code"][day].as_i64()?);
        return Some(format!("{place} tomorrow: {sky}, {low} to {high}°C, {rain}% chance of rain."));
    }
    let now = &data["current"];
    Some(format!(
        "{place} now: {}°C and {}, feels like {}°C. Today {low} to {high}°C, {rain}% chance of rain.",
        now["temperature_2m"].as_f64()?.round(),
        sky(now["weather_code"].as_i64()?),
        now["apparent_temperature"].as_f64()?.round(),
    ))
}

pub fn weather(city: &str, tomorrow: bool) -> Result<String, String> {
    if city.chars().count() > 80 || city.chars().any(char::is_control) {
        return Err("Give me a city name.".into());
    }
    let found: Value = serde_json::from_str(&get(
        "https://geocoding-api.open-meteo.com/v1/search",
        &[("name", city), ("count", "1")],
    )?)
    .map_err(|_| "I couldn't read that answer.")?;
    let place = &found["results"][0];
    let (Some(lat), Some(lon), Some(name)) = (place["latitude"].as_f64(), place["longitude"].as_f64(), place["name"].as_str()) else {
        return Err(format!("I couldn't find a place called {city}."));
    };
    let forecast: Value = serde_json::from_str(&get(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", &lat.to_string()),
            ("longitude", &lon.to_string()),
            ("current", "temperature_2m,apparent_temperature,weather_code"),
            ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
            ("timezone", "auto"),
            ("forecast_days", "2"),
        ],
    )?)
    .map_err(|_| "I couldn't read that answer.")?;
    describe(name, &forecast, tomorrow).ok_or_else(|| "The forecast came back incomplete.".into())
}

fn titles(rss: &str, limit: usize) -> Vec<String> {
    rss.split("<item>")
        .skip(1)
        .filter_map(|item| item.split_once("<title>")?.1.split_once("</title>").map(|(t, _)| t))
        .map(|t| {
            let t = t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&");
            t.chars().filter(|c| !c.is_control()).take(150).collect::<String>()
        })
        .take(limit)
        .collect()
}

/// Latest headlines, and the page listing them.
pub fn news(topic: Option<&str>) -> Result<(Vec<String>, String), String> {
    let region = [("hl", "en-IN"), ("gl", "IN"), ("ceid", "IN:en")];
    let (rss, page) = match topic {
        Some(topic) => {
            if topic.chars().count() > 100 {
                return Err("Give me a shorter topic.".into());
            }
            let mut query = region.to_vec();
            query.push(("q", topic));
            (
                get("https://news.google.com/rss/search", &query)?,
                format!("https://news.google.com/search?q={}", crate::desktop::percent_encode(topic)),
            )
        }
        None => (get("https://news.google.com/rss", &region)?, "https://news.google.com/".into()),
    };
    let found = titles(&rss, 3);
    if found.is_empty() {
        return Err("I didn't find any headlines for that.".into());
    }
    Ok((found, page))
}

#[cfg(test)]
#[test]
fn reads_weather_news_and_score_questions() {
    let weather = |city: Option<&str>, tomorrow| Some(Ask::Weather { city: city.map(Into::into), tomorrow });
    assert_eq!(parse("what's the weather in New Delhi?"), weather(Some("New Delhi"), false));
    assert_eq!(parse("will it rain tomorrow"), weather(None, true));
    assert_eq!(parse("how's the weather today"), weather(None, false));
    assert_eq!(parse("tell me the news about space"), Some(Ask::News(Some("space".into()))));
    assert_eq!(parse("any cricket news"), Some(Ask::News(Some("cricket".into()))));
    assert_eq!(parse("what's the news"), Some(Ask::News(None)));
    assert_eq!(parse("what's the score of India vs Australia"), Some(Ask::News(Some("india vs australia score".into()))));
    assert_eq!(parse("my city is Pune"), Some(Ask::City("Pune".into())));
    assert_eq!(parse("remind me to check the weather"), None);
    assert_eq!(parse("what is a rainbow"), None);
    let data = serde_json::json!({"current":{"temperature_2m":21.3,"apparent_temperature":20.2,"weather_code":0},"daily":{"weather_code":[3,61],"temperature_2m_max":[22.1,23.0],"temperature_2m_min":[12.0,13.0],"precipitation_probability_max":[0,80]}});
    assert_eq!(describe("Pune", &data, true).unwrap(), "Pune tomorrow: rainy, 13 to 23°C, 80% chance of rain.");
    assert_eq!(titles("<title>Feed</title><item><title>A &amp; B</title></item>", 3), ["A & B"]);
}
