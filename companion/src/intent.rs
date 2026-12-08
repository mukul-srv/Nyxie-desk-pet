//! Small local intent normalizer for voice commands that do not need an LLM.
//! Keep this deterministic and conservative: unknown app names remain literal
//! Start Menu searches, while clear file/document requests use bounded local grep.

const APP_ALIASES: &[(&str, &[&str])] = &[
    (
        "Notepad",
        &["notepad", "note pad", "node pat", "nodepad", "notepat"],
    ),
    (
        "File Explorer",
        &[
            "file explorer",
            "windows explorer",
            "explorer",
            "file manager",
        ],
    ),
    ("Calculator", &["calculator", "calc"]),
    ("Paint", &["paint", "microsoft paint"]),
    ("Settings", &["settings", "windows settings"]),
    ("Task Manager", &["task manager"]),
    ("Command Prompt", &["command prompt", "cmd"]),
    ("PowerShell", &["powershell", "windows powershell"]),
    ("Windows Terminal", &["terminal", "windows terminal"]),
    ("Google Chrome", &["chrome", "google chrome"]),
    ("Microsoft Edge", &["edge", "microsoft edge"]),
    (
        "Visual Studio Code",
        &["vs code", "visual studio code", "vscode", "code"],
    ),
    ("Claude", &["claude"]),
    ("Codex", &["codex"]),
    ("WhatsApp", &["whatsapp", "whats app", "what's app"]),
];

fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn edit_distance(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (row, a) in left.chars().enumerate() {
        let mut current = vec![row + 1; right.len() + 1];
        for (column, b) in right.iter().enumerate() {
            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + usize::from(a != *b));
        }
        previous = current;
    }
    previous[right.len()]
}

pub(crate) fn exact_app_alias(name: &str) -> Option<&'static str> {
    let key = compact(name);
    APP_ALIASES.iter().find_map(|(canonical, aliases)| {
        aliases.iter().any(|alias| compact(alias) == key).then_some(*canonical)
    })
}

pub(crate) fn canonical_app(name: &str) -> Option<&'static str> {
    if let Some(app) = exact_app_alias(name) {
        return Some(app);
    }
    let key = compact(name);
    if key.chars().count() < 5 {
        return None;
    }
    let mut best: Option<(&str, usize)> = None;
    let mut tied = false;
    for (canonical, aliases) in APP_ALIASES {
        let score = aliases
            .iter()
            .map(|alias| edit_distance(&key, &compact(alias)))
            .min()?;
        if score > 2 {
            continue;
        }
        match best {
            None => {
                best = Some((canonical, score));
                tied = false;
            }
            Some((_prior, prior_score)) if score < prior_score => {
                best = Some((canonical, score));
                tied = false;
            }
            Some((prior, prior_score)) if score == prior_score && prior != *canonical => {
                tied = true;
            }
            _ => {}
        }
    }
    (!tied)
        .then(|| best.map(|(canonical, _)| canonical))
        .flatten()
}

fn command_body(request: &str) -> String {
    let body = command_body_raw(request).to_lowercase();
    for verb in ["open", "launch", "start", "find", "search"] {
        if let Some(rest) = body.strip_prefix(verb).and_then(|rest| rest.strip_prefix(", ")) {
            return format!("{verb} {rest}");
        }
    }
    body
}

pub(crate) fn command_body_raw(mut body: &str) -> &str {
    loop {
        body = body.trim_start_matches(|c: char| !c.is_alphanumeric());
        let lower = body.to_lowercase();
        if let Some(prefix) = [
            "can you ",
            "could you ",
            "would you ",
            "will you ",
            "can u ",
        ].into_iter().find(|prefix| lower.starts_with(prefix)) {
            body = &body[prefix.len()..];
            continue;
        }
        let Some((first, rest)) = body.split_once(char::is_whitespace) else {
            return body;
        };
        let first = first.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
        if matches!(
            first.as_str(),
            "hey" | "nyxie" | "nyx" | "nixie" | "please" | "kindly"
        ) {
            body = rest;
            continue;
        }
        return body;
    }
}

