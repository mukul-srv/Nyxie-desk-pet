//! Chrome and Brave profiles, so a launch never stops at "Who's using Chrome?".
//! Only a directory listed by the browser itself ever reaches a command line.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

const ANSWER_SECONDS: u64 = 45;

thread_local! {
    /// Set while a typed or spoken request is handled, when a question can be answered.
    static ASKING: Cell<bool> = const { Cell::new(false) };
    static ASKED: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

/// An opening that waits for the user to name a profile.
#[derive(Clone)]
pub struct Pending {
    pub browser: &'static Browser,
    pub profiles: Profiles,
    pub url: Option<String>,
    pub until: u64,
    pub retried: bool,
}

impl Pending {
    pub fn question(&self) -> String {
        let names: Vec<_> = self.profiles.list.iter().map(|(_, name)| name.as_str()).collect();
        let (last, rest) = names.split_last().map_or(("", &[][..]), |(last, rest)| (*last, rest));
        format!("Which {} profile: {} or {last}?", self.browser.name, rest.join(", "))
    }

    pub fn wait_again(&mut self) {
        self.until = crate::server::unix_now() + ANSWER_SECONDS;
    }
}

/// Run a user's turn; returns the profile question it raised, if any.
pub fn interactive<T>(turn: impl FnOnce() -> T) -> (T, Option<Pending>) {
    let was = ASKING.replace(true);
    let result = turn();
    ASKING.set(was);
    (result, ASKED.take())
}

/// Routines run unattended, so they take the last used profile.
pub fn without_asking<T>(run: impl FnOnce() -> T) -> T {
    let was = ASKING.replace(false);
    let result = run();
    ASKING.set(was);
    result
}

/// The question to put instead of opening, when there is a choice and someone to ask.
pub fn ask(browser: &'static Browser, profiles: &Profiles, url: Option<&str>) -> Option<String> {
    if !ASKING.get() || profiles.list.len() < 2 {
        return None;
    }
    let mut pending = Pending { browser, profiles: profiles.clone(), url: url.map(str::to_string), until: 0, retried: false };
    pending.wait_again();
    let question = pending.question();
    ASKED.set(Some(pending));
    Some(question)
}

#[derive(Debug, PartialEq)]
pub enum Answer<'a> {
    Open(&'a str),
    Cancel,
    /// An unknown or ambiguous name.
    Unclear,
    /// Another request: drop the question and handle it as usual.
    Other,
}

pub struct Browser {
    pub name: &'static str,
    pub exe: &'static str,
    /// Prefix of the Windows handler id when this is the default browser.
    pub prog_id: &'static str,
    folder: &'static str,
}

pub const BROWSERS: [Browser; 2] = [
    Browser { name: "Chrome", exe: "chrome.exe", prog_id: "ChromeHTML", folder: r"Google\Chrome" },
    Browser { name: "Brave", exe: "brave.exe", prog_id: "BraveHTML", folder: r"BraveSoftware\Brave-Browser" },
];

#[derive(Clone)]
pub struct Profiles {
    /// (directory, display name)
    list: Vec<(String, String)>,
    last_used: String,
}

impl Browser {
    pub fn executable(&self) -> Option<PathBuf> {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|base| PathBuf::from(base).join(self.folder).join("Application").join(self.exe))
            .find(|path| path.is_file())
    }

    pub fn profiles(&self) -> Option<Profiles> {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let state = std::fs::read_to_string(base.join(self.folder).join("User Data").join("Local State")).ok()?;
        parse(&state)
    }
}

