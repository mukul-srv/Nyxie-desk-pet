//! Bounded read-only lookups. Network content never enters the action planner.

use std::io::Read;
use std::time::Duration;

use serde_json::Value;

const WIKI: &str = "https://en.wikipedia.org";

pub struct Reference {
    pub title: String,
    pub summary: String,
    pub url: String,
}

pub fn lookup(query: &str) -> Result<Reference, String> {
    if !(2..=160).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err("Give me a topic between 2 and 160 characters.".into());
    }
    wikipedia(query).or_else(|error| duckduckgo(query).ok_or(error))
}

fn duckduckgo(query: &str) -> Option<Reference> {
    let response = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .redirects(0)
        .build()
        .get("https://api.duckduckgo.com/")
        .query("q", query)
        .query("format", "json")
        .query("no_html", "1")
        .query("skip_disambig", "1")
        .set("User-Agent", "NyxieDesktop")
        .call()
        .ok()?;
    parse_instant(&serde_json::from_reader(response.into_reader().take(256 * 1024)).ok()?)
}

fn parse_instant(data: &Value) -> Option<Reference> {
    let title = clean_excerpt(data["Heading"].as_str()?, 100);
    let summary = clean_excerpt(data["AbstractText"].as_str()?, 200);
    let url = data["AbstractURL"].as_str()?;
    let safe = url.starts_with("https://") && url.len() <= 500 && !url.chars().any(|c| c.is_control() || c.is_whitespace());
    (!title.is_empty() && !summary.is_empty() && safe)
        .then(|| Reference { title, summary, url: url.to_owned() })
}

fn wikipedia(query: &str) -> Result<Reference, String> {
    let response = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .redirects(0)
        .build()
        .get(&format!("{WIKI}/w/rest.php/v1/search/page"))
        .query("q", query)
        .query("limit", "1")
        .set("Accept", "application/json")
        .set("User-Agent", "NyxieDesktop/0.5.50 (https://github.com/Arpit-oo/bell-deskpet)")
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("Wikipedia returned HTTP {code}. Try opening a web search."),
            ureq::Error::Transport(_) => "I couldn't reach Wikipedia. Check your internet connection or try a browser search.".into(),
        })?;
    let data: Value = serde_json::from_reader(response.into_reader().take(64 * 1024))
        .map_err(|_| "Wikipedia sent a response I couldn't read.")?;
    parse_reference(&data).ok_or_else(|| "I couldn't find a Wikipedia result for that topic.".into())
}

fn parse_reference(data: &Value) -> Option<Reference> {
    let page = data["pages"].as_array()?.first()?;
    let title = clean_excerpt(page["title"].as_str()?, 100);
    let key = page["key"].as_str()?;
    if title.is_empty() || key.is_empty() || key.len() > 500 {
        return None;
    }
    let mut summary = clean_excerpt(page["excerpt"].as_str().or_else(|| page["description"].as_str()).unwrap_or(""), 200);
    if !summary.is_empty() && !summary.ends_with(['.', '?', '!', '…']) {
        if let Some((index, _)) = summary.match_indices(". ").last().filter(|(index, _)| *index >= 75) {
            summary.truncate(index + 1);
        } else {
            summary.push('…');
        }
    }
    Some(Reference {
        title,
        summary,
        url: format!("{WIKI}/wiki/{}", crate::desktop::percent_encode(key)),
    })
}

fn clean_excerpt(text: &str, limit: usize) -> String {
    let mut in_tag = false;
    let plain: String = text.chars().filter(|ch| match ch {
        '<' => { in_tag = true; false }
        '>' => { in_tag = false; false }
        ch => !in_tag && !ch.is_control() && !matches!(ch, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'),
    }).collect();
    plain.replace("&amp;", "&").replace("&quot;", "\"").replace("&#039;", "'")
        .split_whitespace().collect::<Vec<_>>().join(" ").chars().take(limit).collect()
}

#[cfg(test)]
#[test]
fn uses_fixed_source_and_plain_text() {
    let reply = serde_json::json!({"pages":[{"title":"Lunar eclipse","key":"Lunar_eclipse","excerpt":"Light <span class=\"searchmatch\">from</span> the Sun &amp; Earth"}]});
    let article = parse_reference(&reply).unwrap();
    assert_eq!(article.summary, "Light from the Sun & Earth…");
    assert_eq!(article.url, "https://en.wikipedia.org/wiki/Lunar_eclipse");
    let instant = serde_json::json!({"Heading":"Rust","AbstractText":"A language.","AbstractURL":"file:///c:/x"});
    assert!(parse_instant(&instant).is_none(), "only https sources");
}
