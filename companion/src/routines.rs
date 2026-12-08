//! User-authored routines. Each step resolves to an existing desktop action.

use std::path::Path;
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use crate::server::{unix_now, AppEvent, SharedRef};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Routine {
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", content = "value", rename_all = "snake_case")]
pub enum Step {
    App(String),
    File(String),
    Web(String),
    Note(String),
    Focus(u32),
    Folder(String),
    OpenType(String, String),
    Type(String),
    Scroll(String),
    Click(String),
    Key(String),
}

impl Step {
    pub fn label(&self) -> String {
        match self {
            Self::App(name) => format!("Open {name}"),
            Self::File(path) => format!("Open file {path}"),
            Self::Web(url) => format!("Open web {url}"),
            Self::Note(text) => format!("New Notepad note: {text}"),
            Self::Focus(minutes) => format!("Focus for {minutes} minutes"),
            Self::Folder(name) => format!("Open folder {name}"),
            Self::OpenType(app, text) => format!("Open {app} and type: {text}"),
            Self::Type(text) => format!("Type: {text}"),
            Self::Scroll(direction) => format!("Scroll {direction}"),
            Self::Click(name) => format!("Click {name}"),
            Self::Key(name) => format!("Press {name}"),
        }
    }

    fn run(&self, shared: &SharedRef, tx: &Sender<AppEvent>) -> Result<String, String> {
        match self {
            Self::App(heard) => crate::desktop::open_app(&app_name(shared, heard)),
            Self::Folder(name) => crate::desktop::open_folder(name),
            Self::OpenType(heard, text) => crate::desktop::open_app_and_type(&app_name(shared, heard), text),
            Self::Type(text) => crate::desktop::type_into_focused_control(text),
            Self::Scroll(direction) => crate::desktop::scroll(shared, direction, 3),
            Self::Click(name) => finished(crate::control::click(shared, name)),
            Self::Key(name) => finished(crate::control::press(shared, name)),
            Self::File(path) => crate::desktop::open_file(path),
            Self::Web(url) => crate::desktop::open_browser_tab(url),
            Self::Note(text) => crate::desktop::open_notepad_and_type(text),
            Self::Focus(minutes) => {
                shared.lock().map_err(|_| "Nyxie's settings are busy.")?.live.focus_until =
                    unix_now() + u64::from(*minutes) * 60;
                let _ = tx.send(AppEvent::FocusStarted(*minutes));
                Ok(format!("started focus for {minutes} minutes"))
            }
        }
    }
}

pub(crate) fn app_name(shared: &SharedRef, heard: &str) -> String {
    let heard = heard.to_lowercase();
    let learned = shared.lock().ok().and_then(|s| s.store.prefs.app_name_corrections.get(&heard).cloned());
    learned.unwrap_or_else(|| crate::intent::exact_app_alias(&heard).map_or(heard.clone(), str::to_owned))
}

pub(crate) fn sequence(body: &str) -> Result<Vec<Step>, String> {
    // Delimiters are recognized in the command, and a quoted argument can
    // contain spaces, semicolons or the word "then".
    let lower = body.to_ascii_lowercase();
    let mut start = 0;
    let mut quoted = false;
    let mut parts = Vec::new();
    for (i, ch) in body.char_indices() {
        if ch == '"' {
            quoted = !quoted;
        } else if !quoted && i >= start && (ch == ';' || lower[i..].starts_with(" then ")) {
            parts.push(body[start..i].trim());
            start = i + if ch == ';' { 1 } else { " then ".len() };
        }
    }
    if quoted {
        return Err("Close the quoted argument before the next step.".into());
    }
    parts.push(body[start..].trim());
    if parts.len() > 6 {
        return Err("A routine can have up to six steps.".into());
    }
    let steps = parts.into_iter().map(step).collect::<Result<Vec<_>, _>>()?;
    // Typing needs an app this sequence opened, never whatever happens to be in front.
    let mut opened = false;
    for step in &steps {
        if matches!(step, Step::Type(_) | Step::Click(_) | Step::Key(_)) && !opened {
            return Err("Open an app first, then type or click.".into());
        }
        opened |= matches!(step, Step::App(_) | Step::OpenType(..));
    }
    Ok(steps)
}

fn step(text: &str) -> Result<Step, String> {
    if text.is_empty() || text.chars().count() > 250 || text.chars().any(char::is_control) {
        return Err("Use a short explicit command for each step.".into());
    }
    let lower = text.to_ascii_lowercase();
    let argument = |prefix: &str| lower.starts_with(prefix).then(|| {
        let tail = text[prefix.len()..].trim();
        tail.strip_prefix('"').and_then(|tail| tail.strip_suffix('"')).unwrap_or(tail)
    });
    if let Some(path) = argument("open file ") {
        if Path::new(path).is_absolute() {
            return Ok(Step::File(path.to_owned()));
        }
        // “Open File Explorer” is a launch, even though it starts with “open file”.
        if crate::intent::exact_app_alias(&lower["open ".len()..]).is_none() {
            return Err("Give me the full path for each file in a routine.".into());
        }
    }
    if let Some(url) = argument("open web ").or_else(|| argument("open website ")) {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Include https:// or http:// in each routine web address.".into());
        }
        return Ok(Step::Web(url.to_owned()));
    }
    if let Some(text) = argument("new notepad note ").or_else(|| argument("open notepad and type ")) {
        if text.is_empty() {
            return Err("Give me the text for the Notepad note.".into());
        }
        return Ok(Step::Note(text.to_owned()));
    }
    if let Some(value) = lower.strip_prefix("focus for ") {
        let minutes = value.trim_end_matches(['.', '!', '?'])
            .strip_suffix(" minutes").or_else(|| value.strip_suffix(" minute"))
            .and_then(|value| value.trim().parse::<u32>().ok())
            .filter(|minutes| (1..=240).contains(minutes))
            .ok_or("Use 'focus for' followed by 1 to 240 minutes.")?;
        return Ok(Step::Focus(minutes));
    }
    if let Some((app, typed)) = crate::intent::open_and_type(text) {
        return Ok(Step::OpenType(app.to_owned(), typed.to_owned()));
    }
    if let Some(name) = crate::intent::folder_target(text) {
        return Ok(Step::Folder(name.to_owned()));
    }
    if let Some(typed) = argument("type ").filter(|typed| !typed.is_empty()) {
        return Ok(Step::Type(typed.to_owned()));
    }
    if matches!(lower.trim_end_matches(['.', '!', '?']), "scroll up" | "scroll down") {
        let direction = if lower.starts_with("scroll up") { "up" } else { "down" };
        return Ok(Step::Scroll(direction.to_owned()));
    }
    match crate::control::parse(text) {
        Some(crate::control::Act::Click(name)) => return Ok(Step::Click(name.to_owned())),
        Some(crate::control::Act::Key(name)) => return Ok(Step::Key(name.to_owned())),
        None => {}
    }
    if let Some(app) = crate::intent::app_launch_target(text) {
        // The generic parser also accepts 'start' and 'show'. Routines keep
        // those phrases free for non-launch actions, like timers.
        if lower.starts_with("open ") || lower.starts_with("launch ")
            || lower.ends_with(" kholo") || lower.ends_with(" खोलो")
        {
            return Ok(Step::App(app));
        }
    }
    Err(format!("I can't use “{text}” as a step. Use open app, open file, open web, new Notepad note, or focus for a number of minutes."))
}

