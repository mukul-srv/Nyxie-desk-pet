//! "Teach Nyxie": how the speech recognizer writes a user's own words. Applied to
//! voice transcripts only, and never allowed to add an approval or a Claude message.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What the user means -> the ways the recognizer has written it.
pub type Words = BTreeMap<String, Vec<String>>;

const MAX_ENTRIES: usize = 100;
const MAX_VARIANTS: usize = 12;
const MAX_CHARS: usize = 60;
const WAKE_NAME: &str = "Nyxie";
const APPROVALS: &[&str] = &["confirm", "cancel", "yes", "approve", "approval", "send", "do it", "bhej do", "tell claude"];
/// A variant starting with one of these is a request, not a mishearing.
const COMMAND_WORDS: &[&str] = &[
    "open", "click", "press", "type", "text", "message", "send", "confirm", "cancel", "yes", "no", "stop",
    "remind", "close", "delete", "tell", "claude", "what", "not", "don't", "dont", "never", "launch", "start",
    "show", "search", "scroll", "play", "pause", "go", "set",
];
/// Ambient chatter that must not be stored.
const FILLER: &[&str] = &[
    "yeah", "yep", "okay", "ok", "hello", "hi", "hey", "there", "um", "uh", "umm", "hmm", "so", "well", "thank",
    "thanks", "you", "bye", "alright", "right", "oh", "ah",
];

const FOLDERS: &[&str] = &["desktop", "documents", "downloads", "pictures", "music", "videos"];
const BROWSER_NAMES: &[&str] = &["chrome", "google chrome", "brave", "brave browser", "edge", "microsoft edge"];

/// Names a command could be aimed at. A learned spelling must never replace one.
#[derive(Default)]
pub struct Targets {
    pub apps: Vec<String>,
    pub profiles: Vec<String>,
    pub contacts: Vec<String>,
}

impl Targets {
    pub fn gather(shared: &crate::server::SharedRef, apps: Vec<String>) -> Self {
        let mut contacts: Vec<String> = shared
            .lock()
            .map(|sh| sh.store.prefs.whatsapp_contacts.keys().cloned().collect())
            .unwrap_or_default();
        contacts.extend(crate::whatsapp::imported().into_keys());
        let profiles = crate::browser::BROWSERS
            .iter()
            .filter_map(|browser| browser.profiles())
            .flat_map(|profiles| profiles.names())
            .collect();
        Self { apps, profiles, contacts }
    }

    /// Why `variant` must stay as heard, when it names something other than `meant`.
    fn protects(&self, variant: &str, meant: &str) -> Option<&'static str> {
        let variant = normalize(variant).join(" ");
        let same = |name: &str| normalize(name).join(" ") == variant;
        let short = |name: &str| {
            let parts = normalize(name);
            matches!(parts.first().map(String::as_str), Some("google" | "microsoft" | "windows")) && parts[1..].join(" ") == variant
        };
        if crate::intent::exact_app_alias(&variant).is_some() || self.apps.iter().any(|app| same(app) || short(app)) {
            return Some("an app's name");
        }
        if FOLDERS.contains(&variant.strip_suffix(" folder").unwrap_or(&variant)) {
            return Some("a folder");
        }
        if BROWSER_NAMES.contains(&variant.as_str()) || self.profiles.iter().any(|profile| same(profile)) {
            return Some("a browser or profile name");
        }
        let meant = normalize(meant);
        let other_contact = self.contacts.iter().any(|contact| {
            let name = normalize(contact);
            let Some(first) = name.first() else { return false };
            let heard_it = name.join(" ") == variant || *first == variant;
            heard_it && meant != name && meant != std::slice::from_ref(first)
        });
        other_contact.then_some("another contact's name")
    }

    /// Drop stored spellings that have since become a target.
    pub fn filter(&self, mut words: Words) -> Words {
        for (meant, heard) in &mut words {
            heard.retain(|variant| self.protects(variant, meant).is_none());
        }
        words.retain(|_, heard| !heard.is_empty());
        words
    }
}

/// What one lesson kept, and what it skipped and why.
#[derive(Default, Debug)]
pub struct Lesson {
    pub kept: Vec<String>,
    pub skipped: Vec<(String, &'static str)>,
}

impl Lesson {
    pub fn note(&self, meant: &str) -> String {
        let mut note = if self.kept.is_empty() {
            "Nothing new to learn from that.".to_string()
        } else {
            format!("Learned. “{}” now means {meant}.", self.kept.join("”, “"))
        };
        for (variant, why) in &self.skipped {
            note.push_str(&format!(" Skipped “{variant}”: {why}."));
        }
        note
    }
}

/// Whether this alone would answer one of Nyxie's questions.
fn answers(text: &str) -> bool {
    crate::ai::affirm_notification_prompt(text) || crate::guess::reply(text) != crate::guess::Reply::Other
}

fn is_command(text: &str) -> bool {
    let now = crate::commands::Now { date: "2026-01-01".into(), hour: 12, minute: 0 };
    crate::commands::parse(text, &now).is_some()
        || crate::control::parse(text).is_some()
        || crate::feeds::parse(text).is_some()
        || crate::intent::whatsapp_draft(text).is_some()
}

fn path() -> PathBuf {
    crate::store::path().with_file_name("heard.json")
}

pub fn learned() -> Words {
    load(&path()).unwrap_or_default()
}

/// A missing file is empty; a damaged one is an error, so it is never overwritten.
fn load(path: &Path) -> Result<Words, &'static str> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| "The learned words file is damaged, so I left it alone."),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Words::new()),
        Err(_) => Err("Couldn't read the learned words."),
    }
}

