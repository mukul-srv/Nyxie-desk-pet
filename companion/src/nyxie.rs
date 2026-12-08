//! Nyxie's typed quips and small text helpers. Local voice playback lives in `voice.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::server::{AppEvent, SharedRef};

const LINES: &[(&str, &str)] = &[
    ("Ready?", "Nyah, ready when you are, {name} :3"),
    (
        "Tiny step",
        "One tiny step, {name}. Then we can celebrate >w<",
    ),
    (
        "Hydration check",
        "Water break, {name}? Your future self says thanks ;-;",
    ),
    ("Focus", "Paws on the keyboard. One thing at a time, nyah."),
    (
        "You did it",
        "You did it, {name}! Tail-wagging achievement :3",
    ),
    (
        "Curiosity",
        "Curiosity says: let's inspect the next clue, {name}.",
    ),
    (
        "Rest",
        "A short stretch break can help, {name}. No rush, nyah.",
    ),
];

pub fn fill_name(line: &str, name: &str) -> String {
    line.replace("{name}", name)
}

pub fn dialogue_titles() -> Vec<&'static str> {
    LINES.iter().map(|(title, _)| *title).collect()
}

pub fn dialogue(name: &str, n: Option<usize>) -> Result<String, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let index = n
        .map(|n| n.saturating_sub(1))
        .unwrap_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed) % LINES.len());
    let (_, text) = LINES.get(index).ok_or("that quip does not exist")?;
    Ok(fill_name(text, name))
}

pub fn vary_opener(text: &str) -> String {
    text.to_string()
}

pub fn quote(name: &str) -> String {
    fill_name("Nyah, I'm here to help, {name} :3", name)
}

/// Spoken-character commands are removed; typed requests go through the task assistant.
pub fn quick(
    shared: &SharedRef,
    _tx: &std::sync::mpsc::Sender<AppEvent>,
    text: &str,
) -> Option<String> {
    let q = crate::intent::command_body_raw(text)
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_ascii_lowercase();
    let q = [" nyxie", " nyx", " nixie"].into_iter()
        .find_map(|name| q.strip_suffix(name))
        .unwrap_or(&q)
        .trim_end_matches(|ch: char| !ch.is_alphanumeric());
    let name = || shared.lock().map(|s| s.store.prefs.name.clone()).unwrap_or_else(|_| "friend".into());
    let stretched_check_in = {
        let mut words = q.split_whitespace();
        matches!(words.next().map(no_repeats).as_deref(), Some("how" | "haw" | "haow" | "hau"))
            && matches!(words.next().map(no_repeats).as_deref(), Some("are" | "ar"))
            && matches!(words.next().map(no_repeats).as_deref(), Some("you" | "yu" | "u"))
            && words.next().is_none()
    };
    match if stretched_check_in { "how are you" } else { q } {
        "motivate me" | "encourage me" => Some(format!("You can do this, {}. One small step, then a victory wiggle :3", name())),
        "how are you" | "how are you doing" | "how're you" | "how's it going" | "kaisi ho" | "kaise ho" => {
            Some(format!("I'm doing well, {}. My paws are warm and I'm ready to help, nyah :3", name()))
        }
        "hi" | "hello" | "hey" => Some(format!("Hi, {}! What are we up to, nyah? :3", name())),
        _ => None,
    }
}

fn no_repeats(word: &str) -> String {
    let mut previous = None;
    word.chars().filter(|&ch| {
        let first = previous != Some(ch);
        previous = Some(ch);
        first
    }).collect()
}
