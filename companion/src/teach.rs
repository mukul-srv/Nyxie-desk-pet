//! "Teach Nyxie": how the speech recognizer writes a user's own words. Applied to
//! voice transcripts only, and never allowed to add an approval or a Claude message.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// What the user means -> the ways the recognizer has written it.
pub type Words = BTreeMap<String, Vec<String>>;

const MAX_ENTRIES: usize = 100;
const MAX_VARIANTS: usize = 12;
const MAX_CHARS: usize = 60;
const WAKE_NAME: &str = "Nyxie";
const APPROVALS: &[&str] = &["confirm", "cancel", "yes", "approve", "approval", "send", "do it", "bhej do", "tell claude"];
const COMMAND_WORDS: &[&str] = &[
    "open", "click", "press", "type", "text", "message", "send", "confirm", "cancel", "yes", "no", "stop",
    "remind", "close", "delete", "tell", "claude", "what", "not", "don't", "dont", "never",
];

fn path() -> PathBuf {
    crate::store::path().with_file_name("heard.json")
}

pub fn learned() -> Words {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(words: &Words) -> Result<(), &'static str> {
    let text = serde_json::to_string(words).map_err(|_| "Couldn't save the word.")?;
    std::fs::write(path(), text).map_err(|_| "Couldn't save the word.")
}

fn spans(text: &str) -> Vec<(usize, usize)> {
    let separator = |c: char| {
        c.is_whitespace() || (c.is_ascii_punctuation() && c != '\'') || matches!(c, '।' | '“' | '”' | '…')
    };
    let mut spans = Vec::new();
    let mut start = None;
    for (index, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if !separator(c) {
            start.get_or_insert(index);
        } else if let Some(start) = start.take() {
            spans.push((start, index));
        }
    }
    spans
}

fn normalize(text: &str) -> Vec<String> {
    spans(text).into_iter().map(|(start, end)| text[start..end].to_lowercase()).collect()
}

/// How often each approval phrase occurs, split the way the action router splits words.
fn approvals(text: &str) -> Vec<usize> {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let joined = tokens.join(" ");
    APPROVALS
        .iter()
        .map(|phrase| {
            // The router looks for "tell claude" as a substring.
            if *phrase == "tell claude" {
                return joined.matches(phrase).count();
            }
            let phrase: Vec<&str> = phrase.split(' ').collect();
            tokens.windows(phrase.len()).filter(|window| *window == phrase).count()
        })
        .collect()
}

/// Validate what the user wants to teach, before listening for it.
pub fn check(meant: &str, words: &Words) -> Result<String, &'static str> {
    let meant = meant.trim();
    if normalize(meant).is_empty() || meant.chars().count() > MAX_CHARS || meant.chars().any(char::is_control) {
        return Err("Write one line of up to 60 characters.");
    }
    if approvals(meant).iter().any(|&count| count > 0) {
        return Err("Nyxie can't learn confirmation words or \"tell Claude\".");
    }
    let known = words.keys().any(|key| key.to_lowercase() == meant.to_lowercase());
    if !known && words.len() >= MAX_ENTRIES {
        return Err("Remove a learned word to make room.");
    }
    Ok(if meant.eq_ignore_ascii_case(WAKE_NAME) { WAKE_NAME.into() } else { meant.into() })
}

/// Store the safe, distinct variants of `heard`; returns the ones kept.
fn add(words: &mut Words, meant: &str, heard: &[String]) -> Result<Vec<String>, &'static str> {
    let meant = check(meant, words)?;
    let target = normalize(&meant);
    let mut kept = Vec::new();
    for variant in heard {
        let parts = normalize(variant);
        let variant = parts.join(" ");
        let length = variant.chars().count();
        let unsafe_variant = parts.is_empty()
            || (length < 3 && meant != WAKE_NAME)
            || length > MAX_CHARS
            // A whole sentence is chatter, not the word.
            || parts.len() > target.len() + 3
            || parts == target
            || parts.iter().all(|part| COMMAND_WORDS.contains(&part.as_str()))
            || approvals(&variant).iter().any(|&count| count > 0);
        if !unsafe_variant && !kept.contains(&variant) {
            kept.push(variant);
        }
    }
    if kept.is_empty() {
        return Ok(kept);
    }
    let old = words.keys().find(|key| key.to_lowercase() == meant.to_lowercase()).cloned();
    let mut variants = old.and_then(|key| words.remove(&key)).unwrap_or_default();
    // The newest lesson wins over an older meaning of the same sound.
    for others in words.values_mut() {
        others.retain(|other| !kept.contains(other));
    }
    words.retain(|_, others| !others.is_empty());
    variants.retain(|variant| !kept.contains(variant));
    variants.extend(kept.iter().cloned());
    variants.drain(..variants.len().saturating_sub(MAX_VARIANTS));
    words.insert(meant, variants);
    Ok(kept)
}

pub fn remember(meant: &str, heard: &[String]) -> Result<Vec<String>, &'static str> {
    let mut words = learned();
    let kept = add(&mut words, meant, heard)?;
    if !kept.is_empty() {
        save(&words)?;
    }
    Ok(kept)
}

pub fn forget(meant: &str) -> Result<(), &'static str> {
    let mut words = learned();
    words.remove(meant).ok_or("That word isn't saved.")?;
    save(&words)
}