/// Rewrite the way people actually talk into the wording the routes expect.
/// Only the front of the sentence changes, so dictated text stays as spoken.
pub(crate) fn plain_request(request: &str) -> String {
    const LEAD: &[&str] = &[
        "next we ", "um ", "uh ", "umm ", "okay ", "ok ", "so ", "yeah ", "alright ", "now ", "just ", "quickly ",
        "please ", "go ahead and ", "can you ", "could you ", "would you ", "will you ", "can u ",
        "i want you to ", "i need you to ", "i'd like you to ", "i would like you to ", "help me ",
        "um, ", "uh, ", "umm, ", "okay, ", "ok, ", "so, ", "yeah, ", "alright, ",
    ];
    const VERBS: &[(&str, &str)] = &[
        ("open up ", "open "), ("pull up ", "open "), ("bring up ", "open "), ("fire up ", "open "),
        ("start up ", "open "), ("take me to ", "go to "), ("head to ", "go to "),
    ];
    let starts = |text: &str, prefix: &str| {
        text.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    let mut body = command_body_raw(request).trim();
    while let Some(lead) = LEAD.iter().find(|lead| starts(body, lead)) {
        body = command_body_raw(&body[lead.len()..]);
    }
    let mut text = match VERBS.iter().find(|(verb, _)| starts(body, verb)) {
        Some((verb, plain)) => format!("{plain}{}", &body[verb.len()..]),
        None => body.to_string(),
    };
    // "open Calculator and click Five" is two steps.
    let mut lower = text.to_ascii_lowercase();
    if lower.starts_with("open ") {
        if let Some((at, verb)) = ["click", "press"].iter().find_map(|v| lower.find(&format!(" and {v} ")).map(|at| (at, *v))) {
            if !lower[..at].contains(" and type ") {
                text.replace_range(at..at + verb.len() + 6, &format!(" then {verb} "));
                lower = text.to_ascii_lowercase();
            }
        }
    }
    if let (Some(open), true) = (lower.find(" kholo aur "), lower.ends_with(" likho")) {
        let said = &text[open + " kholo aur ".len()..text.len() - " likho".len()];
        return format!("open {} and type {said}", &text[..open]);
    }
    // Dictation, messages and reminders own the rest of the sentence.
    let keeps_tail = ["type ", "write ", "tell ", "text ", "message ", "remind", "add ", "search"]
        .iter()
        .any(|word| lower.contains(word));
    if !keeps_tail {
        let mut end = text.trim_end_matches(['.', '!', '?', ' ']).len();
        for tail in [" please", " for me", " thank you", " thanks", " right now", " real quick", " a bit", " a little"] {
            if end > tail.len() && lower.get(end - tail.len()..end) == Some(tail) {
                end -= tail.len();
            }
        }
        text.truncate(end);
        let lower = text.to_ascii_lowercase();
        // "go to my Downloads folder" and "Downloads folder kholo" are folder requests.
        if let Some(name) = lower.strip_prefix("go to ").filter(|rest| rest.ends_with(" folder")) {
            text = format!("open {}", &text[text.len() - name.len()..]);
        } else if let Some(name) = [" folder kholo", " folder khol do"].iter().find_map(|verb| lower.strip_suffix(verb)) {
            text = format!("open {} folder", &text[..name.len()]);
        } else if matches!(lower.as_str(), "scroll down the page" | "scroll the page down" | "page down") {
            text = "scroll down".into();
        } else if matches!(lower.as_str(), "scroll up the page" | "scroll the page up" | "page up") {
            text = "scroll up".into();
        }
    }
    text
}

/// Return a direct app launch only for a clear imperative. Fuzzy correction is
/// limited to a small app vocabulary; other targets are passed unchanged to the
/// Start Menu shortcut search rather than guessed into a different app.
pub fn direct_open_app(request: &str) -> Option<String> {
    let target = app_launch_target(request)?;
    Some(canonical_app(&target).unwrap_or(&target).to_string())
}

/// Retain the recognized name before built-in aliases so user corrections can
/// be applied to the same app-name slot without altering any dictated text.
pub(crate) fn app_launch_target(request: &str) -> Option<String> {
    let body = command_body(request);
    let mut target = [
        "bring up ",
        "open up ",
        "open ",
        "launch ",
        "start ",
        "show ",
    ]
    .iter()
    .find_map(|prefix| body.strip_prefix(prefix))
    .or_else(|| {
        [
            "khol do",
            "kholo na",
            "kholna",
            "kholo",
            "khol",
            "खोलो",
            "खोलना",
            "खोल",
        ]
        .iter()
        .find_map(|verb| {
            body.strip_suffix(verb)
                .filter(|before| before.chars().last().is_some_and(char::is_whitespace))
        })
    })?
    .trim()
    .trim_end_matches(|c: char| !c.is_alphanumeric())
    .trim()
    .to_string();

    if target.starts_with("up ") {
        target = target[3..].trim().to_string();
    }
    for prefix in ["the app ", "app ", "the "] {
        if let Some(rest) = target.strip_prefix(prefix) {
            target = rest.trim().to_string();
            break;
        }
    }
    for suffix in [" please", " for me", " now"] {
        if let Some(rest) = target.strip_suffix(suffix) {
            target = rest.trim().to_string();
        }
    }

    if target.is_empty()
        || target.chars().count() > 100
        || target.chars().any(|c| matches!(c, '\\' | '/' | ':'))
        || target.contains(".exe")
        || target.contains(".txt")
        || target.contains(" and type ")
        || target.contains(" then type ")
        || target.contains(" and write ")
        || target.contains(" and ")
        || target.contains(" then ")
    {
        return None;
    }

    let canonical = canonical_app(&target);
    let file_target = ["file ", "document ", "documents ", "folder ", "folders "]
        .iter()
        .any(|prefix| target.starts_with(prefix))
        || [
            "a file ",
            "the file ",
            "my file ",
            "a document ",
            "the document ",
            "my document ",
        ]
        .iter()
        .any(|prefix| target.starts_with(prefix));
    if canonical.is_none()
        && (file_target
            || ["notification ", "website "]
                .iter()
                .any(|prefix| target.starts_with(prefix)))
    {
        return None;
    }
    Some(target)
}

/// "open the downloads folder" / "open folder Projects".
pub(crate) fn folder_target(request: &str) -> Option<&str> {
    let body = command_body_raw(request).trim().trim_end_matches(['.', '!', '?']);
    let lower = body.to_ascii_lowercase();
    let verb = ["open ", "show ", "show me "].into_iter().rev().find(|v| lower.starts_with(v))?;
    let mut start = verb.len();
    for article in ["the ", "my "] {
        if lower[start..].starts_with(article) {
            start += article.len();
            break;
        }
    }
    let rest = &lower[start..];
    if rest.starts_with("folder ") {
        return Some(body[start + "folder ".len()..].trim());
    }
    let name = rest.strip_suffix(" folder")?;
    (!name.contains(" and ") && !name.contains(" then ")).then(|| body[start..start + name.len()].trim())
}

/// "open <app> and type <text>"; the text keeps its original casing.
pub(crate) fn open_and_type(request: &str) -> Option<(&str, &str)> {
    let body = command_body_raw(request).trim();
    let lower = body.to_ascii_lowercase();
    let verb = ["open ", "launch "].into_iter().find(|v| lower.starts_with(v))?;
    let (at, joiner) = [" and type ", " and write ", " then type "].into_iter()
        .filter_map(|j| lower.find(j).map(|at| (at, j)))
        .min_by_key(|(at, _)| *at)?;
    if at <= verb.len() {
        return None;
    }
    let app = body[verb.len()..at].trim().trim_end_matches(',');
    let text = body[at + joiner.len()..].trim().trim_start_matches(':').trim();
    let text = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text);
    (!app.is_empty() && !app.contains(" then ") && !text.is_empty()).then_some((app, text))
}