fn parse(local_state: &str) -> Option<Profiles> {
    let state: serde_json::Value = serde_json::from_str(local_state).ok()?;
    let list = state["profile"]["info_cache"]
        .as_object()?
        .iter()
        .filter(|(dir, _)| !dir.contains(['"', '\\', '/']))
        .map(|(dir, info)| (dir.clone(), info["name"].as_str().unwrap_or(dir).to_string()))
        .collect();
    let last_used = state["profile"]["last_used"].as_str().unwrap_or("").to_string();
    Some(Profiles { list, last_used })
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// "chrome with the work profile" -> (Chrome, "work", true). The flag says the
/// user said "profile", so the words cannot be part of another app's name.
pub fn request(app: &str) -> Option<(&'static Browser, String, bool)> {
    let words = words(app);
    let mut rest: &[String] = &words;
    if rest.first().is_some_and(|word| word == "google") {
        rest = &rest[1..];
    }
    let browser = BROWSERS.iter().find(|browser| rest.first().is_some_and(|word| *word == browser.name.to_lowercase()))?;
    rest = &rest[1..];
    if rest.first().is_some_and(|word| word == "browser") {
        rest = &rest[1..];
    }
    let mut said_profile = false;
    while let Some(first) = rest.first() {
        said_profile |= first == "profile";
        if !matches!(first.as_str(), "with" | "in" | "using" | "on" | "the" | "my" | "a" | "profile") {
            break;
        }
        rest = &rest[1..];
    }
    while let Some(last) = rest.last() {
        said_profile |= matches!(last.as_str(), "profile" | "account");
        if !matches!(last.as_str(), "profile" | "account") {
            break;
        }
        rest = &rest[..rest.len() - 1];
    }
    Some((browser, rest.join(" "), said_profile))
}

impl Profiles {
    pub fn names(&self) -> Vec<String> {
        self.list.iter().map(|(_, name)| name.clone()).collect()
    }

    fn matching(&self, query: &str) -> Vec<&(String, String)> {
        let exact: Vec<_> = self.list.iter().filter(|(_, name)| words(name).join(" ") == query).collect();
        if !exact.is_empty() || query.chars().count() < 2 {
            return exact;
        }
        self.list.iter().filter(|(_, name)| words(name).join(" ").contains(query)).collect()
    }

    /// Read the reply to "Which profile?". Approval words never pick one.
    pub fn answer(&self, browser: &str, reply: &str) -> Answer<'_> {
        let said = words(reply);
        let whole = said.join(" ");
        if matches!(whole.as_str(), "cancel" | "cancel it" | "no" | "stop" | "never mind" | "nevermind" | "forget it") {
            return Answer::Cancel;
        }
        let other_browser = |word: &String| BROWSERS.iter().any(|b| b.name != browser && *word == b.name.to_lowercase());
        let approval = |word: &String| {
            matches!(word.as_str(), "yes" | "yeah" | "yep" | "ok" | "okay" | "sure" | "confirm" | "approve" | "send" | "cancel" | "tell")
        };
        if said.is_empty() || said.iter().any(|word| approval(word) || other_browser(word)) {
            return Answer::Other;
        }
        let query: Vec<_> = said
            .iter()
            .map(String::as_str)
            .filter(|word| {
                !matches!(*word, "the" | "my" | "a" | "use" | "open" | "with" | "in" | "on" | "profile" | "account" | "one"
                    | "please" | "browser" | "google" | "chrome" | "brave" | "um" | "uh")
            })
            .collect();
        let query = query.join(" ");
        let named = self.list.iter().filter(|(_, name)| words(name).join(" ") == whole).collect::<Vec<_>>();
        if let [(dir, _)] = named.as_slice() {
            return Answer::Open(dir);
        }
        let ordinal = ["first", "second", "third", "fourth", "fifth", "sixth"].iter().position(|word| *word == query);
        if let Some((dir, _)) = ordinal.and_then(|index| self.list.get(index)) {
            return Answer::Open(dir);
        }
        let command = matches!(
            said[0].as_str(),
            "open" | "launch" | "start" | "show" | "close" | "type" | "text" | "click" | "press" | "scroll" | "search"
                | "find" | "remind" | "add" | "set" | "play" | "pause" | "what" | "who" | "how" | "why" | "when" | "where"
                | "go" | "write" | "read" | "delete" | "check" | "mute" | "teach" | "save" | "run" | "can" | "next"
        );
        if query.is_empty() {
            return if command { Answer::Other } else { Answer::Unclear };
        }
        match self.matching(&query).as_slice() {
            [(dir, _)] => Answer::Open(dir),
            [] if command || query.split(' ').count() > 3 => Answer::Other,
            _ => Answer::Unclear,
        }
    }

    /// The directory to open. `None` means the browser lists nothing usable by default.
    pub fn pick(&self, browser: &str, spoken: &str) -> Result<Option<&str>, String> {
        if spoken.is_empty() {
            if let [(dir, _)] = self.list.as_slice() {
                return Ok(Some(dir));
            }
            let has = |wanted: &str| self.list.iter().find(|(dir, _)| dir == wanted).map(|(dir, _)| dir.as_str());
            return Ok(has(&self.last_used).or_else(|| has("Default")));
        }
        let mut found = self.matching(spoken);
        // "the work only profile"
        if found.is_empty() {
            if let Some(query) = spoken.strip_suffix(" only") {
                found = self.matching(query);
            }
        }
        match found.as_slice() {
            [(dir, _)] => Ok(Some(dir)),
            _ => {
                let mut names: Vec<_> = self.list.iter().map(|(_, name)| name.as_str()).collect();
                names.sort_unstable();
                Err(format!("I couldn't pick one {browser} profile for “{spoken}”. The profiles are: {}.", names.join(", ")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"profile":{"last_used":"Profile 2","info_cache":{
        "Default":{"name":"Orchid"},"Profile 1":{"name":"Work Only"},
        "Profile 2":{"name":"Garden"},"Profile 3":{"name":"Work Travel"},
        "bad\" --flag":{"name":"Sneaky"}}}}"#;

    fn pick(spoken: &str) -> Result<Option<String>, String> {
        parse(STATE).unwrap().pick("Chrome", spoken).map(|dir| dir.map(str::to_string))
    }

    #[test]
    fn spoken_requests_name_a_browser_and_profile() {
        let read = |text: &str| {
            let target = crate::intent::app_launch_target(text)?;
            request(&target).map(|(browser, query, said)| (browser.name, query, said))
        };
        assert_eq!(read("open chrome"), Some(("Chrome", "".into(), false)));
        assert_eq!(read("Open Google Chrome."), Some(("Chrome", "".into(), false)));
        assert_eq!(read("open chrome work"), Some(("Chrome", "work".into(), false)));
        assert_eq!(read("open brave garden profile"), Some(("Brave", "garden".into(), true)));
        assert_eq!(read("open chrome with the work only profile"), Some(("Chrome", "work only".into(), true)));
        assert_eq!(read("open chrome and type hello"), None);
        assert_eq!(read("open calculator"), None);
        assert!(request("chromecast").is_none());
    }

    #[test]
    fn asks_only_when_there_is_a_choice_and_someone_to_ask() {
        let profiles = parse(STATE).unwrap();
        let chrome = &BROWSERS[0];
        assert_eq!(ask(chrome, &profiles, None), None);
        let (question, pending) = interactive(|| ask(chrome, &profiles, Some("https://example.com")));
        assert_eq!(question.as_deref(), Some("Which Chrome profile: Orchid, Work Only, Garden or Work Travel?"));
        assert_eq!(pending.unwrap().url.as_deref(), Some("https://example.com"));
        assert!(interactive(|| without_asking(|| ask(chrome, &profiles, None))).1.is_none());
        let one = parse(r#"{"profile":{"info_cache":{"Profile 4":{"name":"Orchid"}}}}"#).unwrap();
        assert!(interactive(|| ask(chrome, &one, None)).1.is_none());
        assert_eq!(one.pick("Chrome", ""), Ok(Some("Profile 4")));
    }

    #[test]
    fn reads_the_reply_to_which_profile() {
        let profiles = parse(STATE).unwrap();
        let answer = |reply: &str| profiles.answer("Chrome", reply);
        for (reply, dir) in [("Garden.", "Profile 2"), ("the travel one", "Profile 3"), ("work only profile", "Profile 1"),
            ("the first one", "Default"), ("open the third one", "Profile 2"), ("open chrome orchid", "Default")] {
            assert_eq!(answer(reply), Answer::Open(dir), "{reply}");
        }
        assert_eq!(answer("cancel"), Answer::Cancel);
        for reply in ["work", "basement", "the ninth one"] {
            assert_eq!(answer(reply), Answer::Unclear, "{reply}");
        }
        for reply in ["yes", "confirm", "send it", "yes garden", "open calculator", "what time is it",
            "open brave", "tell claude garden"] {
            assert_eq!(answer(reply), Answer::Other, "{reply}");
        }
    }

    #[test]
    fn picks_only_a_listed_directory() {
        assert_eq!(pick(""), Ok(Some("Profile 2".into())));
        assert_eq!(pick("work only"), Ok(Some("Profile 1".into())));
        assert_eq!(pick("travel"), Ok(Some("Profile 3".into())));
        assert_eq!(pick("garden only"), Ok(Some("Profile 2".into())));
        let several = pick("work").unwrap_err();
        assert!(several.contains("Work Only") && several.contains("Work Travel"), "{several}");
        assert!(pick("basement").unwrap_err().contains("Orchid"));
        assert!(pick("sneaky").is_err());
        let stale = parse(r#"{"profile":{"last_used":"Profile 9","info_cache":{"Default":{"name":"Orchid"}}}}"#).unwrap();
        assert_eq!(stale.pick("Brave", ""), Ok(Some("Default")));
    }
}