/// Replace learned whole words and phrases, longest first. The wake name is only
/// replaced at the start, where its echo lands, so "drive C" is left alone.
pub fn apply(text: &str, words: &Words) -> String {
    let mut patterns: Vec<(Vec<String>, &str)> = words
        .iter()
        .flat_map(|(meant, heard)| {
            // Matching the meant text too keeps "Priya Sharma" from growing when "priya" is a variant.
            heard.iter().chain([meant]).map(move |variant| (normalize(variant), meant.as_str()))
        })
        .filter(|(parts, _)| !parts.is_empty())
        .collect();
    patterns.sort_by_key(|(parts, _)| std::cmp::Reverse((parts.len(), parts.iter().map(String::len).sum::<usize>())));
    let spans = spans(text);
    let tokens = normalize(text);
    let mut result = String::new();
    let (mut copied, mut index, mut leading) = (0, 0, true);
    while index < tokens.len() {
        let found = patterns
            .iter()
            .find(|(parts, meant)| (leading || *meant != WAKE_NAME) && tokens[index..].starts_with(parts));
        let Some((parts, meant)) = found else {
            leading &= tokens[index] == "hey";
            index += 1;
            continue;
        };
        if *parts != normalize(meant) {
            result.push_str(&text[copied..spans[index].0]);
            result.push_str(meant);
            copied = spans[index + parts.len() - 1].1;
        }
        leading &= *meant == WAKE_NAME;
        index += parts.len();
    }
    result.push_str(&text[copied..]);
    // Even safe-looking pieces can combine ("tell" + a taught "Claude").
    if approvals(&result).iter().zip(approvals(text)).any(|(&after, before)| after > before) {
        return text.to_owned();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(variants: &[&str]) -> Vec<String> {
        variants.iter().map(|variant| variant.to_string()).collect()
    }

    #[test]
    fn replaces_whole_words_longest_first() {
        let mut words = Words::new();
        add(&mut words, "Zorawar", &heard(&["Zora war.", "zora"])).unwrap();
        add(&mut words, "Priya Sharma", &heard(&["priya"])).unwrap();
        assert_eq!(apply("Text ZORA WAR, hello", &words), "Text Zorawar, hello");
        assert_eq!(apply("text zora hello", &words), "text Zorawar hello");
        assert_eq!(apply("zorander is here", &words), "zorander is here");
        assert_eq!(apply("call priya.", &words), "call Priya Sharma.");
        assert_eq!(apply("call Priya Sharma", &words), "call Priya Sharma");
    }

    #[test]
    fn wake_name_variants_only_replace_the_start() {
        let mut words = Words::new();
        assert_eq!(add(&mut words, "nyxie", &heard(&["Nk.", "Nick sea"])).unwrap(), ["nk", "nick sea"]);
        assert_eq!(apply("Nk open drive nk", &words), "Nyxie open drive nk");
        assert_eq!(apply("Hey nick sea, nk", &words), "Hey Nyxie, Nyxie");
    }

    #[test]
    fn rejects_unsafe_variants() {
        let mut words = Words::new();
        let bad = [
            "ab", "Priya.", "Open", "click", "press", "type", "text", "message", "send", "confirm", "cancel",
            "yes", "no", "stop", "remind", "close", "delete", "tell", "claude", "what", "yes please",
            "tell claude", "i was just talking to someone else",
        ];
        assert!(add(&mut words, "Priya", &heard(&bad)).unwrap().is_empty());
        assert!(words.is_empty());
        assert_eq!(add(&mut words, "Priya", &heard(&["pria", "Pria!"])).unwrap(), ["pria"]);
    }

    #[test]
    fn rejects_unsafe_meant_text() {
        let long = "a".repeat(61);
        for bad in ["", "...", "yes", "Confirm.", "cancel", "send it", "send", "approve", "please tell Claude hi",
            "tell, claude", "two\nlines", long.as_str()] {
            assert!(check(bad, &Words::new()).is_err(), "{bad}");
        }
        assert_eq!(check(" Yesha ", &Words::new()).unwrap(), "Yesha");
    }

    #[test]
    fn never_builds_an_approval_or_claude_message() {
        let mut words = Words::new();
        add(&mut words, "Claude", &heard(&["cloud"])).unwrap();
        assert_eq!(apply("open cloud", &words), "open Claude");
        assert_eq!(apply("tell cloud to delete it", &words), "tell cloud to delete it");
        // A hand-edited file gets no further.
        words.insert("confirm".into(), vec!["banana".into()]);
        assert_eq!(apply("banana", &words), "banana");
    }

    #[test]
    fn newest_meaning_wins_and_variants_are_capped() {
        let mut words = Words::new();
        add(&mut words, "Mira", &heard(&["meera"])).unwrap();
        add(&mut words, "Meera K", &heard(&["meera"])).unwrap();
        assert_eq!(words.keys().collect::<Vec<_>>(), ["Meera K"]);
        let many: Vec<String> = (0..20).map(|n| format!("variant{n}")).collect();
        add(&mut words, "meera k", &many).unwrap();
        assert_eq!(words["meera k"].len(), MAX_VARIANTS);
        for n in 0..MAX_ENTRIES {
            words.insert(format!("word{n}"), vec![]);
        }
        assert!(check("one more", &words).is_err());
    }
}
