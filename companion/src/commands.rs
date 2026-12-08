//! Task / reminder commands parsed on the CPU: no LLM, no GPU, instant, always the same.
//!
//!   "remind me to stretch at 6 pm and add a task to pay the wifi bill"
//!   "remind me to drink water every hour"         "add buy milk to my list"
//!   "add tasks call mom, pay rent and book tickets tomorrow"
//!   "what's on my list" / "remind me of today's tasks" / "mark wifi bill as done"
//!   "add a habit to meditate at 7 am" / "I did my workout" / "what are my habits"
//!
//! Several commands in one sentence are split on "and" / "," / "then" when the next
//! part starts with a command word. If any part isn't understood, the whole message
//! goes to the LLM instead (`ai::chat`).

use std::sync::mpsc::Sender;

use crate::server::{AppEvent, SharedRef};
use crate::store::{add_days, Habit, Reminder, Task};

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Task {
        title: String,
        due: Option<String>,
    },
    Remind {
        text: String,
        date: String,
        time: String,
        every_min: u32,
        daily: bool,
        guessed: bool,
    },
    /// The user's local time, answered from the system clock without the model.
    Time,
    /// A Hindi/Hinglish time question, answered locally without the model.
    TimeHindi,
    List,
    Done {
        query: String,
    },
    Habit {
        name: String,
        time: Option<String>,
    },
    HabitList,
    /// "I did X": checks off a habit (or a task if no habit matches).
    Did {
        query: String,
    },
    /// Robot screen: face | music | clock | focus | life | auto
    Screen {
        view: String,
    },
    /// Robot eye colour theme: ice | mint | sunset | sakura | matrix | mono
    EyeColor {
        theme: String,
    },
    /// Robot face animation (nod, laugh, rainbow, glitch, cry, starry...)
    Anim {
        name: String,
    },
}

#[derive(Clone, Debug)]
pub struct Now {
    pub date: String,
    pub hour: u32,
    pub minute: u32,
}

/// Words a command can start with (after fillers like "please", "can you").
const STARTS: &[&str] = &[
    "remind me",
    "set a reminder",
    "set reminder",
    "set an alarm",
    "create a reminder",
    "wake me",
    "reminder to",
    "add ",
    "put ",
    "new task",
    "todo ",
    "to do ",
    "mark ",
    "i finished ",
    "finished ",
    "i completed ",
    "completed ",
    "done with ",
    "i'm done with ",
    "im done with ",
    "what are my",
    "what's on my",
    "whats on my",
    "read my",
    "list my",
    "show my",
    "tell me my",
    "today's task",
    "todays task",
    "my task",
    "task list",
    "what do i have",
    "i did ",
    "i've done ",
    "ive done ",
    "did my ",
    "check off ",
    "tick off ",
    "new habit",
    "start a habit",
    "start the habit",
    "track ",
    "my habit",
    "show ",
    "switch to ",
    "go to ",
    "change to ",
    "change the screen",
    "display ",
    "put the ",
    "use the ",
    "use your ",
    "make your ",
];
const FILLERS: &[&str] = &[
    "hey nyxie",
    "hi nyxie",
    "ok nyxie",
    "okay nyxie",
    "nyxie",
    "hey nyx",
    "hey nixie",
    "nyx",
    "nixie",
    "hey",
    "ok",
    "okay",
    "so",
    "please",
    "pls",
    "can you",
    "could you",
    "would you",
    "will you",
    "also",
    "and",
    "then",
    "now",
    "just",
];
const SEPS: &[&str] = &[
    ", and then ",
    " and then ",
    ", and also ",
    " and also ",
    ", and ",
    " and ",
    ", then ",
    " then ",
    ", also ",
    " also ",
    "; ",
    ", ",
    ". ",
];

