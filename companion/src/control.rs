//! Clicking a named control and pressing keys in the app the user used last.
//! Anything that could send, delete, buy or approve waits for a confirmation.

use std::time::Duration;

use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ExpandCollapsePatternId,
    UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId,
    UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TogglePatternId,
    UIA_TreeItemControlTypeId, UIA_CONTROLTYPE_ID,
};

use crate::desktop::{activate, runtime_id, target_is_foreground, window_elements_of};
use crate::server::{PendingAction, PendingApproval, SharedRef};
use crate::win::WindowTarget;

#[derive(Debug, PartialEq)]
pub enum Act<'a> {
    Click(&'a str),
    Key(&'static str),
}

/// `Waiting` means nothing happened yet: the user has to confirm.
pub enum Outcome {
    Done(String),
    Waiting(String),
}

/// (spoken name, modifiers, key, needs confirmation)
const KEYS: &[(&str, &[u8], u8, bool)] = &[
    ("enter", &[], 0x0D, true),
    ("space", &[], 0x20, true),
    ("delete", &[], 0x2E, true),
    ("backspace", &[], 0x08, true),
    ("escape", &[], 0x1B, false),
    ("tab", &[], 0x09, false),
    ("up", &[], 0x26, false),
    ("down", &[], 0x28, false),
    ("left", &[], 0x25, false),
    ("right", &[], 0x27, false),
    ("home", &[], 0x24, false),
    ("end", &[], 0x23, false),
    ("refresh", &[], 0x74, false),
    ("back", &[0x12], 0x25, false),
    ("new tab", &[0x11], b'T', false),
    ("close tab", &[0x11], b'W', true),
    ("save", &[0x11], b'S', false),
    ("copy", &[0x11], b'C', false),
    ("paste", &[0x11], b'V', false),
    ("select all", &[0x11], b'A', false),
    ("undo", &[0x11], b'Z', false),
    ("redo", &[0x11], b'Y', false),
    ("find", &[0x11], b'F', false),
];

fn key_name(spoken: &str) -> Option<&'static str> {
    let spoken = spoken.strip_prefix("the ").unwrap_or(spoken);
    let spoken = spoken.strip_suffix(" key").unwrap_or(spoken);
    let spoken = spoken.strip_suffix(" arrow").unwrap_or(spoken);
    let name = match spoken {
        "return" => "enter",
        "esc" => "escape",
        "space bar" | "spacebar" => "space",
        "control s" | "ctrl s" | "ctrl+s" => "save",
        "control c" | "ctrl c" | "ctrl+c" => "copy",
        "control v" | "ctrl v" | "ctrl+v" => "paste",
        "control a" | "ctrl a" | "ctrl+a" => "select all",
        "control z" | "ctrl z" | "ctrl+z" => "undo",
        "control f" | "ctrl f" | "ctrl+f" => "find",
        other => other,
    };
    KEYS.iter().map(|k| k.0).find(|k| *k == name)
}

pub fn parse(request: &str) -> Option<Act<'_>> {
    let body = crate::intent::command_body_raw(request).trim().trim_end_matches(['.', '!', '?']);
    let lower = body.to_ascii_lowercase();
    let phrase = match lower.as_str() {
        "go back" => Some("back"),
        "refresh" | "refresh the page" | "reload the page" => Some("refresh"),
        "new tab" | "open a new tab" => Some("new tab"),
        "close tab" | "close this tab" | "close the tab" => Some("close tab"),
        "save the file" | "save this file" => Some("save"),
        "copy that" | "copy it" => Some("copy"),
        "paste" | "paste it" => Some("paste"),
        "select all" | "select everything" => Some("select all"),
        "undo" | "undo that" => Some("undo"),
        _ => None,
    };
    if let Some(key) = phrase {
        return Some(Act::Key(key));
    }
    let (verb, pressing) = [("click on ", false), ("click ", false), ("tap on ", false), ("tap ", false), ("press ", true), ("hit ", true)]
        .into_iter()
        .find(|(verb, _)| lower.starts_with(verb))?;
    let mut start = verb.len();
    if pressing {
        if let Some(key) = key_name(&lower[start..]) {
            return Some(Act::Key(key));
        }
    }
    if lower[start..].starts_with("the ") {
        start += 4;
    }
    let mut end = lower.len();
    let mut named = false;
    for suffix in [" button", " link", " tab", " option", " menu"] {
        // "new tab" is the control's whole name, not "new" plus the word tab.
        if lower[start..end].ends_with(suffix) && !matches!(&lower[start..end - suffix.len()], "new" | "close" | "reopen") {
            end -= suffix.len();
            named = true;
            break;
        }
    }
    // "press on with the plan" is chat; pressing needs to name a control.
    if pressing && !named {
        return None;
    }
    let name = body[start..end].trim().trim_matches('"');
    (!name.is_empty() && name.chars().count() <= 80).then_some(Act::Click(name))
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Lower is better: exact, then starts with, then contains every word.
fn rank(control: &str, wanted: &str) -> Option<u8> {
    let (control, wanted) = (words(control), words(wanted));
    if wanted.is_empty() {
        None
    } else if control == wanted {
        Some(0)
    } else if control.starts_with(&wanted) {
        Some(1)
    } else {
        wanted.iter().all(|w| control.contains(w)).then_some(2)
    }
}

