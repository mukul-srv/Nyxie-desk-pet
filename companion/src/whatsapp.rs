//! Who a WhatsApp draft is for: a saved contact, an imported one, a spoken
//! number, or else the name searched inside WhatsApp itself.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, UIA_DataItemControlTypeId, UIA_EditControlTypeId, UIA_ListItemControlTypeId, UIA_TextControlTypeId,
};

use crate::desktop::{send_unicode_text, target_is_foreground, window_elements, ComApartment};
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

/// A name spelled out ("d e v a n", or "dev a n" as speech recognition writes it)
/// is joined back into one word.
pub fn join_spelled(first: &str, message: &str) -> (String, String) {
    let bare = |word: &str| word.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let letter = |word: &str| bare(word).chars().count() == 1 && word.chars().any(char::is_alphabetic);
    let words: Vec<&str> = message.split_whitespace().collect();
    let count = words.iter().take_while(|word| letter(word)).count();
    // One stray letter is usually the message ("text Riya i am late").
    if (count >= 2 || (count == 1 && letter(first))) && count < words.len() {
        let name = std::iter::once(first).chain(words[..count].iter().copied()).map(bare).collect();
        return (name, words[count..].join(" "));
    }
    if first.split(['-', '.']).filter(|part| !part.is_empty()).count() >= 3 && first.split(['-', '.']).all(|part| part.len() <= 1) {
        return (bare(first), message.into());
    }
    (first.into(), message.into())
}

/// How a name sounds, roughly: speech recognition writes "Ananya" as "unanyah".
fn sound(name: &str) -> String {
    let mut out = String::new();
    for word in name.to_lowercase().split_whitespace() {
        for (index, c) in word.chars().filter(|c| c.is_alphanumeric()).enumerate() {
            if c == 'h' && index > 0 {
                continue;
            }
            let c = if "aeiouy".contains(c) { 'a' } else { c };
            if !out.ends_with(c) {
                out.push(c);
            }
        }
        out.push(' ');
    }
    out.trim_end().to_string()
}

fn sounds_like(heard: &str, name: &str) -> bool {
    let (heard, name) = (sound(heard), sound(name));
    !heard.is_empty() && (heard == name || (heard.chars().count() >= 5 && crate::intent::edit_distance(&heard, &name) <= 1))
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
    // Nothing spelled that way: try names that sound like it.
    let matches = if matches.is_empty() {
        saved
            .iter()
            .chain(imported.iter())
            .filter(|(name, _)| sounds_like(&first, name) || name.split_whitespace().next().is_some_and(|n| sounds_like(&first, n)))
            .collect()
    } else {
        matches
    };
    match matches.as_slice() {
        [] => Who::Unknown,
        [(name, number)] => Who::Number { name: (*name).clone(), number: (*number).clone(), message: message.into() },
        many => Who::Several(many.iter().take(5).map(|(name, _)| (*name).clone()).collect()),
    }
}

fn elements(target: &WindowTarget) -> Result<(ComApartment, Vec<(IUIAutomationElement, i32, String)>), String> {
    let (com, all) = window_elements(target)?;
    // WhatsApp's tree repeats each control many times over.
    let mut seen = std::collections::HashSet::new();
    let found = all
        .into_iter()
        .filter_map(|element| {
            let kind = unsafe { element.CurrentControlType() }.ok()?.0;
            let name = unsafe { element.CurrentName() }.ok()?.to_string().to_lowercase();
            let r = unsafe { element.CurrentBoundingRectangle() }.ok()?;
            seen.insert((kind, name.clone(), r.left, r.top, r.right, r.bottom)).then_some((element, kind, name))
        })
        .collect();
    Ok((com, found))
}

