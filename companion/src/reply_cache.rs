//! Local cache for self-contained knowledge answers. No conversation history or actions.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_ENTRIES: usize = 160;
const MAX_TOOL_PHRASES: usize = 64;
const TTL: u64 = 7 * 24 * 60 * 60;
const VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
struct Entry {
    text: String,
    saved_at: u64,
}

#[derive(Default)]
struct Cache {
    entries: BTreeMap<String, Entry>,
    tool_phrases: Vec<crate::tool_phrase::ToolPhrase>,
    generation: u64,
}

#[derive(Serialize, Deserialize)]
struct FileData {
    version: u8,
    entries: BTreeMap<String, Entry>,
    #[serde(default)]
    tool_phrases: Vec<crate::tool_phrase::ToolPhrase>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::load()));

fn path() -> PathBuf {
    crate::store::path().with_file_name("reply-cache.json")
}

impl Cache {
    fn load() -> Self {
        let path = path();
        let data = std::fs::metadata(&path)
            .ok()
            .filter(|info| info.len() <= 512 * 1024)
            .and_then(|_| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<FileData>(&bytes).ok())
            .filter(|data| data.version == VERSION);
        let Some(data) = data else {
            return Self::default();
        };
        let mut cache = Self {
            entries: data.entries,
            tool_phrases: data.tool_phrases,
            generation: 0,
        };
        cache.tool_phrases.truncate(MAX_TOOL_PHRASES);
        cache.prune(crate::server::unix_now());
        cache
    }

    fn prune(&mut self, now: u64) {
        self.entries
            .retain(|_, entry| now.saturating_sub(entry.saved_at) < TTL);
        while self.entries.len() > MAX_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.saved_at)
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest {
                self.entries.remove(&key);
            }
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let path = path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        let mut file = std::fs::File::create(&temp)?;
        #[derive(Serialize)]
        struct BorrowedData<'a> {
            version: u8,
            entries: &'a BTreeMap<String, Entry>,
            tool_phrases: &'a [crate::tool_phrase::ToolPhrase],
        }
        serde_json::to_writer(
            &mut file,
            &BorrowedData {
                version: VERSION,
                entries: &self.entries,
                tool_phrases: &self.tool_phrases,
            },
        )
        .map_err(std::io::Error::other)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(temp, path)
    }
}

pub fn key(text: &str, hinglish: bool) -> Option<String> {
    let body = crate::intent::command_body_raw(text)
        .trim()
        .trim_end_matches(['?', '.', '!']);
    if body.is_empty()
        || body.len() > 220
        || !body
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '’'))
    {
        return None;
    }
    let question = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let topic = [
        "what is ",
        "what are ",
        "why is ",
        "why does ",
        "how does ",
        "define ",
        "explain ",
        "what's the difference between ",
        "difference between ",
    ]
    .iter()
    .find_map(|prefix| question.strip_prefix(prefix))?;
    let words = topic
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    // Keep stateful, ambiguous, personal, time-sensitive and high-stakes
    // questions in the normal assistant path.
    if topic.is_empty()
        || words.into_iter().any(|word| {
            matches!(
                word,
                "i" | "me"
                    | "we"
                    | "my"
                    | "our"
                    | "mine"
                    | "you"
                    | "your"
                    | "it"
                    | "this"
                    | "that"
                    | "these"
                    | "those"
                    | "here"
                    | "there"
                    | "latest"
                    | "current"
                    | "currently"
                    | "today"
                    | "tomorrow"
                    | "yesterday"
                    | "now"
                    | "recent"
                    | "live"
                    | "time"
                    | "weather"
                    | "news"
                    | "notification"
                    | "notifications"
                    | "email"
                    | "emails"
                    | "file"
                    | "files"
                    | "folder"
                    | "tasks"
                    | "reminder"
                    | "reminders"
                    | "calendar"
                    | "schedule"
                    | "price"
                    | "prices"
                    | "stock"
                    | "market"
                    | "rate"
                    | "version"
                    | "release"
                    | "treatment"
                    | "drug"
                    | "dose"
                    | "dosage"
                    | "legal"
                    | "tax"
                    | "open"
                    | "launch"
                    | "send"
                    | "delete"
                    | "approve"
                    | "reply"
                    | "type"
                    | "scroll"
                    | "download"
            )
        })
    {
        return None;
    }
    Some(format!(
        "{}:{question}",
        if hinglish { "hinglish" } else { "english" }
    ))
}

pub fn lookup(key: &str) -> (Option<String>, u64) {
    let Ok(mut cache) = CACHE.lock() else {
        return (None, u64::MAX);
    };
    cache.prune(crate::server::unix_now());
    (
        cache.entries.get(key).map(|entry| entry.text.clone()),
        cache.generation,
    )
}

pub fn remember(key: String, text: &str, generation: u64) {
    if text.len() > 1800 {
        return;
    }
    let Ok(mut cache) = CACHE.lock() else { return };
    if cache.generation != generation {
        return;
    }
    let now = crate::server::unix_now();
    cache.entries.insert(
        key,
        Entry {
            text: text.to_owned(),
            saved_at: now,
        },
    );
    cache.prune(now);
    if let Err(error) = cache.save() {
        crate::log(&format!("reply cache save failed: {error}"));
    }
}

pub fn counts() -> (usize, usize) {
    let Ok(mut cache) = CACHE.lock() else {
        return (0, 0);
    };
    cache.prune(crate::server::unix_now());
    (cache.entries.len(), cache.tool_phrases.len())
}

pub fn tool_for(request: &str) -> (Option<(&'static str, Value)>, u64) {
    let Ok(cache) = CACHE.lock() else {
        return (None, u64::MAX);
    };
    let mut matches = cache
        .tool_phrases
        .iter()
        .filter_map(|phrase| phrase.arguments(request));
    let first = matches
        .next()
        .filter(|hit| matches.all(|other| &other == hit));
    (first, cache.generation)
}

pub fn remember_tool(phrase: crate::tool_phrase::ToolPhrase, generation: u64) {
    let Ok(mut cache) = CACHE.lock() else {
        return;
    };
    if cache.generation != generation || cache.tool_phrases.contains(&phrase) {
        return;
    }
    if cache.tool_phrases.len() >= MAX_TOOL_PHRASES {
        cache.tool_phrases.remove(0);
    }
    cache.tool_phrases.push(phrase);
    if let Err(error) = cache.save() {
        crate::log(&format!("tool phrase save failed: {error}"));
    }
}

pub fn clear() -> Result<(), String> {
    let mut cache = CACHE
        .lock()
        .map_err(|_| "Nyxie's reply cache is busy.".to_string())?;
    match std::fs::remove_file(path()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    cache.entries.clear();
    cache.tool_phrases.clear();
    cache.generation = cache.generation.wrapping_add(1);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_cache_keys_keep_context_and_actions_out() {
        assert_eq!(
            key("Nyxie, what is photosynthesis?", false),
            key("What is photosynthesis", false)
        );
        assert!(key("What is photosynthesis", false).is_some());
        assert_ne!(
            key("What is photosynthesis", false),
            key("What is photosynthesis", true)
        );
        for request in [
            "what is my schedule",
            "explain this",
            "what is the latest news",
            "open Calculator",
            "explain how to send a message",
        ] {
            assert!(key(request, false).is_none(), "{request}");
        }
    }
}