fn normalize(text: &str) -> String {
    let mut s = text.trim().to_lowercase();
    for (a, b) in [
        ("p.m.", "pm"),
        ("a.m.", "am"),
        ("p.m", "pm"),
        ("a.m", "am"),
        ("o'clock", ""),
        ("to-do", "todo"),
        ("’", "'"),
    ] {
        s = s.replace(a, b);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_fillers(mut c: &str) -> &str {
    loop {
        c = c.trim_start_matches(|ch: char| ch.is_whitespace() || ",.;:!?".contains(ch));
        let before = c.len();
        for f in FILLERS {
            if let Some(r) = c.strip_prefix(f) {
                if r.is_empty() || r.starts_with([' ', ',', '.', '!', '?']) {
                    c = r;
                    break;
                }
            }
        }
        if c.len() == before {
            return c.trim_end_matches(|ch: char| ch.is_whitespace() || ".!?,;".contains(ch));
        }
    }
}

fn starts_cmd(c: &str) -> bool {
    let c = strip_fillers(c);
    STARTS.iter().any(|k| c.starts_with(k))
}

/// Split into clauses at separators followed by a command word.
fn clauses(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let b = s.as_bytes();
    while i < b.len() {
        let mut cut = None;
        if s.is_char_boundary(i) {
            for sep in SEPS {
                if s[i..].starts_with(sep) && starts_cmd(&s[i + sep.len()..]) {
                    cut = Some(sep.len());
                    break;
                }
            }
        }
        if let Some(n) = cut {
            out.push(s[start..i].to_string());
            i += n;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(s[start..].to_string());
    out.into_iter()
        .map(|c| strip_fillers(&c).to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

fn num_word(w: &str) -> Option<u32> {
    let n = match w {
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "fifteen" => 15,
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "forty-five" | "fortyfive" => 45,
        _ => return w.parse().ok(),
    };
    Some(n)
}

/// "6" "6pm" "6:30" "18:00" "6:30pm" (+ optional next word am/pm) -> (h24, m, explicit_ampm)
fn clock(tok: &str, next: Option<&str>) -> Option<(u32, u32, bool, usize)> {
    let mut t = tok.to_string();
    let mut used = 1;
    let mut ap = None;
    for suf in ["am", "pm"] {
        if let Some(r) = t.strip_suffix(suf) {
            if !r.is_empty() {
                ap = Some(suf);
                t = r.to_string();
            }
        }
    }
    if ap.is_none() {
        if let Some(n @ ("am" | "pm")) = next {
            ap = Some(if n == "am" { "am" } else { "pm" });
            used = 2;
        }
    }
    let (h, m) = match t.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (num_word(&t)?, 0),
    };
    if h > 23 || m > 59 {
        return None;
    }
    let h = match ap {
        Some("pm") if h < 12 => h + 12,
        Some("am") if h == 12 => 0,
        _ => h,
    };
    Some((
        h,
        m,
        ap.is_some() || h > 12 || t.contains(':') && h >= 13,
        used,
    ))
}

/// Pull a time expression out of a reminder. Returns (text, date, "HH:MM", every_min, daily, guessed).
fn when(rest: &str, now: &Now) -> (String, String, String, u32, bool, bool) {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let mut keep = vec![true; words.len()];
    let mut date = now.date.clone();
    let mut at: Option<(u32, u32, bool)> = None;
    let mut in_min: Option<u32> = None;
    let mut every = 0;
    let mut daily = false;
    let mut tomorrow = false;
    let mut on_day: Option<String> = None; // "on friday"
    let mut part: Option<u32> = None; // default hour from "tonight", "morning"...
    let w = |i: usize| {
        words
            .get(i)
            .map(|s| s.trim_matches(|c: char| ",.!?".contains(c)))
    };
    let unit = |u: &str| -> Option<u32> {
        match u {
            "minute" | "minutes" | "min" | "mins" => Some(1),
            "hour" | "hours" | "hr" | "hrs" => Some(60),
            _ => None,
        }
    };
    let mut i = 0;
    while i < words.len() {
        let cur = w(i).unwrap_or("");
        match cur {
            "this" | "in"
                if matches!(
                    w(if w(i + 1) == Some("the") { i + 2 } else { i + 1 }),
                    Some("morning") | Some("afternoon") | Some("evening")
                ) =>
            {
                let used = if w(i + 1) == Some("the") { 3 } else { 2 };
                part = Some(match w(i + used - 1) {
                    Some("morning") => 9,
                    Some("afternoon") => 15,
                    _ => 19,
                });
                keep[i..i + used].iter_mut().for_each(|k| *k = false);
                i += used;
                continue;
            }
            "noon" | "midnight" => {
                at = Some((if cur == "noon" { 12 } else { 0 }, 0, true));
                keep[i] = false;
                if i > 0 && w(i - 1) == Some("at") {
                    keep[i - 1] = false;
                }
            }
            "in" if w(i + 1) == Some("half")
                && w(i + 2) == Some("an")
                && w(i + 3) == Some("hour") =>
            {
                in_min = Some(30);
                keep[i..i + 4].iter_mut().for_each(|k| *k = false);
                i += 4;
                continue;
            }
            "in" => {
                if let (Some(n), Some(u)) = (w(i + 1).and_then(num_word), w(i + 2).and_then(unit)) {
                    in_min = Some(n * u);
                    keep[i..i + 3].iter_mut().for_each(|k| *k = false);
                    i += 3;
                    continue;
                }
            }
            "every" => {
                if let Some(u) = w(i + 1).and_then(unit) {
                    every = u;
                    keep[i..i + 2].iter_mut().for_each(|k| *k = false);
                    i += 2;
                    continue;
                }
                if let (Some(n), Some(u)) = (w(i + 1).and_then(num_word), w(i + 2).and_then(unit)) {
                    every = n * u;
                    keep[i..i + 3].iter_mut().for_each(|k| *k = false);
                    i += 3;
                    continue;
                }
                if matches!(
                    w(i + 1),
                    Some("day") | Some("morning") | Some("evening") | Some("night")
                ) {
                    daily = true;
                    part = match w(i + 1) {
                        Some("morning") => Some(9),
                        Some("evening") => Some(19),
                        Some("night") => Some(21),
                        _ => part,
                    };
                    keep[i..i + 2].iter_mut().for_each(|k| *k = false);
                    i += 2;
                    continue;
                }
            }
            "daily" => {
                daily = true;
                keep[i] = false;
            }
            "at" | "by" | "around" => {
                // "look at a house" is not one o'clock.
                if let Some((h, m, exp, used)) = w(i + 1).filter(|t| !matches!(*t, "a" | "an")).and_then(|t| clock(t, w(i + 2))) {
                    at = Some((h, m, exp));
                    keep[i..i + 1 + used].iter_mut().for_each(|k| *k = false);
                    i += 1 + used;
                    continue;
                }
            }
            "tomorrow" => {
                tomorrow = true;
                keep[i] = false;
            }
            "today" => keep[i] = false,
            "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" | "sunday" => {
                if let Some(d) = crate::ai::line_due(cur, &now.date) {
                    on_day = Some(d);
                    keep[i] = false;
                    if i > 0 && w(i - 1) == Some("on") {
                        keep[i - 1] = false;
                    }
                }
            }
            "tonight" => {
                part = Some(21);
                keep[i] = false;
            }
            "morning" | "afternoon" | "evening" if i > 0 && !keep[i - 1] => {
                part = Some(match cur {
                    "morning" => 9,
                    "afternoon" => 15,
                    _ => 19,
                });
                keep[i] = false;
            }
            _ => {
                // bare "6pm" / "18:30" without "at"
                let spaced = matches!(w(i + 1), Some("am" | "pm"));
                if spaced
                    || cur.ends_with("am")
                    || cur.ends_with("pm")
                    || (cur.contains(':') && cur.len() <= 5)
                {
                    if let Some((h, m, exp, used)) = clock(cur, w(i + 1)) {
                        at = Some((h, m, exp));
                        keep[i..i + used].iter_mut().for_each(|k| *k = false);
                        i += used;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    let text: Vec<&str> = words
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(w, _)| *w)
        .collect();
    let mut text = text.join(" ");
    for p in ["to ", "that ", "about ", "me to "] {
        if let Some(r) = text.strip_prefix(p) {
            text = r.to_string();
        }
    }
    let text = text
        .trim_matches(|c: char| c.is_whitespace() || ",.!?;".contains(c))
        .to_string();

    let now_min = now.hour * 60 + now.minute;
    let mut guessed = false;
    let (h, m) = if let Some(n) = in_min {
        let t = now_min + n.clamp(1, 24 * 60);
        if t >= 24 * 60 {
            date = add_days(&now.date, 1);
        }
        ((t / 60) % 24, t % 60)
    } else if every > 0 {
        let t = now_min + every;
        ((t / 60) % 24, t % 60)
    } else if let Some((h, m, exp)) = at {
        let mut h = h;
        if !exp && h < 12 {
            // "at 6": the next 6 o'clock that's still ahead (6 pm in the evening, 6 am tomorrow)
            if part.is_some_and(|p| p >= 15)
                || (!tomorrow && h * 60 + m <= now_min && (h + 12) * 60 + m > now_min)
            {
                h += 12;
            }
        }
        if tomorrow || (!daily && h * 60 + m <= now_min) {
            date = add_days(&now.date, 1);
        }
        (h, m)
    } else if let Some(p) = part {
        if tomorrow || p * 60 <= now_min {
            date = add_days(&now.date, 1);
        }
        (p, 0)
    } else if tomorrow {
        date = add_days(&now.date, 1);
        (9, 0)
    } else {
        guessed = true; // no time given: in 30 minutes
        let t = now_min + 30;
        if t >= 24 * 60 {
            date = add_days(&now.date, 1);
        }
        ((t / 60) % 24, t % 60)
    };
    if let Some(d) = on_day {
        date = d; // a named weekday wins; the time of day still applies
        if in_min.is_none() && at.is_none() && part.is_none() {
            return (text, date, "09:00".into(), every, daily, false);
        }
    }
    (text, date, format!("{h:02}:{m:02}"), every, daily, guessed)
}

fn task_due(title: &str, now: &Now) -> (String, Option<String>) {
    let mut t = title.trim().to_string();
    let mut due = None;
    for (suf, d) in [
        (" for tomorrow", Some(1)),
        (" by tomorrow", Some(1)),
        (" tomorrow", Some(1)),
        (" for today", Some(0)),
        (" by today", Some(0)),
        (" today", Some(0)),
        (" tonight", Some(0)),
    ] {
        if let Some(r) = t.strip_suffix(suf) {
            due = d.map(|n| add_days(&now.date, n));
            t = r.to_string();
            break;
        }
    }
    (
        t.trim_matches(|c: char| c.is_whitespace() || ",.!?;:\"'".contains(c))
            .to_string(),
        due,
    )
}

fn split_items(s: &str) -> Vec<String> {
    s.replace(", and ", ", ")
        .replace(" and ", ", ")
        .split(", ")
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

fn parse_task(c: &str, now: &Now) -> Option<Vec<Cmd>> {
    let mk = |title: &str, plural: bool| -> Option<Vec<Cmd>> {
        let (t, due) = task_due(title, now);
        let items = if plural { split_items(&t) } else { vec![t] };
        let v: Vec<Cmd> = items
            .into_iter()
            .filter(|t| t.len() >= 2)
            .map(|title| Cmd::Task {
                title,
                due: due.clone(),
            })
            .collect();
        (!v.is_empty()).then_some(v)
    };
    // "add X to my (task) list / tasks / todo"
    for tail in [
        " to my task list",
        " to my todo list",
        " to my to do list",
        " to my list",
        " to the list",
        " to my tasks",
        " to tasks",
        " to my todo",
        " to the task list",
    ] {
        for head in ["add ", "put "] {
            if let Some(mid) = c.strip_prefix(head).and_then(|r| r.split_once(tail)) {
                let after = mid.1.trim();
                let title = if after.is_empty() {
                    mid.0.to_string()
                } else {
                    format!("{} {}", mid.0, after)
                };
                return mk(&title, false);
            }
        }
    }
    if let Some(r) = c.strip_prefix("put ") {
        if let Some((t, _)) = r.split_once(" on my") {
            return mk(t, false);
        }
    }
    // "add (a/an/the) (new) task(s) (to/called/named/:) X", "new task X", "todo X"
    let mut r = c;
    let mut plural = false;
    let mut hit = false;
    if let Some(x) = r.strip_prefix("add ") {
        r = x;
        for a in ["a ", "an ", "the ", "some ", "these ", "this "] {
            r = r.strip_prefix(a).unwrap_or(r);
        }
        r = r.strip_prefix("new ").unwrap_or(r);
        for (k, p) in [
            ("tasks", true),
            ("task", false),
            ("todos", true),
            ("todo", false),
            ("reminder", false),
        ] {
            if let Some(x) = r.strip_prefix(k) {
                r = x;
                plural = p;
                hit = true;
                break;
            }
        }
        if !hit {
            // plain "add X": not for timers etc.
            if [
                "timer",
                "pomodoro",
                "stopwatch",
                "minute",
                "song",
                "playlist",
                "queue",
            ]
            .iter()
            .any(|w| r.contains(w))
            {
                return None;
            }
            return mk(r, false);
        }
    } else if let Some(x) = c
        .strip_prefix("new task")
        .or_else(|| c.strip_prefix("todo "))
        .or_else(|| c.strip_prefix("to do "))
    {
        r = x;
    } else {
        return None;
    }
    let r = r.trim_start_matches([':', ' ', ',']);
    let r = ["to ", "called ", "named ", "for ", "saying ", "that says "]
        .iter()
        .find_map(|p| r.strip_prefix(p))
        .unwrap_or(r);
    mk(r, plural)
}

fn parse_habit(c: &str, now: &Now) -> Option<Vec<Cmd>> {
    let mut rest = None;
    for head in [
        "add a new habit",
        "add new habit",
        "add a habit",
        "add habit",
        "new habit",
        "start a habit",
        "start the habit",
        "start a new habit",
        "create a habit",
        "create habit",
    ] {
        if let Some(r) = c.strip_prefix(head) {
            rest = Some(r);
            break;
        }
    }
    if rest.is_none() {
        // "track meditation daily" / "track reading every day"
        if let Some(r) = c.strip_prefix("track ") {
            if r.contains("daily") || r.contains("every day") || r.contains("everyday") {
                rest = Some(r);
            }
        }
    }
    let r = rest?.trim_start_matches([':', ' ', ',']);
    let r = ["of ", "to ", "called ", "named ", "for "]
        .iter()
        .find_map(|p| r.strip_prefix(p))
        .unwrap_or(r);
    let r = r.replace(" everyday", " every day");
    let (name, _, time, _, _, guessed) = when(&r, now);
    let name = name
        .trim_end_matches(" daily")
        .trim_end_matches(" every day")
        .trim()
        .to_string();
    if name.len() < 2 {
        return None;
    }
    // "at 7" -> keep the clock time; no time given -> no nudge
    let has_time = !guessed
        && (r.contains(" at ")
            || r.contains("am")
            || r.contains("pm")
            || r.contains("morning")
            || r.contains("evening")
            || r.contains("night"));
    Some(vec![Cmd::Habit {
        name,
        time: has_time.then_some(time),
    }])
}

/// "show the clock", "switch to music screen", "show your face", "go to focus view"
fn parse_screen(c: &str) -> Option<Vec<Cmd>> {
    if c.split_whitespace().count() > 8 {
        return None;
    }
    let verb = ["show", "switch", "go to", "change", "display", "put"]
        .iter()
        .any(|v| c.starts_with(v));
    if !verb {
        return None;
    }
    let has = |w: &str| c.split(|ch: char| !ch.is_alphanumeric()).any(|x| x == w);
    // "show me the time complexity of..." is a question, not a screen.
    if c.starts_with("show me") && !has("screen") && !has("clock") {
        return None;
    }
    let view = if has("clock") || (has("time") && c.split_whitespace().count() <= 4) {
        "clock"
    } else if has("music") || has("song") || has("spotify") || has("player") {
        "music"
    } else if has("focus") || has("pomodoro") || has("timer") {
        "focus"
    } else if has("life") || has("weeks") {
        "life"
    } else if has("face") || has("eyes") || has("yourself") {
        "face"
    } else if has("auto") || has("automatic") || has("default") || has("normal") {
        "auto"
    } else {
        return None;
    };
    Some(vec![Cmd::Screen { view: view.into() }])
}

fn parse_time_question(c: &str) -> Option<Vec<Cmd>> {
    let q = c.trim().trim_end_matches(['?', '.', '!']).trim();
    if matches!(
        q,
        "समय क्या है"
            | "अभी समय क्या है"
            | "कितने बजे हैं"
            | "अभी कितने बजे हैं"
            | "समय बताओ"
            | "अभी समय बताओ"
            | "टाइम क्या है"
            | "अभी टाइम क्या है"
            | "time kya hai"
            | "abhi time kya hai"
            | "samay kya hai"
            | "abhi kitne baje hain"
            | "kitne baje hain"
            | "time batao"
            | "abhi time batao"
    ) {
        return Some(vec![Cmd::TimeHindi]);
    }
    matches!(
        q,
        "what time"
            | "what time is it"
            | "what time is it now"
            | "what's the time"
            | "what's the time now"
            | "whats the time"
            | "whats the time now"
            | "what is the time"
            | "what is the time now"
            | "tell me the time"
            | "tell me what time it is"
            | "current time"
            | "time now"
    )
    .then_some(vec![Cmd::Time])
}

/// Nyxie's short typed reminder line.
pub fn reminder_line(text: &str) -> String {
    format!("Nyah, reminder: {text} :3")
}

/// Desk-display eye colors and animations.
fn parse_face(c: &str) -> Option<Vec<Cmd>> {
    if c.split_whitespace().count() > 9 {
        return None;
    }
    let has = |w: &str| c.split(|ch: char| !ch.is_alphanumeric()).any(|x| x == w);
    if has("eyes") || has("eye") {
        let theme = if has("pink") || has("sakura") {
            "sakura"
        } else if has("green") || has("matrix") {
            "matrix"
        } else if has("mint") || has("teal") {
            "mint"
        } else if has("orange") || has("sunset") || has("red") {
            "sunset"
        } else if has("blue") || has("cyan") || has("ice") {
            "ice"
        } else if has("white") || has("mono") {
            "mono"
        } else {
            ""
        };
        if !theme.is_empty()
            && (c.starts_with("make")
                || c.starts_with("change")
                || c.starts_with("set")
                || c.starts_with("use")
                || c.starts_with("turn"))
        {
            return Some(vec![Cmd::EyeColor {
                theme: theme.into(),
            }]);
        }
    }
    let last = c
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_matches(|ch: char| !ch.is_alphanumeric());
    if c.starts_with("do ") || c.starts_with("show ") || c.starts_with("make ") {
        for (w, name) in [
            ("rainbow", "rainbow"),
            ("glitch", "glitch"),
            ("cry", "cry"),
            ("crying", "cry"),
            ("star", "starry"),
            ("stars", "starry"),
            ("starry", "starry"),
            ("wink", "wink"),
            ("laugh", "laugh"),
            ("dizzy", "dizzy"),
            ("nod", "nod"),
            ("yawn", "yawn"),
        ] {
            if last == w {
                return Some(vec![Cmd::Anim { name: name.into() }]);
            }
        }
    }
    None
}

fn pet(path: &str, body: serde_json::Value) -> bool {
    crate::device::post_async(path, body)
}

fn parse_clause(c: &str, now: &Now) -> Option<Vec<Cmd>> {
    if let Some(v) = parse_face(c) {
        return Some(v);
    }
    if let Some(v) = parse_time_question(c) {
        return Some(v);
    }
    if let Some(v) = parse_screen(c) {
        return Some(v);
    }
    // Habits list
    if c.contains("habit")
        && [
            "what",
            "read",
            "list",
            "show",
            "tell",
            "my habit",
            "remind me of",
            "which",
        ]
        .iter()
        .any(|k| c.starts_with(k))
    {
        return Some(vec![Cmd::HabitList]);
    }
    if let Some(v) = parse_habit(c, now) {
        return Some(v);
    }
    for p in [
        "i did ",
        "i've done ",
        "ive done ",
        "i have done ",
        "did my ",
        "check off ",
        "tick off ",
    ] {
        if let Some(q) = c.strip_prefix(p) {
            let q = q.strip_prefix("my ").unwrap_or(q);
            let q = q.strip_prefix("the ").unwrap_or(q);
            let q = q
                .trim_end_matches(" today")
                .trim_end_matches(" habit")
                .trim_end_matches(" task")
                .trim();
            if q.len() >= 2 && !vague(q) {
                return Some(vec![Cmd::Did {
                    query: q.to_string(),
                }]);
            }
        }
    }
    // Read the list (also "remind me of today's tasks").
    let list_words = [
        "task list",
        "my tasks",
        "my list",
        "today's tasks",
        "todays tasks",
        "my todo",
        "what do i have",
    ];
    let is_list_q = [
        "what",
        "read",
        "list",
        "show",
        "tell",
        "remind me of",
        "remind me about",
        "remind me what",
        "today's",
        "todays",
        "my task",
    ]
    .iter()
    .any(|k| c.starts_with(k))
        || c == "task list";
    if is_list_q && list_words.iter().any(|w| c.contains(w)) {
        return Some(vec![Cmd::List]);
    }
    // Reminders
    for head in [
        "remind me to ",
        "remind me ",
        "set a reminder to ",
        "set a reminder for ",
        "set a reminder ",
        "set reminder to ",
        "reminder to ",
        "add a reminder to ",
        "add a reminder for ",
        "add reminder to ",
        "create a reminder to ",
        "create a reminder for ",
        "set an alarm for ",
        "wake me up ",
    ] {
        if let Some(rest) = c.strip_prefix(head) {
            let (text, date, time, every_min, daily, guessed) = when(rest, now);
            if text.len() < 2 {
                return None;
            }
            // A date we cannot parse must not silently become "in 30 minutes".
            let unparsed = ["day", "days", "week", "weeks", "month", "months", "year", "couple"];
            if guessed && text.split_whitespace().any(|word| unparsed.contains(&word)) {
                return None;
            }
            return Some(vec![Cmd::Remind {
                text,
                date,
                time,
                every_min,
                daily,
                guessed,
            }]);
        }
    }
    // Done
    if let Some(r) = c.strip_prefix("mark ") {
        for s in [
            " as done",
            " as complete",
            " as completed",
            " as finished",
            " done",
            " complete",
            " completed",
            " finished",
        ] {
            if let Some(q) = r.strip_suffix(s) {
                if vague(q.trim()) {
                    return None;
                }
                return Some(vec![Cmd::Done {
                    query: q.trim().to_string(),
                }]);
            }
        }
        return None;
    }
    for p in [
        "i finished ",
        "finished ",
        "i completed ",
        "completed ",
        "done with ",
        "i'm done with ",
        "im done with ",
    ] {
        if let Some(q) = c.strip_prefix(p) {
            let q = q
                .strip_prefix("the ")
                .or_else(|| q.strip_prefix("my "))
                .unwrap_or(q)
                .trim_end_matches(" task")
                .trim();
            // "I finished it / that / everything": not a task name, let the brain answer.
            if q.chars().count() < 3 || vague(q) {
                return None;
            }
            return Some(vec![Cmd::Done {
                query: q.to_string(),
            }]);
        }
    }
    parse_task(c, now)
}

/// "I did it" names nothing; matching it as a substring would tick a random item.
fn vague(q: &str) -> bool {
    ["it", "that", "this", "them", "everything", "all", "work", "today", "you", "so", "one"].contains(&q)
}

/// All commands in `text`, or None if any part isn't a command (then the LLM handles it).
pub fn parse(text: &str, now: &Now) -> Option<Vec<Cmd>> {
    let s = normalize(crate::intent::command_body_raw(text));
    if s.is_empty() || text.lines().filter(|l| !l.trim().is_empty()).count() > 2 {
        return None;
    }
    let mut out = Vec::new();
    for c in clauses(&s) {
        out.extend(parse_clause(&c, now)?);
    }
    (!out.is_empty()).then_some(out)
}

pub fn parse_available(text: &str, now: &Now) -> Option<Vec<Cmd>> {
    let commands = parse(text, now)?;
    if commands.iter().any(|command| matches!(command, Cmd::Screen { .. } | Cmd::EyeColor { .. } | Cmd::Anim { .. }))
        && crate::device::current_base().is_none()
    {
        return None;
    }
    Some(commands)
}

fn speak_time(t: &str) -> String {
    let (h, m) = t
        .split_once(':')
        .map(|(h, m)| (h.parse::<u32>().unwrap_or(0), m.parse::<u32>().unwrap_or(0)))
        .unwrap_or((0, 0));
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    if m == 0 {
        format!("{h12} {ap}")
    } else {
        format!("{h12}:{m:02} {ap}")
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn join_and(items: &[String]) -> String {
    join_with(items, "and")
}

fn join_with(items: &[String], and: &str) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{} {and} {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

/// Nyxie currently uses short English text lines.
fn is_hi() -> bool {
    false
}

/// "18:00" -> "शाम 6 बजे"
fn hi_time(t: &str) -> String {
    let (h, m) = t
        .split_once(':')
        .map(|(h, m)| (h.parse::<u32>().unwrap_or(0), m.parse::<u32>().unwrap_or(0)))
        .unwrap_or((0, 0));
    let part = match h {
        4..=11 => "सुबह",
        12..=15 => "दोपहर",
        16..=19 => "शाम",
        _ => "रात",
    };
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if m == 0 {
        format!("{part} {h12} बजे")
    } else {
        format!("{part} {h12} बजकर {m} मिनट")
    }
}

fn join_hi(items: &[String]) -> String {
    join_with(items, "और")
}

/// Nyxie's short confirmation opener.
fn opener(seed: usize) -> &'static str {
    [
        "Done, nyah :3",
        "Got it, Mukul >w<",
        "Purrfect, done :3",
        "All set, nyah",
    ][seed % 4]
}

/// Same word, different ending: "meditation" ~ "meditate", "workouts" ~ "workout".
fn stem_eq(a: &str, b: &str) -> bool {
    let n = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    a == b || n >= 5 || (n >= 4 && n + 2 >= a.len().min(b.len()))
}

fn find_habit(habits: &[Habit], q: &str) -> Option<usize> {
    let q = q.to_lowercase();
    let words: Vec<&str> = q
        .split_whitespace()
        .filter(|w| w.len() > 2 && !["my", "the", "habit", "today"].contains(w))
        .collect();
    habits
        .iter()
        .position(|h| h.name.to_lowercase().contains(&q) || q.contains(&h.name.to_lowercase()))
        .or_else(|| {
            habits.iter().position(|h| {
                let n = h.name.to_lowercase();
                !words.is_empty()
                    && words
                        .iter()
                        .any(|w| n.split_whitespace().any(|hw| stem_eq(hw, w)))
            })
        })
}

fn find_task(tasks: &[Task], q: &str) -> Option<usize> {
    let q = q.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().filter(|w| w.len() > 2).collect();
    tasks
        .iter()
        .position(|t| !t.done && t.title.to_lowercase().contains(&q))
        .or_else(|| {
            tasks.iter().position(|t| {
                let tl = t.title.to_lowercase();
                !t.done
                    && !words.is_empty()
                    && words.iter().filter(|w| tl.contains(**w)).count() * 2 >= words.len()
            })
        })
}

/// Runs direct task commands and returns Nyxie's typed confirmation.
pub fn run(shared: &SharedRef, tx: &Sender<AppEvent>, cmds: &[Cmd], now: &Now) -> String {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    let mut sh = shared.lock().unwrap();
    let hi = is_hi();
    let mut said: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut changed = false;
    for c in cmds {
        match c {
            Cmd::Time => said.push(format!(
                "It's {}.",
                speak_time(&format!("{:02}:{:02}", now.hour, now.minute))
            )),
            // Hindi speech input is understood, but replies stay English by default.
            Cmd::TimeHindi => said.push(format!(
                "It's {}.",
                speak_time(&format!("{:02}:{:02}", now.hour, now.minute))
            )),
            Cmd::Task { title, due } => {
                let id = sh.store.new_id();
                let title = capitalize(title);
                let hard = [
                    "study",
                    "code",
                    "write",
                    "assignment",
                    "revise",
                    "project",
                    "learn",
                    "practice",
                ]
                .iter()
                .any(|w| title.to_lowercase().contains(w));
                sh.store.tasks.push(Task {
                    id,
                    title: title.clone(),
                    done: false,
                    done_on: None,
                    due: due.clone(),
                    est_min: 30,
                    priority: 1,
                    hard,
                });
                added.push(title);
                changed = true;
            }
            Cmd::Remind {
                text,
                date,
                time,
                every_min,
                daily,
                guessed,
            } => {
                let id = sh.store.new_id();
                let (kind, time_opt, date_opt) = if *every_min > 0 {
                    ("every", None, None)
                } else if *daily {
                    ("daily", Some(time.clone()), None)
                } else {
                    ("once", Some(time.clone()), Some(date.clone()))
                };
                sh.store.reminders.push(Reminder {
                    id,
                    text: text.clone(),
                    kind: kind.into(),
                    time: time_opt,
                    date: date_opt,
                    every_min: *every_min,
                    enabled: true,
                    last_fired: if *every_min > 0 {
                        crate::server::unix_now() as i64
                    } else {
                        0
                    },
                });
                changed = true;
                let tomorrow = *date != now.date;
                said.push(if hi {
                    let when = if *every_min > 0 {
                        if *every_min % 60 == 0 {
                            let h = every_min / 60;
                            if h == 1 {
                                "हर घंटे".to_string()
                            } else {
                                format!("हर {h} घंटे")
                            }
                        } else {
                            format!("हर {every_min} मिनट")
                        }
                    } else if *daily {
                        format!("रोज़ {}", hi_time(time))
                    } else if *guessed {
                        "30 मिनट में".to_string()
                    } else if tomorrow {
                        format!("कल {}", hi_time(time))
                    } else {
                        hi_time(time)
                    };
                    format!("मैं आपको {when} याद दिलाऊँगा: {text}।")
                } else {
                    let when = if *every_min > 0 {
                        if *every_min % 60 == 0 {
                            let h = every_min / 60;
                            if h == 1 {
                                "every hour".to_string()
                            } else {
                                format!("every {h} hours")
                            }
                        } else {
                            format!("every {every_min} minutes")
                        }
                    } else if *daily {
                        format!("every day at {}", speak_time(time))
                    } else if *guessed {
                        "in 30 minutes".to_string()
                    } else if tomorrow {
                        format!("tomorrow at {}", speak_time(time))
                    } else {
                        format!("at {}", speak_time(time))
                    };
                    format!("I'll remind you to {text} {when}.")
                });
            }
            Cmd::Habit { name, time } => {
                let id = sh.store.new_id();
                let name = capitalize(name);
                sh.store.habits.push(Habit {
                    id,
                    name: name.clone(),
                    time: time.clone(),
                    done_days: vec![],
                    nudged_on: None,
                });
                changed = true;
                said.push(match (hi, time) {
                    (true, Some(t)) => {
                        format!("नई आदत शुरू: {name}। रोज़ {} याद दिलाऊँगा।", hi_time(t))
                    }
                    (true, None) => format!("नई आदत शुरू: {name}। रोज़ निभाइए, मित्र!"),
                    (false, Some(t)) => format!(
                        "New habit: {name}. I'll nudge you every day at {}.",
                        speak_time(t)
                    ),
                    (false, None) => format!("New habit: {name}. Let's build that streak."),
                });
            }
            Cmd::Done { query } | Cmd::Did { query } => {
                // Habits first for "I did X", tasks first for "mark X done".
                let habit_first = matches!(c, Cmd::Did { .. });
                let task = find_task(&sh.store.tasks, query);
                let habit = find_habit(&sh.store.habits, query);
                let pick_habit = match (task, habit) {
                    (Some(_), Some(_)) => habit_first,
                    (None, Some(_)) => true,
                    _ => false,
                };
                if pick_habit {
                    let i = habit.unwrap();
                    let h = &mut sh.store.habits[i];
                    if !h.done_on(&now.date) {
                        h.done_days.push(now.date.clone());
                        h.done_days.sort();
                    }
                    let (name, streak) = (h.name.clone(), h.streak(&now.date));
                    changed = true;
                    said.push(if hi {
                        format!("{name} हो गया! {streak} दिन की streak, मित्र!")
                    } else {
                        format!("{name} checked off! {streak}-day streak.")
                    });
                } else if let Some(i) = task {
                    sh.store.tasks[i].done = true;
                    sh.store.tasks[i].done_on = Some(now.date.clone());
                    let title = sh.store.tasks[i].title.clone();
                    sh.store.day(&now.date).tasks_done += 1;
                    let _ = tx.send(AppEvent::TaskDone(title.clone()));
                    said.push(if hi {
                        format!("{title} पूरा हुआ। शाबाश!")
                    } else {
                        format!("Marked {title} as done.")
                    });
                    changed = true;
                } else {
                    said.push(if hi {
                        format!("दोस्त, {query} नाम का कोई task या आदत नहीं मिली।")
                    } else {
                        format!("I couldn't find a task or habit called {query}.")
                    });
                }
            }
            Cmd::List => {
                let mut open: Vec<&Task> = sh
                    .store
                    .tasks
                    .iter()
                    .filter(|t| {
                        !t.done && t.due.as_deref().map_or(true, |d| d <= now.date.as_str())
                    })
                    .collect();
                open.sort_by_key(|t| std::cmp::Reverse(t.priority));
                let titles: Vec<String> = open.iter().take(8).map(|t| t.title.clone()).collect();
                said.push(match (hi, titles.len()) {
                    (true, 0) => "आज की list खाली है। नया संकल्प लीजिए!".to_string(),
                    (true, n) => format!("आज आपके {n} tasks हैं: {}।", join_hi(&titles)),
                    (false, 0) => "Your list is clear for today.".to_string(),
                    (false, 1) => format!("You have one task today: {}.", titles[0]),
                    (false, n) => format!("You have {n} tasks today: {}.", join_and(&titles)),
                });
            }
            Cmd::Screen { view } => {
                crate::robot_media::stop_stream();
                let ok = pet("/api/view", serde_json::json!({ "view": view }));
                said.push(if ok {
                    format!("Nyah, showing {view} on the desk display :3")
                } else {
                    "The desk display is offline right now, nyah.".into()
                });
            }
            Cmd::EyeColor { theme } => {
                let ok = pet("/api/settings", serde_json::json!({ "theme": theme }));
                said.push(if ok {
                    format!("Desk-display eyes are {theme} now :3")
                } else {
                    "The desk display is offline, nyah.".into()
                });
            }
            Cmd::Anim { name } => {
                let ok = pet("/api/anim", serde_json::json!({ "name": name }));
                said.push(if ok {
                    format!("There you go, nyah! {name} :3")
                } else {
                    "The desk display is offline, nyah.".into()
                });
            }
            Cmd::HabitList => {
                let left: Vec<String> = sh
                    .store
                    .habits
                    .iter()
                    .filter(|h| !h.done_on(&now.date))
                    .map(|h| h.name.clone())
                    .collect();
                let total = sh.store.habits.len();
                said.push(match (hi, total, left.len()) {
                    (true, 0, _) => "अभी कोई आदत नहीं है। कहिए, add habit, और शुरू कीजिए!".to_string(),
                    (true, _, 0) => "आज की सारी आदतें पूरी! शाबाश मित्र!".to_string(),
                    (true, _, n) => format!("आज {n} आदतें बाकी हैं: {}।", join_hi(&left)),
                    (false, 0, _) => {
                        "You have no habits yet. Say add habit, then the name.".to_string()
                    }
                    (false, _, 0) => "All habits done for today. Nice!".to_string(),
                    (false, _, n) => format!("{n} habits left today: {}.", join_and(&left)),
                });
            }
        }
    }
    if changed {
        sh.store.save();
    }
    let mut parts = Vec::new();
    if changed {
        parts.push(opener(seed).to_string());
    }
    if !added.is_empty() {
        parts.push(match (hi, added.len()) {
            (true, 1) => format!("{} आपकी list में जुड़ गया।", added[0]),
            (true, n) => format!("{n} नए tasks जुड़ गए: {}।", join_hi(&added)),
            (false, 1) => format!("Added {} to your list.", added[0]),
            (false, _) => format!("Added {}.", join_and(&added)),
        });
    }
    parts.extend(said);
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Now {
        Now {
            date: "2026-12-02".into(),
            hour: 15,
            minute: 40,
        }
    }
    fn p(s: &str) -> Vec<Cmd> {
        parse(s, &now()).unwrap_or_else(|| panic!("not parsed: {s}"))
    }
    fn rem(c: &Cmd) -> (&str, &str, &str) {
        match c {
            Cmd::Remind {
                text, date, time, ..
            } => (text, date, time),
            _ => panic!("not a reminder: {c:?}"),
        }
    }

    #[test]
    fn reminder_and_task_in_one_sentence() {
        let v = p("Remind me to stretch at 6 pm and add a task to pay the wifi bill");
        assert_eq!(v.len(), 2);
        assert_eq!(rem(&v[0]), ("stretch", "2026-12-02", "18:00"));
        assert_eq!(
            v[1],
            Cmd::Task {
                title: "pay the wifi bill".into(),
                due: None
            }
        );
    }

    #[test]
    fn reminder_times() {
        assert_eq!(
            rem(&p("remind me to call mom in 20 minutes")[0]),
            ("call mom", "2026-12-02", "16:00")
        );
        assert_eq!(
            rem(&p("remind me at 6 to stretch")[0]),
            ("stretch", "2026-12-02", "18:00")
        );
        assert_eq!(
            rem(&p("remind me to submit the form tomorrow at 10 am")[0]),
            ("submit the form", "2026-12-03", "10:00")
        );
        assert_eq!(
            rem(&p("remind me to sleep tonight")[0]),
            ("sleep", "2026-12-02", "21:00")
        );
        assert_eq!(
            rem(&p("remind me to stretch at 6 p.m.")[0]),
            ("stretch", "2026-12-02", "18:00")
        );
        assert_eq!(
            rem(&p("remind me to take meds at 9:30")[0]),
            ("take meds", "2026-12-02", "21:30")
        );
        assert_eq!(
            rem(&p("remind me to wake up at 7 am")[0]),
            ("wake up", "2026-12-03", "07:00")
        );
        assert_eq!(
            rem(&p("set a reminder to drink water in half an hour")[0]),
            ("drink water", "2026-12-02", "16:10")
        );
        match &p("remind me to stretch")[0] {
            Cmd::Remind { guessed, time, .. } => assert!(*guessed && time == "16:10"),
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn repeating_reminders() {
        match &p("remind me to drink water every hour")[0] {
            Cmd::Remind {
                text, every_min, ..
            } => assert_eq!((text.as_str(), *every_min), ("drink water", 60)),
            c => panic!("{c:?}"),
        }
        match &p("remind me to journal every day at 10 pm")[0] {
            Cmd::Remind {
                text, daily, time, ..
            } => assert_eq!(
                (text.as_str(), *daily, time.as_str()),
                ("journal", true, "22:00")
            ),
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn tasks() {
        assert_eq!(
            p("add buy milk to my list"),
            vec![Cmd::Task {
                title: "buy milk".into(),
                due: None
            }]
        );
        assert_eq!(
            p("Hey Nyxie, please add pay rent tomorrow"),
            vec![Cmd::Task {
                title: "pay rent".into(),
                due: Some("2026-12-03".into())
            }]
        );
        let v = p("add tasks call mom, pay rent and book tickets");
        assert_eq!(v.len(), 3);
        assert_eq!(
            p("new task: finish the DSA sheet"),
            vec![Cmd::Task {
                title: "finish the dsa sheet".into(),
                due: None
            }]
        );
        // "and" inside a single task title is kept
        assert_eq!(
            p("add a task to buy bread and eggs"),
            vec![Cmd::Task {
                title: "buy bread and eggs".into(),
                due: None
            }]
        );
    }

    #[test]
    fn list_and_done() {
        assert_eq!(p("what's on my list"), vec![Cmd::List]);
        assert_eq!(p("remind me of today's tasks"), vec![Cmd::List]);
        assert_eq!(p("read my task list"), vec![Cmd::List]);
        assert_eq!(
            p("mark wifi bill as done"),
            vec![Cmd::Done {
                query: "wifi bill".into()
            }]
        );
        assert_eq!(
            p("I finished the wifi bill task"),
            vec![Cmd::Done {
                query: "wifi bill".into()
            }]
        );
    }

    #[test]
    fn habits() {
        assert_eq!(
            p("add a habit to meditate at 7 am"),
            vec![Cmd::Habit {
                name: "meditate".into(),
                time: Some("07:00".into())
            }]
        );
        assert_eq!(
            p("new habit: read 10 pages"),
            vec![Cmd::Habit {
                name: "read 10 pages".into(),
                time: None
            }]
        );
        assert_eq!(
            p("track pushups daily"),
            vec![Cmd::Habit {
                name: "pushups".into(),
                time: None
            }]
        );
        assert_eq!(
            p("I did my workout"),
            vec![Cmd::Did {
                query: "workout".into()
            }]
        );
        assert_eq!(p("what are my habits"), vec![Cmd::HabitList]);
        assert_eq!(
            p("add a habit to journal every day at 10 pm"),
            vec![Cmd::Habit {
                name: "journal".into(),
                time: Some("22:00".into())
            }]
        );
    }

    #[test]
    fn habit_matching() {
        let h = |n: &str| Habit {
            id: 1,
            name: n.into(),
            time: None,
            done_days: vec![],
            nudged_on: None,
        };
        let hs = vec![h("Read 10 pages"), h("Meditate")];
        assert_eq!(find_habit(&hs, "meditation"), Some(1));
        assert_eq!(find_habit(&hs, "reading"), Some(0));
        assert_eq!(find_habit(&hs, "workout"), None);
    }

    #[test]
    fn screens() {
        let s = |v: &str| vec![Cmd::Screen { view: v.into() }];
        assert_eq!(p("show the clock"), s("clock"));
        assert_eq!(p("switch to music screen"), s("music"));
        assert_eq!(p("show your face"), s("face"));
        assert_eq!(p("go to focus view"), s("focus"));
        assert_eq!(p("add buy milk to my list and show the clock").len(), 2);
        assert_eq!(p("show my tasks"), vec![Cmd::List]);
    }

    #[test]
    fn review_regressions() {
        let now = Now {
            date: "2026-12-04".into(),
            hour: 10,
            minute: 0,
        }; // a Friday
           // pasted 3-line list starting with "add" -> not one giant task (LLM/bulk path)
        assert!(parse("add these:\n- buy milk\n- call mom", &now).is_none());
        // pronouns are not task names
        assert!(parse("i finished it", &now).is_none());
        assert_eq!(
            parse("i finished my assignment", &now),
            Some(vec![Cmd::Done {
                query: "assignment".into()
            }])
        );
        // ordinary chat must not drive the robot
        assert!(parse("show me the time complexity of quicksort", &now)
            .map_or(true, |v| !matches!(v[0], Cmd::Screen { .. })));
        assert!(parse("play star wars", &now).map_or(true, |v| !matches!(v[0], Cmd::Anim { .. })));
        assert!(parse("make the color red in css", &now)
            .map_or(true, |v| !matches!(v[0], Cmd::EyeColor { .. })));
        // weekday reminders land on that day
        match parse("remind me to submit on monday at 5 pm", &now)
            .unwrap()
            .remove(0)
        {
            Cmd::Remind {
                text, date, time, ..
            } => {
                assert_eq!(
                    (text.as_str(), date.as_str(), time.as_str()),
                    ("submit", "2026-12-07", "17:00")
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn face_commands() {
        assert_eq!(
            p("make your eyes pink"),
            vec![Cmd::EyeColor {
                theme: "sakura".into()
            }]
        );
        assert_eq!(
            p("do a rainbow"),
            vec![Cmd::Anim {
                name: "rainbow".into()
            }]
        );
        assert_eq!(
            p("show the clock"),
            vec![Cmd::Screen {
                view: "clock".into()
            }]
        );
    }

    #[test]
    fn hindi_time() {
        assert_eq!(hi_time("18:00"), "शाम 6 बजे");
        assert_eq!(hi_time("07:30"), "सुबह 7 बजकर 30 मिनट");
        assert_eq!(hi_time("22:00"), "रात 10 बजे");
    }

    #[test]
    fn not_commands_go_to_the_llm() {
        assert!(parse("how are you doing today", &now()).is_none());
        assert!(parse("add 5 minutes to the timer", &now()).is_none());
    }

    #[test]
    fn everyday_english_does_the_right_thing() {
        for vague in ["I did it!", "mark it as done", "I'm done with you"] {
            assert!(parse(vague, &now()).is_none(), "{vague}");
        }
        for (said, at) in [
            ("set a reminder for 5 pm to call mom", "17:00"),
            ("Nixie, add a reminder to call mom at 5 pm", "17:00"),
            ("Hey, Nyx, remind me to call mom at noon", "12:00"),
        ] {
            match parse(said, &now()).as_deref() {
                Some([Cmd::Remind { text, time, .. }]) => assert_eq!((text.as_str(), time.as_str()), ("call mom", at), "{said}"),
                other => panic!("{said}: {other:?}"),
            }
        }
        match parse("remind me to look at a house at 6 pm", &now()).as_deref() {
            Some([Cmd::Remind { text, .. }]) => assert_eq!(text, "look at a house"),
            other => panic!("{other:?}"),
        }
        assert!(parse("remind me to pay rent in 2 days", &now()).is_none());
    }
}