/// A step that needs confirmation ends the routine there.
fn finished(result: Result<crate::control::Outcome, String>) -> Result<String, String> {
    match result? {
        crate::control::Outcome::Done(receipt) => Ok(receipt),
        crate::control::Outcome::Waiting(question) => Err(question),
    }
}

pub fn dispatch(
    shared: &SharedRef,
    tx: &Sender<AppEvent>,
    text: &str,
) -> Option<Result<(String, Vec<String>), String>> {
    let body = crate::intent::command_body_raw(text).trim();
    let lower = body.to_ascii_lowercase();
    let plain = lower.trim_end_matches(['.', '!', '?']);
    if let Some(prefix) = ["teach routine ", "create routine "].into_iter().find(|p| lower.starts_with(p)) {
        return Some((|| {
            let definition = &body[prefix.len()..];
            let definition_lower = definition.to_ascii_lowercase();
            let (at, separator) = [":", " to ", ","].into_iter()
                .filter_map(|separator| definition_lower.find(separator).map(|at| (at, separator)))
                .min_by_key(|(at, _)| *at)
                .ok_or("Try: teach routine coding: open File Explorer then open Calculator")?;
            let name = definition[..at].trim();
            let commands = definition[at + separator.len()..].trim();
            if !(2..=50).contains(&name.chars().count())
                || !name.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '\'' | '’'))
            {
                return Err("Give the routine a name between 2 and 50 characters.".into());
            }
            let steps = sequence(commands)?;
            let preview = steps.iter().enumerate().map(|(i, step)| format!("{}. {}", i + 1, step.label())).collect::<Vec<_>>().join("\n");
            shared.lock().map_err(|_| "Nyxie's settings are busy.")?.live.pending_routine =
                Some((Routine { name: name.to_owned(), steps }, unix_now() + 120));
            Ok((format!("“{name}” would do this:\n{preview}\nSay “save routine” to keep it, or “cancel routine”."), vec![]))
        })());
    }
    if matches!(plain, "save routine" | "cancel routine") {
        return Some((|| {
            let mut state = shared.lock().map_err(|_| "Nyxie's settings are busy.")?;
            let (routine, expires) = state.live.pending_routine.take().ok_or("There is no routine waiting for review.")?;
            if plain == "cancel routine" {
                return Ok(("Cancelled the routine preview.".into(), vec![]));
            }
            if unix_now() > expires {
                return Err("That preview expired. Teach me the routine again.".into());
            }
            let key = routine.name.to_lowercase();
            if state.store.routines.contains_key(&key) {
                return Err("A routine already has that name. Remove it in Settings or choose a new name.".into());
            }
            if state.store.routines.len() >= 24 {
                return Err("Remove a saved routine in Settings before adding another.".into());
            }
            let reply = format!("Saved “{}”. Say “run routine {}” when you're ready, nyah :3", routine.name, routine.name);
            state.store.routines.insert(key.clone(), routine);
            if state.store.save_checked().is_err() {
                state.store.routines.remove(&key);
                return Err("I couldn't save the routine to disk.".into());
            }
            Ok((reply, vec!["saved routine".into()]))
        })());
    }
    if let Some(name) = plain.strip_prefix("run routine ").or_else(|| plain.strip_prefix("start routine ")) {
        let routine = shared.lock().ok().and_then(|state| state.store.routines.get(&name.trim().to_lowercase()).cloned());
        return Some(match routine {
            Some(routine) => Ok(run(shared, tx, Some(&routine.name), &routine.steps)),
            None => Err(format!("I don't have a routine called “{name}”.")),
        });
    }
    let compound = lower.starts_with("open ") && (lower.contains(" then ") || lower.contains(';'));
    if compound {
        // Plain dictation can contain "then". Such a request uses its normal
        // dedicated route unless the complete sequence parses as desktop steps.
        match sequence(body) {
            Ok(steps) if steps.len() > 1 => return Some(Ok(run(shared, tx, None, &steps))),
            Err(error) if crate::intent::open_and_type(body).is_none() || lower.contains(" then open ") => {
                return Some(Err(error));
            }
            _ => {}
        }
    }
    None
}

