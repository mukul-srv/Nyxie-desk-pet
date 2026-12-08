//! Reusable single-tool requests. Only a verified literal argument is replaceable.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    FileName,
    FileContents,
    App,
}

impl Tool {
    pub fn candidate(request: &str) -> Option<Self> {
        Self::from_words(&request_body(request)?.to_ascii_lowercase())
    }

    fn from_words(text: &str) -> Option<Self> {
        let words: Vec<_> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let has = |terms: &[&str]| words.iter().any(|word| terms.contains(word));
        if has(&["find", "search", "locate", "grep"])
            && has(&["file", "files", "document", "documents"])
        {
            if has(&["named", "called", "filename", "name"]) {
                return Some(Self::FileName);
            }
            if has(&[
                "about",
                "containing",
                "mentioning",
                "contents",
                "mentions",
                "discussing",
                "discusses",
                "text",
                "grep",
            ]) {
                return Some(Self::FileContents);
            }
        }
        if has(&["launch", "open", "start"]) && has(&["app", "application"]) {
            return Some(Self::App);
        }
        None
    }

    pub fn target_description(self) -> &'static str {
        match self {
            Self::FileName => "filename",
            Self::FileContents => "search term to look for inside the files",
            Self::App => "application name",
        }
    }

    pub fn arguments(self, target: &str) -> Option<(&'static str, Value)> {
        if !valid_target(target) {
            return None;
        }
        match self {
            Self::FileName | Self::FileContents => Some((
                "search_files",
                json!({"query": target, "include_contents": self == Self::FileContents}),
            )),
            Self::App => {
                crate::intent::app_launch_target(&format!("open {target}"))?;
                Some(("open_app", json!({ "app": target })))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPhrase {
    before: String,
    after: String,
    tool: Tool,
}

impl ToolPhrase {
    pub fn learn(request: &str, tool: &str, args: &Value) -> Option<Self> {
        let body = request_body(request)?;
        let (tool, argument) = match tool {
            "search_files" => {
                let tool = if args["include_contents"].as_bool()? {
                    Tool::FileContents
                } else {
                    Tool::FileName
                };
                (tool, args["query"].as_str()?)
            }
            "open_app" => (Tool::App, args["app"].as_str()?),
            _ => return None,
        };
        let argument = argument.trim();
        let normalized = body.to_ascii_lowercase();
        let needle = argument.to_ascii_lowercase();
        let mut matches = normalized.match_indices(&needle);
        let (index, _) = matches.next()?;
        if matches.next().is_some() || !valid_target(argument) {
            return None;
        }
        let before = &normalized[..index];
        let after = &normalized[index + argument.len()..];
        let delimiter = |c: char| c.is_whitespace() || matches!(c, '"' | '“' | '”' | ':' | ',');
        if !before.ends_with(delimiter) || (!after.is_empty() && !after.starts_with(delimiter)) {
            return None;
        }
        if Tool::from_words(&format!("{before} {after}")) != Some(tool) {
            return None;
        }
        let phrase = Self {
            before: before.into(),
            after: after.into(),
            tool,
        };
        phrase.arguments(request)?;
        Some(phrase)
    }

    pub fn arguments(&self, request: &str) -> Option<(&'static str, Value)> {
        let body = request_body(request)?;
        let lower = body.to_ascii_lowercase();
        let matching_target = lower
            .strip_prefix(&self.before)?
            .strip_suffix(&self.after)?;
        let start = self.before.len();
        let target = body.get(start..start + matching_target.len())?.trim();
        self.tool.arguments(target)
    }
}

fn request_body(request: &str) -> Option<&str> {
    let body = crate::intent::command_body_raw(request)
        .trim()
        .trim_end_matches(['?', '!']);
    let body = body.strip_suffix('.').unwrap_or(body).trim_end();
    if body.is_empty()
        || body.len() > 260
        || body.contains(['\r', '\n', ';', '|', '&', '<', '>', '`'])
    {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    if [
        "don't",
        "how to ",
        "what if ",
        "if i ",
        " and open ",
        " and launch ",
        " and search ",
        " and find ",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
    {
        return None;
    }
    let mut words = body
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    if words.any(|word| {
        [
            "not", "never", "dont", "then", "without", "send", "delete", "approve", "type",
            "write", "explain", "example",
        ]
        .iter()
        .any(|term| word.eq_ignore_ascii_case(term))
    }) {
        return None;
    }
    Some(body)
}

fn valid_target(target: &str) -> bool {
    let count = target.chars().count();
    (2..=160).contains(&count)
        && target.chars().any(char::is_alphanumeric)
        && target.chars().all(|c| {
            c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '\'' | '’' | '+' | '#')
        })
        && !target.starts_with(['-', '.'])
        && !["it", "that", "those", "this", "them", "the same thing"]
            .iter()
            .any(|context| target.eq_ignore_ascii_case(context))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_a_new_slot_and_preserves_verified_tool_parameters() {
        let phrase = ToolPhrase::learn(
            "Could you find documents mentioning espresso beans on my PC?",
            "search_files",
            &json!({"query":"espresso beans","include_contents":true}),
        )
        .unwrap();
        let (tool, args) = phrase
            .arguments("Nyxie, find documents mentioning Java Beans on my PC!")
            .unwrap();
        assert_eq!(tool, "search_files");
        assert_eq!(args, json!({"query":"Java Beans","include_contents":true}));
        for request in [
            "Find documents mentioning this on my PC",
            "Find documents mentioning Java Beans then send those on my PC",
            "Don't find documents mentioning Java Beans on my PC",
            "Find documents mentioning --glob on my PC",
            "Find documents mentioning Java Beans in someone else's account",
        ] {
            assert!(phrase.arguments(request).is_none(), "{request}");
        }
        let app = ToolPhrase::learn(
            "I'd like you to launch the app called Calculator now",
            "open_app",
            &json!({"app":"Calculator"}),
        )
        .unwrap();
        assert_eq!(
            app.arguments("I'd like you to launch the app called Microsoft Paint now"),
            Some(("open_app", json!({"app":"Microsoft Paint"})))
        );
        assert!(ToolPhrase::learn(
            "Find files named ABBA",
            "search_files",
            &json!({"query":"abba","include_contents":true})
        )
        .is_none());
        assert!(ToolPhrase::learn(
            "Find files named ABBA",
            "open_file",
            &json!({"path":"ABBA"})
        )
        .is_none());
    }
}
