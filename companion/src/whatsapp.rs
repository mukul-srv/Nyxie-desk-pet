//! Who a WhatsApp draft is for: a saved contact, an imported one, a spoken
//! number, or else the name searched inside WhatsApp itself.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, TreeScope_Descendants, UIA_EditControlTypeId, UIA_ListItemControlTypeId,
    UIA_SelectionItemPatternId, IUIAutomationSelectionItemPattern, IUIAutomationInvokePattern,
    UIA_InvokePatternId,
};

use crate::desktop::{send_unicode_text, target_is_foreground, window_automation, ComApartment};
use crate::win::WindowTarget;

pub type Contacts = BTreeMap<String, String>;

fn imported_path() -> PathBuf {
    crate::store::path().with_file_name("contacts.json")
}

pub fn imported() -> Contacts {
    std::fs::read_to_string(imported_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Names and numbers from a .vcf export. Numbers without a country code take
/// `country` (like "+91"); without one they are skipped, never guessed.
fn parse_vcf(vcf: &str, country: &str) -> (Contacts, usize) {
    // Long lines are folded onto the next line with a leading space.
    let unfolded = vcf.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let (mut contacts, mut skipped) = (Contacts::new(), 0);
    let (mut name, mut number) = (String::new(), None);
    for line in unfolded.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.rsplit('.').next().unwrap_or(key).to_ascii_uppercase();
        let field = key.split(';').next().unwrap_or("");
        match field {
            "BEGIN" => (name, number) = (String::new(), None),
            "FN" => name = value.replace('\\', "").trim().to_lowercase(),
            // The first number wins, but a mobile one replaces a landline.
            "TEL" if number.is_none() || key.contains("CELL") => {
                let mut digits: String = value.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
                if let Some(rest) = digits.strip_prefix("00") {
                    digits = format!("+{rest}");
                }
                if !digits.starts_with('+') && !country.is_empty() {
                    digits = format!("{country}{}", digits.trim_start_matches('0'));
                }
                number = crate::desktop::whatsapp_number(&digits).map(|d| format!("+{d}"));
            }
            "END" => match number.take() {
                Some(number) if !name.is_empty() && name.chars().count() <= 60 && contacts.len() < 5000 => {
                    contacts.insert(std::mem::take(&mut name), number);
                }
                _ => skipped += 1,
            },
            _ => {}
        }
    }
    (contacts, skipped)
}

/// Replaces the imported list. Returns (imported, skipped).
pub fn import(vcf: &str, country: &str) -> Result<(usize, usize), &'static str> {
    let country = country.trim().replace(' ', "");
    if !country.is_empty()
        && !(country.starts_with('+') && (2..=5).contains(&country.len()) && country[1..].bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Write the country code like +91.");
    }
    let (contacts, skipped) = parse_vcf(vcf, &country);
    if contacts.is_empty() {
        return Err("No usable numbers in that file. Add your country code and try again.");
    }
    let text = serde_json::to_string(&contacts).map_err(|_| "Couldn't save the contacts.")?;
    std::fs::write(imported_path(), text).map_err(|_| "Couldn't save the contacts.")?;
    Ok((contacts.len(), skipped))
}

#[derive(Debug, PartialEq)]
pub enum Who {
    Number { name: String, number: String, message: String },
    Several(Vec<String>),
    Unknown,
}

/// Names can be several words, so `first` and `message` are re-split here.
pub fn who(saved: &Contacts, imported: &Contacts, first: &str, message: &str) -> Who {
    let words: Vec<&str> = std::iter::once(first).chain(message.split_whitespace()).collect();
    // A spoken number: "plus 91 98765 43210 on my way".
    if first.starts_with('+') || first.eq_ignore_ascii_case("plus") {
        let mut digits = String::from("+");
        let mut used = 0;
        for word in &words {
            let part: String = word.chars().filter(char::is_ascii_digit).collect();
            let only_number = word.eq_ignore_ascii_case("plus")
                || word.chars().all(|c| c.is_ascii_digit() || "+-(),".contains(c));
            if !only_number || digits.len() + part.len() > 16 {
                break;
            }
            digits.push_str(&part);
            used += 1;
        }
        let rest = words[used..].join(" ");
        return match crate::desktop::whatsapp_number(&digits) {
            Some(number) if !rest.is_empty() => Who::Number { name: digits, number: format!("+{number}"), message: rest },
            _ => Who::Unknown,
        };
    }
    // Longest full name first, so "Arpit Walia hi" beats "Arpit".
    for take in (1..=words.len().min(4)).rev() {
        if take >= words.len() {
            continue;
        }
        let name = words[..take].join(" ").to_lowercase();
        if let Some(number) = saved.get(&name).or_else(|| imported.get(&name)) {
            return Who::Number { name, number: number.clone(), message: words[take..].join(" ") };
        }
    }
    // A first name alone, if only one imported contact has it.
    let first = first.to_lowercase();
    let matches: Vec<(&String, &String)> = imported
        .iter()
        .filter(|(name, _)| name.split_whitespace().next() == Some(first.as_str()))
        .collect();
    match matches.as_slice() {
        [] => Who::Unknown,
        [(name, number)] => Who::Number { name: (*name).clone(), number: (*number).clone(), message: message.into() },
        many => Who::Several(many.iter().take(5).map(|(name, _)| (*name).clone()).collect()),
    }
}