fn save(path: &Path, words: &Words) -> Result<(), &'static str> {
    let text = serde_json::to_string(words).map_err(|_| "Couldn't save the word.")?;
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text)
        .and_then(|()| std::fs::rename(&temporary, path))
        .map_err(|_| "Couldn't save the word.")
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
    if answers(meant) || approvals(meant).iter().any(|&count| count > 0) {
        return Err("Nyxie can't learn confirmation words or \"tell Claude\".");
    }
    let known = words.keys().any(|key| key.to_lowercase() == meant.to_lowercase());
    if !known && words.len() >= MAX_ENTRIES {
        return Err("Remove a learned word to make room.");
    }
    Ok(if meant.eq_ignore_ascii_case(WAKE_NAME) { WAKE_NAME.into() } else { meant.into() })
}

/// Store the safe, distinct variants of `heard`.
fn add_checked(words: &mut Words, meant: &str, heard: &[String], targets: &Targets) -> Result<Lesson, &'static str> {
    let meant = check(meant, words)?;
    let target = normalize(&meant);
    let mut lesson = Lesson::default();
    for variant in heard {
        let parts = normalize(variant);
        if parts.is_empty() {
            continue;
        }
        let variant = parts.join(" ");
        let length = variant.chars().count();
        let why = if parts == target {
            Some("already heard right")
        } else if length < 3 && meant != WAKE_NAME {
            Some("too short")
        // A whole sentence is chatter, not the word.
        } else if length > MAX_CHARS || parts.len() > target.len() + 3 {
            Some("too long")
        } else if answers(&variant) {
            Some("it answers a question")
        } else if parts.iter().all(|part| FILLER.contains(&part.as_str())) {
            Some("everyday talk")
        } else if COMMAND_WORDS.contains(&parts[0].as_str()) || is_command(&variant) || approvals(&variant).iter().any(|&count| count > 0) {
            Some("a command")
        } else {
            targets.protects(&variant, &meant)
        };
        let seen = lesson.kept.contains(&variant) || lesson.skipped.iter().any(|(other, _)| *other == variant);
        match why {
            _ if seen => {}
            Some(why) => lesson.skipped.push((variant, why)),
            None => lesson.kept.push(variant),
        }
    }
    let kept = lesson.kept.clone();
    if kept.is_empty() {
        return Ok(lesson);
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
    Ok(lesson)
}

#[cfg(test)]
fn add(words: &mut Words, meant: &str, heard: &[String]) -> Result<Vec<String>, &'static str> {
    add_checked(words, meant, heard, &Targets::default()).map(|lesson| lesson.kept)
}

pub fn remember(meant: &str, heard: &[String], targets: &Targets) -> Result<Lesson, &'static str> {
    remember_in(&path(), meant, heard, targets)
}

fn remember_in(path: &Path, meant: &str, heard: &[String], targets: &Targets) -> Result<Lesson, &'static str> {
    let mut words = load(path)?;
    let lesson = add_checked(&mut words, meant, heard, targets)?;
    if !lesson.kept.is_empty() {
        save(path, &words)?;
    }
    Ok(lesson)
}

pub fn forget(meant: &str) -> Result<(), &'static str> {
    let mut words = load(&path())?;
    words.remove(meant).ok_or("That word isn't saved.")?;
    save(&path(), &words)
}