fn run(shared: &SharedRef, tx: &Sender<AppEvent>, name: Option<&str>, steps: &[Step]) -> (String, Vec<String>) {
    let mut receipts = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        match crate::browser::without_asking(|| step.run(shared, tx)) {
            Ok(receipt) => {
                receipts.push(receipt);
                // A following scroll targets what this step just opened.
                crate::ai::remember_current_foreground(shared);
            }
            Err(error) => return (format!("I stopped at step {} of {}. {error} Completed {} steps.", index + 1, steps.len(), receipts.len()), receipts),
        }
    }
    let _ = tx.send(AppEvent::PetReaction(crate::pet_motion::Reaction::Celebrate));
    let heading = name.map_or_else(|| "Done".to_owned(), |name| format!("Finished “{name}”"));
    (format!("{heading}, nyah :3\n{}", receipts.join("\n")), receipts)
}

#[cfg(test)]
#[test]
fn parses_explicit_sequences_without_splitting_quoted_text() {
    let steps = sequence("open Calculator then new Notepad note \"First; then second\"; open web https://example.org").unwrap();
    assert_eq!(steps.len(), 3);
    assert!(matches!(&steps[1], Step::Note(text) if text == "First; then second"));
    assert!(sequence("open Calculator then delete an email").is_err());
    assert!(sequence("open Calculator then type 12; scroll down").is_ok());
    assert!(sequence("scroll down then type secret").is_err());
    assert!(matches!(&sequence("Open File Explorer then open Calculator").unwrap()[0], Step::App(app) if app == "file explorer"));
}