fn elements(target: &WindowTarget) -> Result<(ComApartment, Vec<(IUIAutomationElement, i32, String)>), String> {
    let (com, automation, root) = window_automation(target)?;
    let all = unsafe { automation.CreateTrueCondition().and_then(|c| root.FindAll(TreeScope_Descendants, &c)) }
        .map_err(|_| "I couldn't read WhatsApp's controls.")?;
    let found = (0..unsafe { all.Length() }.unwrap_or(0).min(3000))
        .filter_map(|index| unsafe { all.GetElement(index) }.ok())
        .filter_map(|element| {
            let kind = unsafe { element.CurrentControlType() }.ok()?.0;
            let name = unsafe { element.CurrentName() }.ok()?.to_string().to_lowercase();
            Some((element, kind, name))
        })
        .collect();
    Ok((com, found))
}

/// Retry while WhatsApp renders.
fn wait_for<T>(mut look: impl FnMut() -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(found) = look()? {
            return Ok(Some(found));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Focus an edit box whose label contains `label`, then type into it.
fn type_in_box(target: &WindowTarget, label: &str, check: impl Fn(&str) -> bool, text: &str) -> Result<bool, String> {
    let done = wait_for(|| {
        let (_com, found) = elements(target)?;
        let Some((element, _, _)) = found
            .iter()
            .find(|(_, kind, name)| *kind == UIA_EditControlTypeId.0 && name.contains(label) && check(name))
        else {
            return Ok(None);
        };
        unsafe { element.SetFocus() }.map_err(|_| "WhatsApp wouldn't focus that box.")?;
        std::thread::sleep(Duration::from_millis(150));
        if !unsafe { element.CurrentHasKeyboardFocus() }.is_ok_and(|f| f.0 != 0) || !target_is_foreground(target, false) {
            return Ok(None);
        }
        send_unicode_text(text, target)?;
        Ok(Some(()))
    })?;
    Ok(done.is_some())
}

/// Find the chat by name inside WhatsApp and leave the message unsent in it.
pub fn draft_by_search(name: &str, message: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    if name.chars().count() > 60 || message.chars().count() > 500 || message.chars().any(char::is_control) {
        return Err("Keep the name short and the message to one line.".into());
    }
    crate::desktop::open_app("WhatsApp")?;
    let target = crate::win::target_for_hwnd(unsafe { GetForegroundWindow() } as isize)
        .filter(|t| t.exe.to_ascii_lowercase().starts_with("whatsapp"))
        .ok_or("WhatsApp didn't come to the front.")?;
    if !type_in_box(&target, "search", |_| true, name)? {
        return Err("I couldn't find WhatsApp's search box. Import your contacts in Settings instead.".into());
    }
    let wanted = name.to_lowercase();
    // Results render after the typing settles.
    std::thread::sleep(Duration::from_millis(900));
    let opened = wait_for(|| {
        let (_com, found) = elements(&target)?;
        let hits: Vec<_> = found
            .iter()
            .filter(|(_, kind, label)| {
                *kind == UIA_ListItemControlTypeId.0
                    && label.strip_prefix(&wanted).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
            })
            .collect();
        match hits.as_slice() {
            [] => Ok(None),
            [(element, ..)] => unsafe {
                if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    p.Invoke()
                } else {
                    element
                        .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                        .and_then(|p| p.Select())
                }
                .map(Some)
                .map_err(|_| "WhatsApp wouldn't open that chat.".to_string())
            },
            _ => Err(format!("More than one chat starts with {name}. Say the full name.")),
        }
    })?;
    if opened.is_none() {
        return Err(format!("I didn't find one clear chat for {name}. Check the spelling or import your contacts."));
    }
    // "Type a message to <name>" must be the person asked for, when it names anyone.
    let right_chat = |label: &str| !label.contains("message to ") || label.contains(&wanted);
    if !type_in_box(&target, "message", right_chat, message)? {
        return Err("The chat is open, but I couldn't verify its message box, so I typed nothing.".into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn reads_contact_files_and_picks_recipients() {
    let vcf = "BEGIN:VCARD\r\nFN:Arpit Walia\r\nTEL;TYPE=CELL:98765 43210\r\nEND:VCARD\r\nBEGIN:VCARD\r\nFN:Arpit Shah\r\nitem1.TEL:+44 20 7946 0958\r\nEND:VCARD\r\nBEGIN:VCARD\r\nFN:No Number\r\nEND:VCARD\r\n";
    let (contacts, skipped) = parse_vcf(vcf, "+91");
    assert_eq!((contacts.len(), skipped), (2, 1));
    assert_eq!(contacts["arpit walia"], "+919876543210");
    assert_eq!(parse_vcf(vcf, "").0.len(), 1);
    let none = Contacts::new();
    assert!(matches!(who(&none, &contacts, "Arpit", "Walia see you"), Who::Number { message, .. } if message == "see you"));
    assert!(matches!(who(&none, &contacts, "Arpit", "hello"), Who::Several(names) if names.len() == 2));
    assert!(matches!(who(&none, &none, "plus", "91 98765 43210 on my way"), Who::Number { number, message, .. } if number == "+919876543210" && message == "on my way"));
    assert_eq!(who(&none, &none, "Riya", "hi"), Who::Unknown);
}
