//! "Did you mean ...?": when speech matches no command, look for one inside it and
//! ask before running it. Only targets that can be checked are ever suggested.

use std::cell::Cell;

use crate::commands::{Cmd, Now};

const ANSWER_SECONDS: u64 = 45;
const MAX_WORDS: usize = 25;
/// Any of these anywhere means no guess at all.
const REFUSED: &[&str] = &[
    "send", "confirm", "approve", "approval", "cancel", "delete", "close", "shutdown", "shut", "restart", "type",
    "write", "claude", "remove", "erase", "format", "uninstall", "quit", "exit", "don't", "dont", "not", "never",
    "mat", "nahi",
];
/// Talk about a command, rather than a command, when said outside it.
const HEDGES: &[&str] = &["how", "why", "should", "was", "were", "did", "if", "thinking"];
const FOLDERS: &[&str] = &["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"];
const PHRASES: &[(&str, &str)] = &[
    ("what time is it", "what time is it"),
    ("what's the time", "what time is it"),
    ("what is the time", "what time is it"),
    ("tell me the time", "what time is it"),
    ("what's the weather", "what's the weather"),
    ("what is the weather", "what's the weather"),
    ("how's the weather", "what's the weather"),
    ("how is the weather", "what's the weather"),
    ("check the weather", "what's the weather"),
    ("tell me the weather", "what's the weather"),
    ("show me the weather", "what's the weather"),
    ("what's the news", "what's the news"),
    ("show me the news", "what's the news"),
    ("tell me the news", "what's the news"),
    ("read the news", "what's the news"),
    ("show my tasks", "show my tasks"),
    ("show me my tasks", "show my tasks"),
    ("list my tasks", "show my tasks"),
    ("what are my tasks", "show my tasks"),
    ("show my notifications", "show unread notifications"),
    ("show unread notifications", "show unread notifications"),
    ("list my notifications", "show unread notifications"),
    ("what did i miss", "show unread notifications"),
];

thread_local! {
    /// Set while a spoken request is handled: typed chat is never second-guessed.
    static SPOKEN: Cell<bool> = const { Cell::new(false) };
}

pub fn spoken() -> bool {
    SPOKEN.get()
}

pub fn with_voice<T>(voice: bool, turn: impl FnOnce() -> T) -> T {
    let was = SPOKEN.replace(voice);
    let result = turn();
    SPOKEN.set(was);
    result
}

#[derive(Clone)]
pub struct Pending {
    /// Exactly the command shown in the question.
    pub command: String,
    /// The words it was guessed from, for "just answer".
    pub original: String,
    /// The app window a "click" guess was read from.
    pub window: Option<isize>,
    pub until: u64,
}

impl Pending {
    pub fn new(command: String, original: &str, window: Option<isize>) -> Self {
        Self { command, original: original.to_owned(), window, until: crate::server::unix_now() + ANSWER_SECONDS }
    }
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Yes,
    No,
    /// Send the original words to the model.
    Model,
    Other,
}

pub fn reply(said: &str) -> Reply {
    let words: Vec<String> = tokens(crate::intent::command_body_raw(said)).into_iter().map(|(_, word)| word).collect();
    match words.join(" ").as_str() {
        "yes" | "yeah" | "yep" | "do it" | "yes do it" | "yeah do it" | "yes please" | "haan" => Reply::Yes,
        "no" | "nope" | "wrong" | "no wrong" | "that's wrong" | "no that's wrong" | "not what i meant" | "that's not what i meant"
        | "thats not what i meant" | "no that's not what i meant" | "cancel" | "never mind" => Reply::No,
        "no continue" | "continue" | "just answer" | "no just answer" | "think about it" | "no think about it"
        | "just think about it" => Reply::Model,
        _ => Reply::Other,
    }
}

/// (as heard, lowercase) for each word, without surrounding punctuation.
fn tokens(text: &str) -> Vec<(&str, String)> {
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .map(|word| (word, word.to_lowercase().replace('’', "'")))
        .collect()
}

pub fn could_name_an_app(heard: &str) -> bool {
    tokens(heard).iter().any(|(_, word)| matches!(word.as_str(), "open" | "launch" | "show"))
}