#[cfg(test)]
#[test]
fn spoken_english_becomes_plain_requests() {
    for (said, plain) in [
        ("Hey Nyxie, um, could you please open up Notepad for me?", "open Notepad"),
        ("I want you to go ahead and pull up my Downloads folder", "open my Downloads folder"),
        ("just scroll down a bit please", "scroll down"),
        ("take me to the Documents folder", "open the Documents folder"),
        ("Downloads folder kholo", "open Downloads folder"),
        ("Notepad kholo aur hello ji likho", "open Notepad and type hello ji"),
        ("can you open Notepad and type thank you", "open Notepad and type thank you"),
        ("don't open Chrome", "don't open Chrome"),
        ("open Calculator and click Five", "open Calculator then click Five"),
        ("tell Claude to run the tests please", "tell Claude to run the tests please"),
    ] {
        assert_eq!(plain_request(said), plain, "{said}");
    }
}

#[cfg(test)]
#[test]
fn reads_folder_and_open_and_type_requests() {
    assert_eq!(folder_target("Nyxie, open my Downloads folder."), Some("Downloads"));
    assert_eq!(folder_target("open folder Physics Notes"), Some("Physics Notes"));
    assert_eq!(folder_target("open File Explorer"), None);
    assert_eq!(open_and_type("open Word and type Hello There"), Some(("Word", "Hello There")));
    assert_eq!(open_and_type("open Word"), None);
    assert_eq!(open_and_type("don't open Word and type hi"), None);
}