fn risky(name: &str) -> bool {
    const RISKY: &[&str] = &[
        "accept", "allow", "approve", "authorize", "buy", "checkout", "clear", "close", "confirm",
        "delete", "discard", "don", "donate", "empty", "erase", "exit", "format", "install",
        "merge", "ok", "order", "overwrite", "pay", "post", "publish", "purchase", "push", "quit",
        "remove", "reset", "restart", "run", "send", "share", "shut", "sign", "submit",
        "transfer", "uninstall", "unsubscribe", "wipe", "yes",
    ];
    words(name).iter().any(|w| RISKY.contains(&w.as_str()))
}

/// Terminals and agent apps: every click or key there needs confirmation.
fn guarded_app(exe: &str) -> bool {
    matches!(
        exe.to_ascii_lowercase().as_str(),
        "claude.exe" | "codex.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe"
            | "windowsterminal.exe" | "openconsole.exe" | "conhost.exe" | "wt.exe" | "regedit.exe"
    )
}

fn front_target(shared: &SharedRef) -> Result<WindowTarget, String> {
    let target = shared
        .lock()
        .map_err(|_| "Nyxie's state is busy")?
        .live
        .last_foreground
        .clone()
        .ok_or("I don't have an app window to work in yet.")?;
    activate(&target)?;
    if !target_is_foreground(&target, false) {
        return Err("I couldn't bring that app to the front.".into());
    }
    Ok(target)
}

fn stage(shared: &SharedRef, summary: String, target: WindowTarget, runtime_id: Vec<i32>, action: PendingAction) -> Result<Outcome, String> {
    let reply = format!("{summary}? Say “confirm” or “cancel”");
    shared.lock().map_err(|_| "Nyxie's state is busy")?.live.pending_approval = Some(PendingApproval {
        summary,
        target,
        runtime_id,
        action,
        expires_at: crate::server::unix_now() + 45,
    });
    Ok(Outcome::Waiting(reply))
}

const CLICKABLE: &[UIA_CONTROLTYPE_ID] = &[
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TreeItemControlTypeId,
];

pub(crate) fn activate_control(element: &IUIAutomationElement) -> Result<(), String> {
    let failed = |_| "That control didn't respond.".to_string();
    unsafe {
        if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            p.Invoke().map_err(failed)
        } else if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            p.Select().map_err(failed)
        } else if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            p.Toggle().map_err(failed)
        } else if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
            p.Expand().map_err(failed)
        } else {
            Err("Windows doesn't let me activate that control.".into())
        }
    }
}

/// Visible clickable controls with their names.
fn controls(target: &WindowTarget, mut keep: impl FnMut(&IUIAutomationElement, String)) -> Result<crate::desktop::ComApartment, String> {
    let (com, all) = window_elements_of(target, CLICKABLE)?;
    for element in all {
        // Hidden controls (a window's system menu) have no area on screen.
        let shown = unsafe { element.CurrentBoundingRectangle() }.is_ok_and(|r| r.right > r.left && r.bottom > r.top);
        if !shown || !unsafe { element.CurrentIsEnabled() }.is_ok_and(|on| on.0 != 0) {
            continue;
        }
        let Ok(name) = (unsafe { element.CurrentName() }) else { continue };
        keep(&element, name.to_string());
    }
    Ok(com)
}

/// Whether exactly one harmless control has this name, without touching the app.
pub fn sees(shared: &SharedRef, wanted: &str) -> bool {
    let target = shared.lock().ok().and_then(|sh| sh.live.last_foreground.clone());
    let Some(target) = target.filter(|target| !guarded_app(&target.exe) && !risky(wanted)) else {
        return false;
    };
    let mut matches = 0;
    controls(&target, |_, name| matches += usize::from(rank(&name, wanted) == Some(0) && !risky(&name))).is_ok() && matches == 1
}

/// The best-ranked controls for a name.
fn matching(target: &WindowTarget, wanted: &str) -> Result<(crate::desktop::ComApartment, Vec<(u8, String, IUIAutomationElement)>), String> {
    let mut best: Vec<(u8, String, IUIAutomationElement)> = Vec::new();
    let com = controls(target, |element, name| {
        let Some(score) = rank(&name, wanted) else { return };
        if best.first().is_some_and(|(held, ..)| score > *held) {
            return;
        }
        if best.first().is_some_and(|(held, ..)| score < *held) {
            best.clear();
        }
        best.push((score, name, element.clone()));
    })?;
    Ok((com, best))
}

/// A tab, or an item that is already selected: clicking it does little, so a
/// button with the same name wins (Chrome's "New Tab", Settings' "System").
fn passive(element: &IUIAutomationElement) -> bool {
    unsafe {
        element.CurrentControlType().is_ok_and(|kind| kind == UIA_TabItemControlTypeId)
            || element
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                .and_then(|p| p.CurrentIsSelected())
                .is_ok_and(|selected| selected.0 != 0)
    }
}