/// What this PC actually has.
pub struct Known {
    pub apps: Vec<String>,
    pub contacts: Vec<String>,
    /// (browser, profile names)
    pub profiles: Vec<(&'static str, Vec<String>)>,
    pub now: Now,
}

impl Known {
    fn app(&self, phrase: &str) -> Option<String> {
        let installed = |name: &str| self.apps.iter().find(|app| app.eq_ignore_ascii_case(name)).cloned();
        installed(phrase).or_else(|| {
            let canonical = crate::intent::exact_app_alias(phrase)?;
            installed(canonical).or_else(|| {
                matches!(canonical, "Notepad" | "File Explorer" | "WhatsApp").then(|| canonical.to_string())
            })
        })
    }
}

/// The one command hidden in `heard`, or `None` when there is none, several, or any doubt.
/// `sees` says whether a control of that name is on screen and safe to click.
pub fn spot(heard: &str, known: &Known, sees: impl Fn(&str) -> bool) -> Option<String> {
    let words = tokens(heard);
    let lower: Vec<&str> = words.iter().map(|(_, word)| word.as_str()).collect();
    if lower.len() > MAX_WORDS || lower.iter().any(|word| REFUSED.contains(word)) {
        return None;
    }
    let count = lower.len();
    let join = |from: usize, length: usize| lower[from..from + length].join(" ");
    let skip = |mut at: usize, fillers: &[&str]| {
        while at < count && fillers.contains(&lower[at]) {
            at += 1;
        }
        at
    };
    // Dictated text stops where she is addressed again.
    let said_from = |from: usize| {
        words[from..].iter().take_while(|(_, word)| word != "nyxie").map(|(heard, _)| *heard).collect::<Vec<_>>()
    };
    // (command, first word, one past the last)
    let mut found: Vec<(String, usize, usize)> = Vec::new();
    for at in 0..count {
        for (phrase, command) in PHRASES {
            let length = phrase.split(' ').count();
            if at + length > count || join(at, length) != *phrase {
                continue;
            }
            let mut command = command.to_string();
            let mut end = at + length;
            if command.ends_with("weather") {
                let day = skip(end, &["for"]);
                match lower.get(day) {
                    Some(&"tomorrow") => {
                        command.push_str(" tomorrow");
                        end = day + 1;
                    }
                    Some(&"today") => end = day + 1,
                    // A place I would drop, so don't guess.
                    _ if matches!(lower.get(end), Some(&("in" | "at" | "for"))) => return None,
                    _ => {}
                }
            }
            found.push((command, at, end));
        }
        let verb = lower[at];
        if matches!(verb, "open" | "launch" | "show") {
            let start = skip(at + 1, &["up", "the", "my", "me"]);
            for length in (1..=count.saturating_sub(start).min(5)).rev() {
                let phrase = join(start, length);
                let mut end = start + length;
                let folder = FOLDERS.iter().find(|folder| {
                    let name = folder.to_lowercase();
                    // "open music" is more likely a wish than a folder.
                    phrase == format!("{name} folder")
                        || (phrase == name && matches!(**folder, "Desktop" | "Documents" | "Downloads"))
                });
                if let Some(folder) = folder.filter(|_| verb != "launch") {
                    found.push((format!("open {folder} folder"), at, end));
                    break;
                }
                let Some(app) = known.app(&phrase).filter(|_| verb != "show") else { continue };
                let mut command = format!("open {app}");
                let browser = known.profiles.iter().find(|(browser, _)| {
                    app.eq_ignore_ascii_case(browser) || app.eq_ignore_ascii_case(&format!("Google {browser}"))
                });
                if let Some((browser, names)) = browser {
                    let after = skip(end, &["with", "in", "the", "my"]);
                    let profile = names.iter().find(|name| {
                        let parts: Vec<String> = tokens(name).into_iter().map(|(_, word)| word).collect();
                        !parts.is_empty() && parts.len() <= count - after && join(after, parts.len()) == parts.join(" ")
                    });
                    if let Some(profile) = profile {
                        command = format!("open {browser} {profile} profile");
                        end = skip(after + tokens(profile).len(), &["profile"]);
                    }
                }
                // These would not route back to the same launch.
                if !app.contains([':', '/', '\\']) && !app.to_lowercase().contains(" and ") {
                    found.push((command, at, end));
                }
                break;
            }
        }
        let reminder = (verb == "remind" && lower.get(at + 1) == Some(&"me"))
            || (verb == "set" && matches!(lower.get(at + 1), Some(&("a" | "an"))) && matches!(lower.get(at + 2), Some(&("reminder" | "timer"))));
        if reminder {
            let text = said_from(at);
            let command = text.join(" ");
            if matches!(
                crate::commands::parse(&command, &known.now).as_deref(),
                Some([Cmd::Remind { guessed: false, .. }])
            ) {
                found.push((command, at, at + text.len()));
            }
        }
        if verb == "click" {
            let start = skip(at + 1, &["on", "the"]);
            for length in (1..=count.saturating_sub(start).min(4)).rev() {
                let name = words[start..start + length].iter().map(|(heard, _)| *heard).collect::<Vec<_>>().join(" ");
                if sees(&name) {
                    found.push((format!("click {name}"), at, start + length));
                    break;
                }
            }
        }
        if verb == "text" {
            for length in (1..=count.saturating_sub(at + 1).min(4)).rev() {
                let name = join(at + 1, length);
                if !known.contacts.iter().any(|contact| contact.to_lowercase() == name) {
                    continue;
                }
                let message = said_from(at + 1 + length);
                if !message.is_empty() {
                    found.push((format!("open WhatsApp and text {name} {}", message.join(" ")), at, at + 1 + length + message.len()));
                }
                break;
            }
        }
    }
    let (command, ..) = found.first()?.clone();
    let hedged = lower.iter().enumerate().any(|(at, word)| {
        HEDGES.contains(word) && !found.iter().any(|(_, from, to)| (*from..*to).contains(&at))
    });
    (!hedged && found.iter().all(|(other, ..)| *other == command)).then_some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Known {
        Known {
            apps: ["Notepad", "Calculator", "Google Chrome", "Paint"].map(String::from).to_vec(),
            contacts: vec!["sample person".into(), "foobar".into()],
            profiles: vec![("Chrome", vec!["Garden".into(), "Work Only".into()])],
            now: Now { date: "2026-12-08".into(), hour: 10, minute: 0 },
        }
    }

    fn guess(heard: &str) -> Option<String> {
        spot(heard, &known(), |name| name.eq_ignore_ascii_case("Five"))
    }

    #[test]
    fn finds_the_command_inside_noisy_speech() {
        for (heard, command) in [
            ("hello yeah open notepad nyxie strong", "open Notepad"),
            ("uh hmm open the downloads folder there", "open Downloads folder"),
            ("hello launch chrome with the work only profile okay", "open Chrome Work Only profile"),
            ("hello chrome open chrome", "open Google Chrome"),
            ("hmm hello what time is it nyxie", "what time is it"),
            ("hello what's the weather tomorrow okay", "what's the weather tomorrow"),
            ("hello how is the weather today", "what's the weather"),
            ("okay hello what did i miss", "show unread notifications"),
            ("hello remind me to stretch in 20 minutes nyxie yes", "remind me to stretch in 20 minutes"),
            ("hello there click five", "click five"),
            ("hello text Sample Person running late", "open WhatsApp and text sample person running late"),
        ] {
            assert_eq!(guess(heard).as_deref(), Some(command), "{heard}");
        }
    }

    #[test]
    fn a_guess_routes_back_to_the_same_command_without_the_model() {
        let now = known().now;
        for command in ["open Notepad", "open Chrome Work Only profile"] {
            assert!(crate::intent::app_launch_target(command).is_some(), "{command}");
        }
        assert_eq!(crate::intent::folder_target("open Downloads folder"), Some("Downloads"));
        for command in ["what time is it", "show my tasks"] {
            assert!(crate::commands::parse(command, &now).is_some(), "{command}");
        }
        for command in ["what's the weather", "what's the weather tomorrow", "what's the news"] {
            assert!(crate::feeds::parse(command).is_some(), "{command}");
        }
        assert!(crate::control::parse("click five").is_some());
        assert!(crate::intent::whatsapp_draft("open WhatsApp and text sample person running late").flatten().is_some());
    }

    #[test]
    fn does_not_guess_from_chat_competing_commands_or_weak_matches() {
        for heard in [
            "I was thinking we should open up more as people",
            "open notepad or maybe open calculator",
            "hello open calculator and what time is it",
            "how do you open notepad on this thing",
            "hello open the zebra",
            "hello remind me to stretch",
            "hello click the banana",
            "hello text nobody running late",
            "hello what's the weather in Atlantis",
            "hello open music",
        ] {
            assert_eq!(guess(heard), None, "{heard}");
        }
    }

    #[test]
    fn never_guesses_refused_requests() {
        for heard in [
            "hello tell claude open notepad",
            "hello text foobar send it",
            "open notepad and confirm",
            "hello approve open notepad",
            "hello cancel open notepad",
            "hello delete open notepad",
            "hello close open notepad",
            "hello shutdown open notepad",
            "hello shut down what time is it",
            "hello type open notepad",
            "hello don't open notepad",
        ] {
            assert_eq!(guess(heard), None, "{heard}");
        }
    }

    #[test]
    fn reads_the_answer() {
        for (said, expected) in [
            ("Yes.", Reply::Yes), ("yeah", Reply::Yes), ("do it", Reply::Yes),
            ("No", Reply::No), ("That's not what I meant.", Reply::No), ("wrong", Reply::No),
            ("no, continue", Reply::Model), ("just answer", Reply::Model), ("think about it", Reply::Model),
            ("confirm", Reply::Other), ("send it", Reply::Other), ("open calculator", Reply::Other),
        ] {
            assert_eq!(reply(said), expected, "{said}");
        }
    }
}