pub(crate) fn app_name_correction(request: &str) -> Option<String> {
    let body = command_body(request);
    let name = body.strip_prefix("i meant ")
        .or_else(|| body.strip_prefix("no i meant "))
        .or_else(|| body.strip_prefix("no, i meant "))
        .or_else(|| body.strip_prefix("mera matlab "))
        .or_else(|| body.strip_prefix("मेरा मतलब "))?;
    let name = name.strip_suffix(" tha").or_else(|| name.strip_suffix(" था")).unwrap_or(name);
    let name = name.strip_prefix("open ").unwrap_or(name);
    let name = name.trim_end_matches(|c: char| !c.is_alphanumeric()).trim();
    app_launch_target(&format!("open {name}"))
}

/// Explicit WhatsApp commands only. The original transcript supplies the
/// message body, so a model cannot reinterpret the recipient or rewrite it.
pub fn whatsapp_draft(request: &str) -> Option<Option<(&str, &str)>> {
    let mut rest = command_body_raw(request);
    let lower = rest.to_ascii_lowercase();
    // "send a message to Arpit saying ...", "text Arpit saying ..."
    if let Some(at) = lower.find(" saying ") {
        let name_at = ["send a message to ", "send a whatsapp to ", "send a whatsapp message to ", "send message to ", "message ", "text ", "whatsapp "]
            .iter()
            .find(|verb| lower.starts_with(*verb))
            .map(|verb| verb.len());
        if let Some(start) = name_at.filter(|start| *start < at) {
            let name = rest[start..at].trim().trim_end_matches(',');
            let message = rest[at + " saying ".len()..].trim();
            if !name.is_empty() && !message.is_empty() && !name.eq_ignore_ascii_case("claude") {
                return Some(Some((name, message)));
            }
        }
    }
    let words = lower.split_whitespace().map(|word| {
        word.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '\'')
    }).collect::<Vec<_>>();
    let (verb, count) = match words.as_slice() {
        ["open", "whatsapp", join, verb, ..] | ["launch", "whatsapp", join, verb, ..]
            if matches!(*join, "and" | "then") => (*verb, 4),
        ["open", "whats" | "what's", "app", join, verb, ..]
            if matches!(*join, "and" | "then") => (*verb, 5),
        ["whatsapp", verb, ..] => (*verb, 2),
        _ => return None,
    };
    if !matches!(verb, "text" | "message" | "draft") {
        return None;
    }
    for _ in 0..count {
        rest = rest.split_once(char::is_whitespace).map_or("", |(_, tail)| tail.trim_start());
    }
    // Multi-word aliases can be quoted. A single spoken name needs no delimiter.
    let name_and_message = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').map(|(name, message)| {
            (name.trim(), message.trim_start_matches([' ', ':', ',']).trim_end())
        })
    } else {
        rest.split_once(char::is_whitespace)
    };
    Some(name_and_message.and_then(|(name, message)| {
        let name = name.trim_matches([',', ':']);
        let message = message.trim();
        (!name.is_empty() && !message.is_empty()).then_some((name, message))
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRequest {
    pub query: String,
    pub include_contents: bool,
    pub open_first: bool,
}

fn trim_file_query(mut text: &str) -> &str {
    text = text
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '_');
    loop {
        let mut stripped = false;
        for prefix in [
            "the ",
            "a ",
            "my ",
            "my files for ",
            "files for ",
            "file for ",
            "file named ",
            "file called ",
            "the file ",
            "a file ",
            "my file ",
            "files ",
            "file ",
            "my documents about ",
            "documents about ",
            "document about ",
            "document on ",
            "document for ",
            "document named ",
            "document called ",
            "the document ",
            "a document ",
            "my document ",
            "document ",
            "my files ",
            "about ",
            "on ",
            "named ",
            "called ",
            "for ",
        ] {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest.trim();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    for suffix in [" please", " for me", " now"] {
        if let Some(rest) = text.strip_suffix(suffix) {
            text = rest.trim();
        }
    }
    text.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '_' && c != '-')
}

/// Parse explicit file/document actions so common voice requests avoid Ollama.
/// Topic searches grep readable local text; opening requires an explicit open/show verb.
pub fn direct_file_request(request: &str) -> Option<FileRequest> {
    let body = command_body(request);
    // The app vocabulary wins for the ambiguous "File Explorer" target.
    if direct_open_app(request).is_some() {
        return None;
    }

    let (open_first, remainder) = if let Some(rest) = ["open up ", "open ", "show "]
        .iter()
        .find_map(|prefix| body.strip_prefix(prefix))
    {
        (true, rest)
    } else {
        let rest = [
            "search my files for ",
            "search files for ",
            "search file for ",
            "search for ",
            "search ",
            "look for ",
            "find me ",
            "find ",
            "locate ",
            "get me ",
        ]
        .iter()
        .find_map(|prefix| body.strip_prefix(prefix))?;
        (false, rest)
    };

    let lower = remainder.trim_start();
    let explicit_file_target = [
        "file ",
        "files ",
        "document ",
        "documents ",
        "the file ",
        "the files ",
        "a file ",
        "my file ",
        "my files ",
        "the document ",
        "the documents ",
        "a document ",
        "my document ",
        "my documents ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));
    let explicit_file_scope = [
        "search my files for ",
        "search files for ",
        "search file for ",
    ]
    .iter()
    .any(|prefix| body.starts_with(prefix));
    if !explicit_file_target && !explicit_file_scope {
        return None;
    }

    let include_contents = ["document", "documents", "about ", "on "]
        .iter()
        .any(|cue| lower.contains(cue));
    let query = trim_file_query(lower);
    if query.chars().count() < 2 || query.chars().count() > 160 {
        return None;
    }
    Some(FileRequest {
        query: query.to_string(),
        include_contents,
        open_first,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_name_corrections_are_scoped_to_plain_launches() {
        assert_eq!(app_launch_target("Nyxie, calendar kholo").as_deref(), Some("calendar"));
        assert_eq!(app_name_correction("No, I meant Snipping Tool.").as_deref(), Some("snipping tool"));
        assert_eq!(app_name_correction("mera matlab Calculator tha").as_deref(), Some("calculator"));
        assert!(app_name_correction("I meant Notepad and type hello").is_none());
        assert!(app_launch_target("open WhatsApp and text Arpit hi").is_none());
    }

    #[test]
    fn whatsapp_keeps_original_message_and_requires_recipient() {
        assert_eq!(
            whatsapp_draft("Nyxie, can you open WhatsApp and text Arpit Hi, I'm here!"),
            Some(Some(("Arpit", "Hi, I'm here!")))
        );
        assert_eq!(whatsapp_draft("open WhatsApp and text"), Some(None));
        assert_eq!(whatsapp_draft("don't open WhatsApp and text Arpit hi"), None);
        assert_eq!(whatsapp_draft("send a message to Arpit Walia saying I'm late"), Some(Some(("Arpit Walia", "I'm late"))));
        assert_eq!(whatsapp_draft("message Claude saying hi"), None);
        assert_eq!(direct_open_app("open WhatsApp and text Arpit hi"), None);
    }

    #[test]
    fn topic_document_requests_use_local_content_search() {
        assert_eq!(
            direct_file_request("Nyxie, find me the document about project planning"),
            Some(FileRequest {
                query: "project planning".into(),
                include_contents: true,
                open_first: false,
            })
        );
    }

    #[test]
    fn filename_requests_stay_name_only_until_open_is_requested() {
        assert_eq!(
            direct_file_request("search my files for Cargo.toml"),
            Some(FileRequest {
                query: "cargo.toml".into(),
                include_contents: false,
                open_first: false,
            })
        );
        assert_eq!(
            direct_file_request("open a file named README.md"),
            Some(FileRequest {
                query: "readme.md".into(),
                include_contents: false,
                open_first: true,
            })
        );
    }

    #[test]
    fn app_launches_are_not_misclassified_as_file_searches() {
        assert_eq!(
            direct_open_app("Nyx, open File Explorer"),
            Some("File Explorer".into())
        );
        assert!(direct_file_request("Nyx, open File Explorer").is_none());
        assert!(direct_open_app("open the document about planning").is_none());
    }
}