pub fn click(shared: &SharedRef, wanted: &str) -> Result<Outcome, String> {
    let target = front_target(shared)?;
    // Chromium builds its accessibility tree on first request, and a page or a
    // Store app just brought forward fills in late, so look again before giving up.
    let mut found = matching(&target, wanted);
    for _ in 0..2 {
        if found.as_ref().is_ok_and(|(_, best)| !best.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
        found = matching(&target, wanted);
    }
    // The apartment must outlive the elements, so it is bound before they are used.
    let (_com, mut best) = found?;
    if best.len() > 1 && best.iter().any(|(.., element)| !passive(element)) {
        best.retain(|(.., element)| !passive(element));
    }
    let result = match best.as_slice() {
        [] => Err(format!("I can't see anything called “{wanted}” in {}.", target.title)),
        [(_, name, element)] => {
            if risky(name) || risky(wanted) || guarded_app(&target.exe) {
                let id = runtime_id(element).ok_or("I couldn't pin that control down.")?;
                stage(shared, format!("Click “{name}” in {}", target.title), target.clone(), id, PendingAction::Click)
            } else {
                activate_control(element).map(|()| Outcome::Done(format!("clicked “{name}” in {}", target.title)))
            }
        }
        many => Err(format!(
            "{} controls match “{wanted}”: {}. Say the full name.",
            many.len(),
            many.iter().take(4).map(|(_, n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
        )),
    };
    best.clear();
    result
}

/// Run a click the user has confirmed, on exactly the control they were asked about.
pub fn click_confirmed(target: &WindowTarget, id: &[i32]) -> Result<String, String> {
    let mut found = None;
    let _com = controls(target, |element, name| {
        if found.is_none() && runtime_id(element).as_deref() == Some(id) {
            found = Some((name, element.clone()));
        }
    })?;
    let (name, element) = found.take().ok_or("That control is gone, so I didn't click.")?;
    activate_control(&element)?;
    Ok(format!("clicked “{name}” in {}", target.title))
}

pub fn send_key(name: &str, target: &WindowTarget) -> Result<String, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
    let &(_, modifiers, key, _) = KEYS.iter().find(|k| k.0 == name).ok_or("I don't press that key.")?;
    if !target_is_foreground(target, false) {
        return Err("The app moved out of the foreground, so I didn't press anything.".into());
    }
    // Arrows, Home, End and Delete are "extended" keys.
    let flags = if (0x23..=0x28).contains(&key) || key == 0x2E { KEYEVENTF_EXTENDEDKEY } else { 0 };
    unsafe {
        for &m in modifiers {
            keybd_event(m, 0, 0, 0);
        }
        keybd_event(key, 0, flags, 0);
        keybd_event(key, 0, flags | KEYEVENTF_KEYUP, 0);
        for &m in modifiers.iter().rev() {
            keybd_event(m, 0, KEYEVENTF_KEYUP, 0);
        }
    }
    std::thread::sleep(Duration::from_millis(60));
    Ok(format!("pressed {name} in {}", target.title))
}

pub fn press(shared: &SharedRef, name: &str) -> Result<Outcome, String> {
    let target = front_target(shared)?;
    let needs = KEYS.iter().any(|k| k.0 == name && k.3) || guarded_app(&target.exe);
    if needs {
        stage(shared, format!("Press {name} in {}", target.title), target, Vec::new(), PendingAction::Key(name.into()))
    } else {
        send_key(name, &target).map(Outcome::Done)
    }
}

pub fn run(shared: &SharedRef, act: &Act) -> Result<Outcome, String> {
    match act {
        Act::Click(name) => click(shared, name),
        Act::Key(name) => press(shared, name),
    }
}

#[cfg(test)]
#[test]
fn reads_clicks_and_keys_and_guards_risky_ones() {
    assert!(matches!(parse("click new tab"), Some(Act::Click("new tab"))));
    assert!(matches!(parse("click the Downloads tab"), Some(Act::Click("Downloads"))));
    assert_eq!(parse("click on the Save button"), Some(Act::Click("Save")));
    assert_eq!(parse("Nyxie, click New Chat"), Some(Act::Click("New Chat")));
    assert_eq!(parse("press enter"), Some(Act::Key("enter")));
    assert_eq!(parse("hit the escape key"), Some(Act::Key("escape")));
    assert_eq!(parse("press the Play button"), Some(Act::Click("Play")));
    assert_eq!(parse("go back"), Some(Act::Key("back")));
    assert_eq!(parse("press on with the plan"), None);
    assert_eq!(parse("don't click Delete"), None);
    for name in ["Delete", "Send message", "Don't Save", "Allow once", "Yes, proceed", "Buy now"] {
        assert!(risky(name), "{name}");
    }
    for name in ["Save", "New Chat", "Play", "Downloads", "Bookmarks"] {
        assert!(!risky(name), "{name}");
    }
    assert_eq!(rank("Save", "save"), Some(0));
    assert_eq!(rank("Save As…", "save"), Some(1));
    assert_eq!(rank("Don't Save", "save"), Some(2));
    assert_eq!(rank("Savings", "save"), None);
}