/// Replace learned whole words and phrases, longest first. The wake name is only
/// replaced at the start, where its echo lands, so "drive C" is left alone.
pub fn apply(text: &str, words: &Words) -> String {
    let mut patterns: Vec<(Vec<String>, &str)> = words
        .iter()
        .flat_map(|(meant, heard)| {
            // Matching the meant text too keeps "Sample Person" from growing when "sample" is a variant.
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
    // Nor may a replacement answer a question with words the user did not say.
    let after = normalize(&result);
    let spoken_part: Vec<&String> = after.iter().skip_while(|word| matches!(word.as_str(), "hey" | "nyxie")).collect();
    if answers(&result) && !normalize(text).iter().collect::<Vec<_>>().ends_with(&spoken_part) {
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
        add(&mut words, "Foobar", &heard(&["Foo bar.", "fooba"])).unwrap();
        add(&mut words, "Sample Person", &heard(&["sample"])).unwrap();
        assert_eq!(apply("Text FOO BAR, hello", &words), "Text Foobar, hello");
        assert_eq!(apply("text fooba hello", &words), "text Foobar hello");
        assert_eq!(apply("foobarish is here", &words), "foobarish is here");
        assert_eq!(apply("call sample.", &words), "call Sample Person.");
        assert_eq!(apply("call Sample Person", &words), "call Sample Person");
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
            "ab", "Testname.", "Open", "click", "press", "type", "text", "message", "send", "confirm", "cancel",
            "yes", "no", "stop", "remind", "close", "delete", "tell", "claude", "what", "yes please",
            "tell claude", "i was just talking to someone else",
        ];
        assert!(add(&mut words, "Testname", &heard(&bad)).unwrap().is_empty());
        assert!(words.is_empty());
        assert_eq!(add(&mut words, "Testname", &heard(&["testnim", "Testnim!"])).unwrap(), ["testnim"]);
    }

    #[test]
    fn rejects_unsafe_meant_text() {
        let long = "a".repeat(61);
        for bad in ["", "...", "yes", "Confirm.", "cancel", "send it", "send", "approve", "please tell Claude hi",
            "tell, claude", "two\nlines", long.as_str()] {
            assert!(check(bad, &Words::new()).is_err(), "{bad}");
        }
        assert_eq!(check(" Yesfoo ", &Words::new()).unwrap(), "Yesfoo");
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
        add(&mut words, "Alpha", &heard(&["alfa"])).unwrap();
        add(&mut words, "Alfa K", &heard(&["alfa"])).unwrap();
        assert_eq!(words.keys().collect::<Vec<_>>(), ["Alfa K"]);
        let many: Vec<String> = (0..20).map(|n| format!("variant{n}")).collect();
        add(&mut words, "alfa k", &many).unwrap();
        assert_eq!(words["alfa k"].len(), MAX_VARIANTS);
        for n in 0..MAX_ENTRIES {
            words.insert(format!("word{n}"), vec![]);
        }
        assert!(check("one more", &words).is_err());
    }

    #[test]
    fn never_learns_something_that_answers_a_question() {
        let affirmations = ["yes", "yeah", "yep", "sure", "okay", "ok", "haan", "han", "haan ji", "do it", "no", "just answer"];
        let mut words = Words::new();
        for word in affirmations {
            assert!(check(word, &words).is_err(), "{word}");
        }
        assert!(add(&mut words, "Testname", &heard(&affirmations)).unwrap().is_empty());
        words.insert("sure".into(), vec!["banana".into()]);
        words.insert("it".into(), vec!["mango".into()]);
        assert_eq!(apply("banana", &words), "banana");
        assert_eq!(apply("do mango", &words), "do mango");
        // A learned wake name in front of a real answer is still fine.
        words.insert(WAKE_NAME.into(), vec!["nk".into()]);
        assert_eq!(apply("nk yes", &words), "Nyxie yes");
    }

    #[test]
    fn never_learns_a_command_or_chatter() {
        let mut words = Words::new();
        let bad = ["open notepad", "what time is it", "show my tasks", "go back", "new tab", "yeah", "hello there",
            "um", "thank you"];
        assert!(add(&mut words, "Testname", &heard(&bad)).unwrap().is_empty(), "{words:?}");
    }

    #[test]
    fn writes_whole_files_and_leaves_a_damaged_one() {
        let path = std::env::temp_dir().join(format!("nyxie-teach-test-{}.json", std::process::id()));
        assert_eq!(remember_in(&path, "Testname", &heard(&["testnim"]), &Targets::default()).unwrap().kept, ["testnim"]);
        assert_eq!(load(&path).unwrap()["Testname"], ["testnim"]);
        assert!(!path.with_extension("tmp").exists());
        std::fs::write(&path, "{not json").unwrap();
        assert!(remember_in(&path, "Testname", &heard(&["testnum"]), &Targets::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn never_replaces_a_command_target() {
        let targets = Targets {
            apps: vec!["Google Sketchpad".into(), "Widget Maker".into()],
            profiles: vec!["Greenhouse".into()],
            contacts: vec!["testone alpha".into(), "testtwo beta".into()],
        };
        let mut words = Words::new();
        let named = ["notepad", "chrome", "calculator", "sketchpad", "Widget Maker", "downloads", "music folder",
            "brave", "greenhouse", "testtwo", "testtwo beta", "testone alpha"];
        let lesson = add_checked(&mut words, "Testname", &heard(&named), &targets).unwrap();
        assert!(lesson.kept.is_empty(), "{lesson:?}");
        assert!(lesson.note("Testname").contains("Skipped “testtwo”: another contact's name."));
        // The meant contact's own first name is fine.
        assert_eq!(add_checked(&mut words, "Testone Alpha", &heard(&["testone"]), &targets).unwrap().kept, ["testone"]);
        // Stored before the app or contact existed: ignored when applied.
        words.insert("Testname".into(), vec!["widget maker".into(), "testtwo".into(), "tesnim".into()]);
        let usable = targets.filter(words);
        assert_eq!(apply("open widget maker", &usable), "open widget maker");
        assert_eq!(apply("text testtwo hi tesnim", &usable), "text testtwo hi Testname");
    }
}