/// Retry while WhatsApp renders. A cold WhatsApp takes several seconds to
/// expose its controls.
fn wait_for<T>(mut look: impl FnMut() -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    let deadline = Instant::now() + Duration::from_secs(7);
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

/// Focus the topmost edit box whose label passes `pick`, then type into it,
/// replacing what is there when `replace` is set.
fn type_in_box(target: &WindowTarget, pick: impl Fn(&str) -> bool, replace: bool, text: &str) -> Result<bool, String> {
    let done = wait_for(|| {
        let (_com, found) = elements(target)?;
        let Some((element, _, _)) = found
            .iter()
            .filter(|(_, kind, name)| *kind == UIA_EditControlTypeId.0 && pick(name))
            .min_by_key(|(element, ..)| unsafe { element.CurrentBoundingRectangle() }.map_or(i32::MAX, |r| r.top))
        else {
            return Ok(None);
        };
        unsafe { element.SetFocus() }.map_err(|_| "WhatsApp wouldn't focus that box.")?;
        std::thread::sleep(Duration::from_millis(150));
        if !unsafe { element.CurrentHasKeyboardFocus() }.is_ok_and(|f| f.0 != 0) || !target_is_foreground(target, false) {
            return Ok(None);
        }
        if replace {
            crate::control::send_key("select all", target)?;
            if text.is_empty() {
                crate::control::send_key("backspace", target)?;
            }
        }
        if !text.is_empty() {
            send_unicode_text(text, target)?;
        }
        Ok(Some(()))
    })?;
    Ok(done.is_some())
}

/// The search box is labelled "Search…" only while empty.
fn search_box(label: &str) -> bool {
    label.is_empty() || label.contains("search")
}

fn is_row(kind: i32) -> bool {
    kind == UIA_ListItemControlTypeId.0 || kind == UIA_DataItemControlTypeId.0
}

type Found = (IUIAutomationElement, i32, String);

/// Each chat row with its title and top edge. A row's own label also carries
/// the time and preview; the name is the small cell near its top.
fn chat_rows(found: &[Found]) -> Vec<(String, i32, &IUIAutomationElement)> {
    let cells: Vec<_> = found
        .iter()
        .filter(|(_, kind, _)| is_row(*kind))
        .filter_map(|(element, _, label)| {
            let r = unsafe { element.CurrentBoundingRectangle() }.ok()?;
            Some(([r.left, r.top, r.right, r.bottom], label.trim(), element))
        })
        .collect();
    let boxes: Vec<_> = cells.iter().map(|(r, label, _)| (*r, *label)).collect();
    cells.iter().map(|(row, label, element)| (without_time(title_of(*row, label, &boxes)).to_string(), row[1], *element)).collect()
}

/// The title cell can end with when the chat was last active.
fn without_time(mut title: &str) -> &str {
    const WHEN: &[&str] = &["yesterday", "today", "am", "pm", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    while let Some((name, last)) = title.rsplit_once(char::is_whitespace) {
        let clock = last.contains(['/', ':', '-']) && last.chars().any(|c| c.is_ascii_digit());
        if !clock && !WHEN.contains(&last) {
            break;
        }
        title = name.trim_end();
    }
    title
}

/// Rectangles are [left, top, right, bottom].
fn title_of<'a>(row: [i32; 4], label: &'a str, cells: &[([i32; 4], &'a str)]) -> &'a str {
    cells
        .iter()
        .filter(|(r, name)| {
            r[0] >= row[0] && r[2] <= row[2] && r[1] >= row[1] && r[3] <= row[3]
                && (r[3] - r[1]) * 2 < row[3] - row[1]
                && !name.is_empty() && label.starts_with(name)
        })
        .min_by_key(|(r, _)| (r[1], r[0]))
        .map_or(label, |(_, name)| name)
}

/// Whether the topmost text in the conversation pane is `wanted`. Positions are
/// [left, top]; the pane starts a little left of the message box.
fn heading_is(texts: &[([i32; 2], &str)], composer_left: i32, wanted: &str) -> bool {
    texts
        .iter()
        .filter(|([left, top], text)| *left >= composer_left - 120 && *top >= 0 && !text.is_empty())
        .min_by_key(|([_, top], _)| *top)
        .is_some_and(|(_, text)| *text == wanted)
}

/// `title` is `wanted`, or begins with it as whole words.
fn starts_with_name(title: &str, wanted: &str) -> bool {
    title.strip_prefix(wanted).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}

/// Chats in the list whose name sounds like `name`.
fn similar_chats(target: &WindowTarget, name: &str) -> Result<Vec<String>, String> {
    let words = name.split_whitespace().count();
    let (_com, found) = elements(target)?;
    // The same number of leading words as were spoken.
    let mut names: Vec<String> = chat_rows(&found)
        .iter()
        .map(|(title, ..)| title.split_whitespace().take(words).collect::<Vec<_>>().join(" "))
        .filter(|candidate| sounds_like(name, candidate))
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// Search for `name`, open the one chat that starts with it and return its title.
fn open_chat(target: &WindowTarget, name: &str) -> Result<Option<String>, String> {
    if !type_in_box(target, search_box, true, name)? {
        return Err("I couldn't find WhatsApp's search box. Import your contacts in Settings instead.".into());
    }
    let wanted = name.to_lowercase();
    // Results render after the typing settles.
    std::thread::sleep(Duration::from_millis(900));
    let opened = wait_for(|| {
        let (_com, found) = elements(target)?;
        let mut hits = chat_rows(&found);
        // Rows under "Messages" are old messages mentioning the name, not chats.
        let messages = found
            .iter()
            .filter(|(_, _, label)| label == "messages")
            .filter_map(|(element, ..)| unsafe { element.CurrentBoundingRectangle() }.ok())
            .map(|r| r.top)
            .max()
            .unwrap_or(i32::MAX);
        hits.retain(|(title, top, _)| *top < messages && starts_with_name(title, &wanted));
        if hits.iter().any(|(title, ..)| *title == wanted) {
            hits.retain(|(title, ..)| *title == wanted);
        }
        // The same chat can be listed twice; different titles are different people.
        hits.sort_by_key(|(_, top, _)| *top);
        let mut titles: Vec<&str> = hits.iter().map(|(title, ..)| title.as_str()).collect();
        titles.sort_unstable();
        titles.dedup();
        crate::log(&format!("whatsapp search: {} rows, {} names", hits.len(), titles.len()));
        match titles.len() {
            0 => Ok(None),
            1 => crate::control::activate_control(hits[0].2)
                .or_else(|_| crate::desktop::click_element(hits[0].2, target))
                .map(|()| Some(titles[0].to_string())),
            _ => Err(format!("Did you mean {}? Say the full name.", titles[..titles.len().min(4)].join(" or "))),
        }
    })?;
    Ok(opened)
}

/// Find the chat by name inside WhatsApp and leave the message unsent in it.
/// Returns the name actually opened (maybe a corrected spelling) and the window.
pub fn draft_by_search(name: &str, message: &str) -> Result<(String, WindowTarget), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    if name.chars().count() > 60 || message.chars().count() > 500 || message.chars().any(char::is_control) {
        return Err("Keep the name short and the message to one line.".into());
    }
    crate::desktop::open_app("WhatsApp")?;
    let target = crate::win::target_for_hwnd(unsafe { GetForegroundWindow() } as isize)
        .filter(|t| t.exe.to_ascii_lowercase().starts_with("whatsapp"))
        .ok_or("WhatsApp didn't come to the front.")?;
    let mut chosen = open_chat(&target, name)?;
    if chosen.is_none() {
        // Misheard? Clear the search and compare with the chats in the list.
        type_in_box(&target, search_box, true, "")?;
        std::thread::sleep(Duration::from_millis(700));
        let mut similar = similar_chats(&target, name)?;
        // Not in the visible list: search its first letters and compare those.
        if similar.is_empty() && name.chars().count() > 3 {
            let start: String = name.chars().take(3).collect();
            if type_in_box(&target, search_box, true, &start)? {
                std::thread::sleep(Duration::from_millis(900));
                similar = similar_chats(&target, name)?;
            }
        }
        if let [only] = similar.as_slice() {
            chosen = open_chat(&target, only)?;
        } else if similar.len() > 1 {
            let _ = type_in_box(&target, search_box, true, "");
            return Err(format!("Did you mean {}? Say the full name.", similar.join(" or ")));
        }
    }
    let Some(chosen) = chosen else {
        let _ = type_in_box(&target, search_box, true, "");
        return Err(format!("I didn't find a chat for {name}. Check the spelling or import your contacts."));
    };
    let wanted = chosen.to_lowercase();
    // Type only once the open chat is shown to be that one: by the message box's
    // label, or by the heading above it (some boxes show only the number).
    let composer = wait_for(|| {
        let (_com, found) = elements(&target)?;
        let rect = |element: &IUIAutomationElement| unsafe { element.CurrentBoundingRectangle() }.ok();
        let Some((r, label)) = found
            .iter()
            .filter(|(_, kind, label)| *kind == UIA_EditControlTypeId.0 && label.contains("message"))
            .find_map(|(element, _, label)| rect(element).map(|r| (r, label.clone())))
        else {
            return Ok(None);
        };
        let texts: Vec<_> = found
            .iter()
            .filter(|(_, kind, _)| *kind == UIA_TextControlTypeId.0)
            .filter_map(|(element, _, text)| rect(element).map(|r| ([r.left, r.top], text.trim())))
            .collect();
        Ok((label.contains(&wanted) || heading_is(&texts, r.left, &wanted)).then_some(label))
    })?;
    let typed = match composer {
        Some(composer) => type_in_box(&target, |label| label == composer, false, message)?,
        None => false,
    };
    if !typed {
        return Err("The chat is open, but I couldn't verify its message box, so I typed nothing.".into());
    }
    Ok((chosen, target))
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
    let cells = [([0, 0, 300, 96], "ananya rao 07/12 see you"), ([31, 18, 200, 45], "ananya rao")];
    assert_eq!(title_of(cells[0].0, cells[0].1, &cells), "ananya rao");
    assert_eq!(title_of(cells[1].0, cells[1].1, &cells), "ananya rao");
    for dated in ["ananya rao 07/12/2026", "ananya rao 9:41 pm", "ananya rao yesterday", "ananya rao"] {
        assert_eq!(without_time(dated), "ananya rao", "{dated}");
    }
    let texts = [([470, 70], "chats"), ([864, 75], "ananya"), ([900, 400], "riya")];
    assert!(heading_is(&texts, 850, "ananya"));
    assert!(!heading_is(&texts, 850, "riya"));
    let joined = |first, message| join_spelled(first, message);
    for (first, message) in [("dev", "a n hello there"), ("d", "e v a n hello there"), ("D-E-V-A-N", "hello there")] {
        assert_eq!(joined(first, message), ("devan".into(), "hello there".into()), "{first}");
    }
    assert_eq!(joined("Riya", "i am late"), ("Riya".into(), "i am late".into()));
    assert!(sounds_like("devan", "Devon"));
    assert!(sounds_like("unanyah", "Ananya"));
    assert!(!sounds_like("Riya", "Rahul"));
    let saved = Contacts::from([("ananya".to_string(), "+919876543210".to_string())]);
    assert!(matches!(who(&saved, &none, "unanyah", "hi"), Who::Number { name, .. } if name == "ananya"));
}
