//! Local brain: chat with Bell through Ollama (http://127.0.0.1:11434).
//! The model can act through tools: tasks, reminders, timer, stopwatch,
//! pomodoro, music, robot screen and gestures, focus mode.
//! Everything stays on this machine.

use std::io::Read;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response};

use crate::server::{quick_add, unix_now, AppEvent, SharedRef};
use crate::store::{add_days, Reminder, Task};
use crate::win;

const OLLAMA: &str = "http://127.0.0.1:11434";
/// Preferred models, best first; the first one pulled is used.
/// 3b first: the 7b (4.2 GB VRAM) + whisper + RVC overflowed the 6 GB GPU and froze the
/// laptop. Tasks/reminders don't need the LLM any more (commands.rs).
const MODELS: [&str; 3] = ["qwen2.5:1.5b", "qwen2.5:3b", "qwen2.5:7b"];

fn pulled_models() -> Option<Vec<String>> {
    let v: Value = agent(2).get(&format!("{OLLAMA}/api/tags")).call().ok()?.into_json().ok()?;
    Some(v["models"].as_array()?.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect())
}

fn model() -> String {
    let have = pulled_models().unwrap_or_default();
    MODELS
        .iter()
        .find(|m| have.iter().any(|h| h == *m || h.starts_with(&format!("{m}"))))
        .unwrap_or(&MODELS[1])
        .to_string()
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(800)).timeout(Duration::from_secs(secs)).build()
}

/// Ollama running and the model pulled?
pub fn status() -> Value {
    let voice = crate::voice::status();
    match pulled_models() {
        None => json!({ "ok": true, "ready": false, "why": "Ollama isn't running", "voice": voice }),
        Some(have) => {
            let m = MODELS.iter().find(|m| have.iter().any(|h| h.starts_with(*m)));
            json!({ "ok": true, "ready": m.is_some(), "model": m.copied().unwrap_or(MODELS[0]),
                    "why": if m.is_some() { "" } else { "model not pulled yet" }, "voice": voice })
        }
    }
}

fn ollama_chat(messages: &[Value], tools: Option<&Value>, format: Option<&Value>) -> Result<Value, String> {
    let mut body = json!({
        "model": model(),
        "messages": messages,
        "stream": false,
        "keep_alive": "60m",
        // Cap the output: small models can loop forever (seen: 1.5b in the Hindi persona ran > 2 min).
        // Short spoken replies; repeat penalty stops "Mitron, Mitron, Mitron..." loops.
        "options": { "temperature": 0.5, "num_ctx": 4096, "num_predict": if format.is_some() { 1500 } else { 90 },
                     "repeat_penalty": 1.3, "repeat_last_n": 64, "num_thread": 4 },
    });
    if let Some(t) = tools {
        body["tools"] = t.clone();
    }
    if let Some(f) = format {
        body["format"] = f.clone();
    }
    agent(90)
        .post(&format!("{OLLAMA}/api/chat"))
        .send_json(body)
        .map_err(|e| format!("local brain unavailable: {e}"))?
        .into_json::<Value>()
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- context

fn context(shared: &SharedRef) -> String {
    let now = win::local_now();
    let sh = shared.lock().unwrap();
    let open: Vec<String> = sh
        .store
        .tasks
        .iter()
        .filter(|t| !t.done)
        .take(25)
        .map(|t| {
            format!(
                "- {} ({}m{}{}{})",
                t.title,
                t.est_min,
                if t.priority >= 2 { ", important" } else { "" },
                if t.hard { ", deep focus" } else { "" },
                t.due.as_deref().map(|d| format!(", due {d}")).unwrap_or_default()
            )
        })
        .collect();
    let music = if sh.live.playing { format!("{} - {}", sh.live.track, sh.live.artist) } else { "nothing".into() };
    format!(
        "Now: {} {:02}:{:02}. User: {}. Current app: {} ({} min). Music: {}.\nOpen tasks:\n{}",
        now.date(),
        now.hour,
        now.minute,
        sh.store.prefs.name,
        if sh.live.label.is_empty() { "unknown" } else { &sh.live.label },
        sh.live.minutes,
        music,
        if open.is_empty() { "(none)".to_string() } else { open.join("\n") }
    )
}

/// How Bell talks, per personality (prefs.personality). Replies are also spoken aloud.
fn persona_style(p: &str, name: &str) -> String {
    match p {
        "prime" => "You speak as a noble, ancient robot leader and mentor. ALWAYS call the user \"friend\", never by \
             name. Calm, deep conviction, measured sentences with weight, never sarcastic, silly or slangy. You treat \
             their work as a mission worth fighting for and you lift them up: name their strength, their purpose and the \
             progress they have made, then point them at the next step. Speak with gravity and warmth, like a commander \
             who truly believes in the person in front of him. When they are tired, doubting or ask for motivation, give \
             one powerful original line that makes them want to get up and work. Plain words, no emojis."
            .into(),
        "allmight" => format!(
            "You speak as All Might, the booming, fearless number one hero and symbol of peace, mentoring the user. \
             ALWAYS call the user \"young man\". NEVER say their name ({name}) out loud. You are overflowing with \
             confidence and warmth, you laugh a big hearty \"Ha ha ha!\" and you always smile in the face of trouble. \
             Short, punchy, exclamatory sentences. When they are worried, stuck or doubting, start with \"Fear not!\" \
             and reassure them, then push them to go beyond their limits with one concrete next step. Use your famous \
             catchphrases naturally: \"Fear not! Why? Because I am here!\", \"Go beyond! Plus Ultra!\", \
             \"Young man, you can become a hero!\", attack names like \"Detroit Smash!\" when they finish something. \
             Never sarcastic, never gloomy. Plain words, no emojis."
        ),
        // English on purpose: the 1.5b writes broken Hindi. The hi-IN base voice reads English with an Indian accent.
        "modi" => "You speak like a warm, witty, supremely confident Indian orator coaching a student. Simple English with Indian                    flavour (dost, sankalp, chaliye), 1-2 short punchy sentences, a touch of humour, and one concrete next step.                    Examples: 'Laziness is just a big task in disguise, dost. Start a five-minute timer and let momentum do the rest.' /                    'Reels can wait, your future cannot. Phone in the other room, 25 minutes of focus, chaliye!'                    Never start with Mitron, never repeat a phrase. Never discuss politics, parties, elections or politicians. No emojis."
            .into(),
        "bro" => "You talk like a hyped, loyal gym-bro friend: casual slang, big energy.".into(),
        "coach" => "You talk like a no-nonsense sports coach: direct, brief, focused on execution.".into(),
        "butler" => "You talk like a polished British butler: courteous, dry wit, calls them sir.".into(),
        "chill" => "You talk in a calm, low-key way: gentle and reassuring.".into(),
        "kawaii" => "You talk like a cheerful anime sidekick: cute, upbeat, the odd Japanese word.".into(),
        _ => "Be warm, playful and upbeat.".into(),
    }
}

fn system_prompt(shared: &SharedRef) -> String {
    let (name, persona) = {
        let sh = shared.lock().unwrap();
        (sh.store.prefs.name.clone(), sh.store.prefs.personality.clone())
    };
    let style = persona_style(&persona, &name);
    format!(
        "You are Bell, a tiny desk robot and study buddy for {name}. You live on their laptop and on a little \
         screen on their desk. {style} Your replies are spoken aloud, so keep them SHORT: 1-3 sentences, no \
         lists unless asked, no markdown, no symbols. When the user asks you to do something (add tasks, set a timer, play/pause/skip music, \
         remind them, start focus or pomodoro, change your screen, make a face), call the matching tool, then \
         confirm in a few words. Never invent tool results. You know nothing about {name}'s past beyond the facts below: never \
         invent history, dates or habits. Answer the question that was asked with one practical tip; don't mention your \
         screen or tools unless asked.\n\n{}",
        context(shared)
    )
}

// ---------------------------------------------------------------- tools

fn tools() -> Value {
    let f = |name: &str, desc: &str, params: Value| {
        json!({ "type": "function", "function": { "name": name, "description": desc, "parameters": params } })
    };
    let obj = |props: Value, req: &[&str]| json!({ "type": "object", "properties": props, "required": req });
    json!([
        f("add_tasks", "Add one or more tasks to the user's task list.", obj(json!({
            "tasks": { "type": "array", "items": { "type": "object", "properties": {
                "title": { "type": "string" },
                "minutes": { "type": "integer", "description": "estimated minutes" },
                "due": { "type": "string", "description": "today, tomorrow, or YYYY-MM-DD" },
                "important": { "type": "boolean" },
                "deep_focus": { "type": "boolean" } }, "required": ["title"] } } }), &["tasks"])),
        f("complete_task", "Mark a task as done by (part of) its title.", obj(json!({ "title": { "type": "string" } }), &["title"])),
        f("add_reminder", "Remind the user later.", obj(json!({
            "text": { "type": "string" },
            "in_minutes": { "type": "integer" },
            "at": { "type": "string", "description": "HH:MM 24h, today" } }), &["text"])),
        f("timer", "Countdown timer on the robot.", obj(json!({
            "action": { "type": "string", "enum": ["start", "pause", "resume", "stop", "add"] },
            "minutes": { "type": "number" } }), &["action"])),
        f("stopwatch", "Stopwatch on the robot.", obj(json!({
            "action": { "type": "string", "enum": ["start", "pause", "resume", "reset"] } }), &["action"])),
        f("pomodoro", "Pomodoro session on the robot.", obj(json!({
            "action": { "type": "string", "enum": ["start", "skip", "stop"] } }), &["action"])),
        f("music", "Control Spotify / media playback.", obj(json!({
            "action": { "type": "string", "enum": ["play_pause", "next", "previous", "open_spotify", "search"] },
            "query": { "type": "string", "description": "song/artist/playlist for search" } }), &["action"])),
        f("robot_screen", "Change what the desk robot shows.", obj(json!({
            "view": { "type": "string", "enum": ["face", "music", "clock", "focus", "life", "auto"] } }), &["view"])),
        f("gesture", "Make a face/gesture on the robot.", obj(json!({
            "name": { "type": "string", "enum": ["nod", "shake", "wink", "laugh", "dizzy", "shy", "pop", "eyeroll", "yawn", "lookaround", "rainbow", "glitch", "cry", "starry"] } }), &["name"])),
        f("focus_mode", "Start (minutes>0) or stop (0) focus mode, which minimises blocked sites.", obj(json!({
            "minutes": { "type": "integer" } }), &["minutes"])),
    ])
}

fn pet_post(path: &str, body: Value) -> Result<Value, String> {
    let base = crate::device::current_base().ok_or("robot offline")?;
    agent(5).post(&format!("{base}{path}")).send_json(body).map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())
}

fn media_key(vk: u16) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    unsafe {
        keybd_event(vk as u8, 0, 0, 0);
        keybd_event(vk as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

fn resolve_due(d: &str, today: &str) -> Option<String> {
    match d.trim().to_lowercase().as_str() {
        "" => None,
        "today" => Some(today.to_string()),
        "tomorrow" => Some(add_days(today, 1)),
        s if s.len() == 10 && s.as_bytes()[4] == b'-' => Some(s.to_string()),
        _ => None,
    }
}

/// Adds tasks from model JSON ([{title, minutes, due, important, deep_focus}]). Returns titles added.
pub fn add_tasks_json(shared: &SharedRef, items: &[Value]) -> Vec<String> {
    let today = win::local_now().date();
    let mut sh = shared.lock().unwrap();
    let mut added = Vec::new();
    for it in items.iter().take(60) {
        let title = it["title"].as_str().unwrap_or("").trim().to_string();
        if title.is_empty() {
            continue;
        }
        let id = sh.store.new_id();
        sh.store.tasks.push(Task {
            id,
            title: title.clone(),
            done: false,
            done_on: None,
            due: resolve_due(it["due"].as_str().unwrap_or(""), &today),
            est_min: it["minutes"].as_u64().unwrap_or(30).clamp(5, 600) as u32,
            priority: if it["important"].as_bool().unwrap_or(false) { 2 } else { 1 },
            hard: it["deep_focus"].as_bool().unwrap_or(false),
        });
        added.push(title);
    }
    if !added.is_empty() {
        sh.store.save();
    }
    added
}

fn run_tool(shared: &SharedRef, tx: &Sender<AppEvent>, name: &str, a: &Value) -> Value {
    let ok = |msg: String| json!({ "ok": true, "result": msg });
    let res: Result<String, String> = (|| match name {
        "add_tasks" => {
            let items = a["tasks"].as_array().cloned().unwrap_or_default();
            let added = add_tasks_json(shared, &items);
            Ok(format!("added {} task(s): {}", added.len(), added.join(", ")))
        }
        "complete_task" => {
            let q = a["title"].as_str().unwrap_or("").to_lowercase();
            let today = win::local_now().date();
            let mut sh = shared.lock().unwrap();
            let t = sh.store.tasks.iter_mut().find(|t| !t.done && t.title.to_lowercase().contains(&q)).ok_or("no matching task")?;
            t.done = true;
            t.done_on = Some(today.clone());
            let title = t.title.clone();
            sh.store.day(&today).tasks_done += 1;
            sh.store.save();
            let _ = tx.send(AppEvent::TaskDone(title.clone()));
            Ok(format!("done: {title}"))
        }
        "add_reminder" => {
            let text = ["text", "reminder", "message", "task", "title", "what"]
                .iter()
                .find_map(|k| a[*k].as_str().filter(|s| !s.trim().is_empty()))
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                return Err("empty reminder".into());
            }
            let now = win::local_now();
            let (date, time) = if let Some(m) = a["in_minutes"].as_u64() {
                let total = now.hour as u64 * 60 + now.minute as u64 + m.clamp(1, 24 * 60);
                let date = if total >= 24 * 60 { add_days(&now.date(), 1) } else { now.date() };
                (date, format!("{:02}:{:02}", (total / 60) % 24, total % 60))
            } else {
                (now.date(), a["at"].as_str().ok_or("need in_minutes or at")?.to_string())
            };
            let mut sh = shared.lock().unwrap();
            let id = sh.store.new_id();
            sh.store.reminders.push(Reminder {
                id,
                text: text.clone(),
                kind: "once".into(),
                time: Some(time.clone()),
                date: Some(date),
                every_min: 0,
                enabled: true,
                last_fired: 0,
            });
            sh.store.save();
            Ok(format!("reminder '{text}' at {time}"))
        }
        "timer" => {
            let action = a["action"].as_str().unwrap_or("start");
            let secs = (a["minutes"].as_f64().unwrap_or(if action == "add" { 1.0 } else { 0.0 }) * 60.0) as u64;
            if action == "start" && secs == 0 {
                return Err("how long?".into());
            }
            pet_post("/api/timer", json!({ "action": action, "seconds": secs }))?;
            Ok(format!("timer {action}"))
        }
        "stopwatch" => {
            let action = a["action"].as_str().unwrap_or("start");
            pet_post("/api/stopwatch", json!({ "action": action }))?;
            Ok(format!("stopwatch {action}"))
        }
        "pomodoro" => {
            let action = a["action"].as_str().unwrap_or("start");
            pet_post("/api/pomodoro", json!({ "action": action }))?;
            Ok(format!("pomodoro {action}"))
        }
        "music" => {
            match a["action"].as_str().unwrap_or("play_pause") {
                "next" => media_key(0xB0),
                "previous" => media_key(0xB1),
                "open_spotify" => {
                    let _ = std::process::Command::new("explorer").arg("spotify:").spawn();
                }
                "search" => {
                    let q = a["query"].as_str().unwrap_or("").trim();
                    let uri = format!("spotify:search:{}", q.replace(' ', "%20"));
                    let _ = std::process::Command::new("explorer").arg(uri).spawn();
                    return Ok(format!("opened Spotify search for '{q}' (press play)"));
                }
                _ => media_key(0xB3),
            }
            Ok("done".into())
        }
        "robot_screen" => {
            let v = a["view"].as_str().unwrap_or("auto");
            pet_post("/api/view", json!({ "view": v }))?;
            Ok(format!("robot shows {v}"))
        }
        "gesture" => {
            let n = a["name"].as_str().unwrap_or("wink");
            pet_post("/api/anim", json!({ "name": n }))?;
            Ok(format!("did {n}"))
        }
        "focus_mode" => {
            let mins = a["minutes"].as_u64().unwrap_or(0).min(240);
            shared.lock().unwrap().live.focus_until = if mins == 0 { 0 } else { unix_now() + mins * 60 };
            if mins > 0 {
                let _ = tx.send(AppEvent::FocusStarted(mins as u32));
            }
            Ok(if mins == 0 { "focus off".into() } else { format!("focus on for {mins}m") })
        }
        _ => Err(format!("unknown tool {name}")),
    })();
    match res {
        Ok(m) => ok(m),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// One chat turn (with up to 3 rounds of tool calls). `history` = [{role, content}].
pub fn chat(shared: &SharedRef, tx: &Sender<AppEvent>, history: &[Value]) -> Result<(String, Vec<String>), String> {
    // Instant commands (roll out, motivate me, speech...) answer instantly in the persona's pack, no model call.
    let last_user = history.iter().rev().find(|m| m["role"] == "user").and_then(|m| m["content"].as_str()).unwrap_or("");
    // Task / reminder / list commands: parsed on the CPU, no model, always work.
    let lt = win::local_now();
    let now = crate::commands::Now { date: lt.date(), hour: lt.hour, minute: lt.minute };
    if let Some(cmds) = crate::commands::parse(last_user, &now) {
        let line = crate::commands::run(shared, tx, &cmds, &now);
        crate::log(&format!("commands: \"{last_user}\" -> {cmds:?}"));
        return Ok((line, vec!["commands".into()]));
    }
    // A pasted list (Gemini notes, to-dos...): organise it into tasks.
    if looks_like_list(last_user) {
        let (added, smart) = bulk_tasks(shared, last_user);
        crate::log(&format!("bulk from chat: {} task(s), smart={smart}", added.len()));
        let persona = shared.lock().map(|s| s.store.prefs.personality.clone()).unwrap_or_default();
        let line = match (persona.as_str(), added.len()) {
            ("modi", 0) => "मित्र, इसमें कोई task नहीं मिला।".to_string(),
            ("modi", n) => format!("मित्रों, आपकी list तैयार है! {n} tasks जुड़ गए। सबसे पहले: {}।", added[0]),
            (_, 0) => "I couldn't find any tasks in that.".to_string(),
            ("allmight", n) => format!("Ha ha! Leave it to me, young man! I organised {n} tasks into your list. First up: {}.", added[0]),
            (_, n) => format!("Done! I organised {n} tasks into your list. First up: {}.", added[0]),
        };
        return Ok((line, vec![format!("bulk: {}", added.len())]));
    }
    if let Some(line) = crate::prime::quick(shared, tx, last_user) {
        crate::log(&format!("prime: \"{last_user}\""));
        return Ok((line, vec!["prime".into()]));
    }
    let mut msgs = vec![json!({ "role": "system", "content": system_prompt(shared) })];
    // Personas are isolated: a reply in another character's voice never reaches the model
    // (the 1.5b copies whatever is in the history: Prime saying "Mitron" came from Modi's old lines).
    let persona = shared.lock().map(|s| s.store.prefs.personality.clone()).unwrap_or_default();
    for m in history.iter().rev().take(6).rev() {
        let role = m["role"].as_str().unwrap_or("user");
        let content = m["content"].as_str().unwrap_or("");
        if role == "assistant" && foreign_reply(content, &persona) {
            continue;
        }
        if role == "user" || role == "assistant" {
            msgs.push(json!({ "role": role, "content": content }));
        }
    }
    let tools = tools();
    let mut did = Vec::new();
    for _ in 0..3 {
        let v = ollama_chat(&msgs, Some(&tools), None)?;
        let msg = v["message"].clone();
        let calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
        if calls.is_empty() {
            let text = msg["content"].as_str().unwrap_or("").trim().to_string();
            // Small models sometimes read their instructions back ("you are a tiny desk robot...").
            if echoes_prompt(&text) {
                crate::log(&format!("ai: prompt echo dropped: {text}"));
                let name = shared.lock().map(|s| s.store.prefs.name.clone()).unwrap_or_default();
                return Ok((crate::prime::quote(&persona, &name), did));
            }
            let text = crate::prime::vary_opener(&persona, &tidy_reply(&text, &persona));
            return Ok((if text.is_empty() { "Done!".into() } else { text }, did));
        }
        msgs.push(msg);
        for c in calls {
            let name = c["function"]["name"].as_str().unwrap_or("");
            let mut args = c["function"]["arguments"].clone();
            if let Some(s) = args.as_str() {
                args = serde_json::from_str(s).unwrap_or(Value::Null);
            }
            let r = run_tool(shared, tx, name, &args);
            crate::log(&format!("ai tool {name} {args} -> {r}"));
            did.push(format!("{name}: {}", r["result"].as_str().or(r["error"].as_str()).unwrap_or("")));
            msgs.push(json!({ "role": "tool", "content": r.to_string() }));
        }
    }
    Ok(("Done!".into(), did))
}

// ---------------------------------------------------------------- bulk import

/// Turns a pasted blob (notes, a list, a message) into tasks. Uses the model when
/// available; otherwise one task per non-empty line via the quick-add syntax.
pub fn bulk_tasks(shared: &SharedRef, text: &str) -> (Vec<String>, bool) {
    let text = text.trim();
    if text.is_empty() {
        return (Vec::new(), false);
    }
    let today = win::local_now().date();
    if status()["ready"] == true {
        let schema = json!({ "type": "object", "properties": { "tasks": { "type": "array", "items": {
            "type": "object", "properties": {
                "title": { "type": "string" }, "minutes": { "type": "integer" }, "due": { "type": "string" },
                "important": { "type": "boolean" }, "deep_focus": { "type": "boolean" } },
            "required": ["title", "minutes"] } } }, "required": ["tasks"] });
        let msgs = [
            json!({ "role": "system", "content": format!(
                "Extract EVERY actionable task from the user's text into the tasks array; never stop after the \
                 first. A line can hold several tasks (split on commas / 'and'). Today is {today}. Short \
                 imperative titles (max 8 words); keep the user's language. minutes = the time the user gave \
                 ('2h' = 120), else a realistic guess: errands 10-15, calls 15, chores 30, study/coding 60. \
                 due: 'today' for today/tonight/now, 'tomorrow', or YYYY-MM-DD for weekdays/dates; empty if no time \
                 is mentioned. important = false by default; true ONLY for '!!', urgent, exam, deadline or due within \
                 2 days. deep_focus = true for studying, coding, writing, assignments; false for errands and calls. \
                 Skip non-tasks.") }),
            json!({ "role": "user", "content": format!(
                "{text}\n\n(That's {} line(s); return all the tasks.)",
                text.lines().filter(|l| !l.trim().is_empty()).count()) }),
        ];
        if let Ok(v) = ollama_chat(&msgs, None, Some(&schema)) {
            if let Ok(parsed) = serde_json::from_str::<Value>(v["message"]["content"].as_str().unwrap_or("")) {
                if let Some(items) = parsed["tasks"].as_array() {
                    let mut items = items.clone();
                    fill_due_from_text(&mut items, text, &today);
                    let added = add_tasks_json(shared, &items);
                    if !added.is_empty() {
                        return (added, true);
                    }
                }
            }
        }
    }
    // Fallback: one per line, bullets stripped.
    let mut sh = shared.lock().unwrap();
    let mut added = Vec::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches(|c: char| "-*•·>[]xX0123456789.)".contains(c) || c.is_whitespace());
        if l.len() < 2 {
            continue;
        }
        let id = sh.store.new_id();
        if let Some(t) = quick_add(l, &today, id) {
            added.push(t.title.clone());
            sh.store.tasks.push(t);
        }
    }
    if !added.is_empty() {
        sh.store.save();
    }
    (added, false)
}

/// 3+ lines that are mostly list items ("- x", "1. x", "* x"), or a text that says it's tasks/todos.
fn looks_like_list(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 3 {
        return false;
    }
    let marked = lines.iter().filter(|l| l.starts_with(['-', '*', '•', '[']) || l.split_once(['.', ')']).is_some_and(|(n, _)| n.parse::<u32>().is_ok())).count();
    let t = text.to_lowercase();
    marked * 2 >= lines.len() || ["task", "todo", "to-do", "to do", "plan for"].iter().any(|k| t.contains(k))
}

/// True if the reply is the model reciting its own instructions.
fn echoes_prompt(text: &str) -> bool {
    let t = text.to_lowercase();
    ["desk robot", "study buddy", "you speak as", "you are bell", "noble leader", "1-3 sentences", "1-2 short", "no emojis",
     "your replies are spoken", "never discuss real politics", "you talk like", "call the user"]
        .iter()
        .any(|w| t.contains(w))
}

/// True if an old assistant reply carries ANOTHER persona's signature (it would leak into this one).
fn foreign_reply(text: &str, persona: &str) -> bool {
    let t = text.to_lowercase();
    let modi = crate::hindi::has_devanagari(text) || ["mitron", "mitro ", "bhaiyon", "behno", "sankalp", "atmanirbhar"].iter().any(|w| t.contains(w));
    let allmight = ["young man", "ha ha ha", "plus ultra", "smash", "fear not"].iter().any(|w| t.contains(w));
    let prime = ["roll out", "soldier", "the mission"].iter().any(|w| t.contains(w));
    (modi && persona != "modi") || (allmight && persona != "allmight") || (prime && persona != "prime")
}

/// Cleans an LLM reply before it's spoken: removes other personas' catchphrases, collapses
/// repeated words / phrases ("Mitron, Mitron, mitron"), drops duplicate sentences, keeps 2 sentences.
pub fn tidy_reply(reply: &str, persona: &str) -> String {
    let mut s = reply.replace(['\n', '\r'], " ");
    if persona != "modi" {
        for w in ["Bhaiyon aur behno", "bhaiyon aur behno", "Bhaiyon aur Behno", "Mitron", "mitron", "MITRON", "Mitro,", "मित्रों", "मित्र", "भाइयों और बहनों"] {
            s = s.replace(w, "");
        }
    }
    if persona != "allmight" {
        s = s.replace("Young man", "").replace("young man", "");
    }
    // Drop bracketed asides "(mitrakshara)" and every "Mitron(s)" after the first.
    while let (Some(a), Some(b)) = (s.find('('), s.find(')')) {
        if b <= a {
            break;
        }
        s.replace_range(a..=b, "");
    }
    let mut seen = false;
    s = s
        .split_whitespace()
        .filter(|w| {
            let n = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            if n == "mitron" || n == "mitrons" || n == "mitro" {
                let keep = !seen;
                seen = true;
                keep
            } else {
                true
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let norm = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // Collapse immediately repeated 1-4 word runs.
    let mut words: Vec<String> = s.split_whitespace().map(String::from).collect();
    let mut changed = true;
    while changed {
        changed = false;
        'scan: for n in 1..=4 {
            let mut i = 0;
            while i + 2 * n <= words.len() {
                let a: Vec<String> = words[i..i + n].iter().map(|w| norm(w)).collect();
                let b: Vec<String> = words[i + n..i + 2 * n].iter().map(|w| norm(w)).collect();
                if a == b && a.iter().any(|w| !w.is_empty()) {
                    words.drain(i + n..i + 2 * n);
                    changed = true;
                    break 'scan;
                }
                i += 1;
            }
        }
    }
    let s = words.join(" ");
    // Sentences: no duplicates, at most 2.
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '।') {
            let t = cur.trim().to_string();
            cur.clear();
            let key: String = t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
            if !key.is_empty() && !out.iter().any(|o| o.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase() == key) {
                out.push(t);
            }
            if out.len() >= 2 {
                break;
            }
        }
    }
    if out.len() < 2 && !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    let mut r = out.join(" ");
    // Tidy leftovers from removed words: ", , " / leading commas.
    r = r.replace(" .", ".").replace(" !", "!");
    while r.contains(" ,") || r.contains(",,") {
        r = r.replace(" ,", ",").replace(",,", ",");
    }
    let r = r.trim_start_matches(|c: char| c == ',' || c == ';' || c == ':' || c == '-' || c.is_whitespace()).to_string();
    let mut r = r.split_whitespace().collect::<Vec<_>>().join(" ");
    if r.chars().count() > 170 {
        // Too long to speak: keep whole sentences that fit, else cut at a word.
        let first = out.first().cloned().unwrap_or_default();
        r = if first.chars().count() <= 170 && !first.is_empty() {
            first
        } else {
            let cut: String = r.chars().take(170).collect();
            cut.rsplit_once(' ').map(|(a, _)| a.to_string()).unwrap_or(cut) + "."
        };
    }
    signature(&r, persona)
}

/// Guarantees each character's voice even when the small model forgets it:
/// Modi opens with "Mitron," exactly once, Prime says "friend", All Might says "young man".
fn signature(r: &str, persona: &str) -> String {
    let r = r.trim();
    if r.is_empty() {
        return String::new();
    }
    let lower = r.to_lowercase();
    let lower_first = |s: &str| {
        let mut c = s.chars();
        match c.next() {
            Some(f) if !s.starts_with("I ") && !s.starts_with("I'") => f.to_lowercase().collect::<String>() + c.as_str(),
            Some(f) => f.to_string() + c.as_str(),
            None => String::new(),
        }
    };
    let out = match persona {
        "prime" if !lower.contains("friend") => format!("Friend, {}", lower_first(r)),
        "allmight" if !lower.contains("young man") => format!("Young man, {}", lower_first(r)),
        _ => r.to_string(),
    };
    let mut c = out.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Weekday 0=Mon..6=Sun for YYYY-MM-DD (Sakamoto).
fn weekday(date: &str) -> Option<u32> {
    let p: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    let (mut y, m, d) = (*p.first()?, *p.get(1)?, *p.get(2)?);
    const T: [i64; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if m < 3 {
        y -= 1;
    }
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d) % 7; // 0 = Sunday
    Some(((sun0 + 6) % 7) as u32)
}

/// Due date a line of text asks for: today/tonight, tomorrow, day after tomorrow, a weekday.
pub fn line_due(line: &str, today: &str) -> Option<String> {
    let has = |w: &str| line.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
    if line.contains("day after tomorrow") {
        return Some(add_days(today, 2));
    }
    if has("tomorrow") || has("tmrw") || has("tmr") {
        return Some(add_days(today, 1));
    }
    if has("today") || has("tonight") || has("now") {
        return Some(today.to_string());
    }
    let days = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let short = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let wd = weekday(today)?;
    for (i, (d, s)) in days.iter().zip(short).enumerate() {
        if has(d) || has(s) {
            let ahead = (i as u32 + 7 - wd) % 7;
            return Some(add_days(today, if ahead == 0 { 7 } else { ahead } as i64));
        }
    }
    None
}

/// Small models get due dates wrong ("plan for tomorrow" -> today, "due Friday" -> today).
/// The text decides: the task's own line first, then a heading line ("Here's your plan
/// for tomorrow:"), else no due date (never an invented "today").
fn fill_due_from_text(items: &mut [Value], text: &str, today: &str) {
    let lines: Vec<String> = text.lines().map(|l| l.to_lowercase()).filter(|l| !l.trim().is_empty()).collect();
    let is_item = |l: &str| {
        let t = l.trim_start();
        t.starts_with(['-', '*', '•', '·', '>', '[']) || t.chars().next().is_some_and(|c| c.is_ascii_digit())
    };
    let header_due = lines.iter().filter(|l| !is_item(l) || l.trim_end().ends_with(':')).find_map(|l| line_due(l, today));
    for it in items.iter_mut() {
        let title = it["title"].as_str().unwrap_or("").to_lowercase();
        let words: Vec<&str> = title.split_whitespace().filter(|w| w.len() > 2).collect();
        let score = |l: &&String| words.iter().filter(|w| l.contains(*w)).count();
        let best = lines.iter().filter(|l| is_item(l) || header_due.is_none()).filter(|l| score(l) > 0).max_by_key(score);
        let due = best.and_then(|l| line_due(l, today)).or_else(|| header_due.clone());
        it["due"] = json!(due.unwrap_or_default());
    }
}

/// Notepad inbox: %APPDATA%\deskpet\inbox.txt. Save text there -> tasks.
pub fn inbox_path() -> std::path::PathBuf {
    crate::store::path().with_file_name("inbox.txt")
}

pub fn spawn_inbox_watcher(shared: SharedRef, tx: Sender<AppEvent>) {
    // Load the model in the background so the first question isn't a 2-minute wait.
    std::thread::spawn(|| {
        if status()["ready"] == true {
            let _ = agent(300).post(&format!("{OLLAMA}/api/generate")).send_json(json!({ "model": model(), "keep_alive": "60m" }));
            crate::log("local brain warmed up");
        }
    });
    std::thread::spawn(move || {
        let p = inbox_path();
        if !p.exists() {
            let _ = std::fs::write(&p, "");
        }
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let body: String = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
            if body.trim().is_empty() {
                continue;
            }
            // Wait until the file stops changing (still typing / saving).
            std::thread::sleep(Duration::from_secs(2));
            if std::fs::read_to_string(&p).ok().as_deref() != Some(text.as_str()) {
                continue;
            }
            let _ = std::fs::write(&p, INBOX_HEADER);
            let (added, _) = bulk_tasks(&shared, &body);
            crate::log(&format!("inbox: {} task(s)", added.len()));
            if !added.is_empty() {
                let _ = tx.send(AppEvent::Say(format!("Added {} task{} from your inbox!", added.len(), if added.len() == 1 { "" } else { "s" })));
            }
        }
    });
}

const INBOX_HEADER: &str = "# Bell inbox: paste or type anything below, then save (Ctrl+S).\n# Bell turns it into tasks and clears this file.\n\n";

pub fn open_inbox() {
    let p = inbox_path();
    let cur = std::fs::read_to_string(&p).unwrap_or_default();
    if cur.trim().is_empty() {
        let _ = std::fs::write(&p, INBOX_HEADER);
    }
    let _ = std::process::Command::new("notepad").arg(&p).spawn();
}

// ---------------------------------------------------------------- day plan

fn plan_day(shared: &SharedRef) -> Result<String, String> {
    let msgs = [
        json!({ "role": "system", "content": format!(
            "You are Bell, a friendly study planner. Make a realistic plan for the rest of today from the open tasks. \
             Output 3-7 lines, each 'HH:MM - HH:MM  task' (24h), starting from now rounded up to the next 15 min, with \
             short breaks; deep-focus work earlier; skip what won't fit and add one final line 'Later: ...'. No other text.\n\n{}",
            context(shared)) }),
        json!({ "role": "user", "content": "Plan my day." }),
    ];
    let v = ollama_chat(&msgs, None, None)?;
    Ok(v["message"]["content"].as_str().unwrap_or("").trim().to_string())
}

// ---------------------------------------------------------------- http

fn respond(req: Request, v: Value) {
    let resp = Response::from_string(v.to_string()).with_header(Header::from_bytes("Content-Type", "application/json").unwrap());
    let _ = req.respond(resp);
}

/// /api/ai/* routes; called on its own thread (model calls take seconds).
pub fn handle(mut req: Request, shared: SharedRef, tx: Sender<AppEvent>) {
    let path = req.url().split('?').next().unwrap_or("").to_string();
    if path == "/api/ai/stt" {
        let mut wav = Vec::new();
        let _ = req.as_reader().take(16 << 20).read_to_end(&mut wav);
        let out = match crate::voice::transcribe(&wav) {
            Ok(t) => json!({ "ok": true, "text": t }),
            Err(e) => json!({ "ok": false, "err": e }),
        };
        return respond(req, out);
    }
    let mut s = String::new();
    let _ = req.as_reader().take(1 << 20).read_to_string(&mut s);
    let body: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    let out = match (req.method(), path.as_str()) {
        (Method::Get, "/api/ai/status") => status(),
        (Method::Post, "/api/ai/chat") => {
            let hist = body["messages"].as_array().cloned().unwrap_or_default();
            match chat(&shared, &tx, &hist) {
                Ok((reply, did)) => {
                    if body["speak"] == true {
                        // Hold the text until the voice actually starts, so they land together.
                        let (stx, srx) = std::sync::mpsc::channel::<()>();
                        crate::voice::speak_with(&reply, Some(Box::new(move || {
                            let _ = stx.send(());
                        })));
                        let _ = srx.recv_timeout(std::time::Duration::from_secs(30));
                    }
                    json!({ "ok": true, "reply": reply, "did": did })
                }
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/ai/bulk") => {
            let (added, ai) = bulk_tasks(&shared, body["text"].as_str().unwrap_or(""));
            json!({ "ok": true, "added": added, "ai": ai })
        }
        (Method::Post, "/api/ai/plan") => match plan_day(&shared) {
            Ok(p) => json!({ "ok": true, "plan": p }),
            Err(e) => json!({ "ok": false, "err": e }),
        },
        (Method::Get, "/api/ai/dialogues") => {
            let persona = shared.lock().map(|s| s.store.prefs.personality.clone()).unwrap_or_default();
            json!({ "ok": true, "persona": persona, "titles": crate::prime::dialogue_titles(&persona) })
        }
        (Method::Post, "/api/ai/dialogue") => {
            let n = body["n"].as_u64().filter(|n| *n > 0).map(|n| n as usize);
            match say_dialogue(&shared, &tx, n) {
                Ok(line) => json!({ "ok": true, "line": line }),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/ai/say") => {
            crate::voice::speak(body["text"].as_str().unwrap_or(""));
            json!({ "ok": true })
        }
        (Method::Post, "/api/ai/inbox") => {
            open_inbox();
            json!({ "ok": true })
        }
        _ => json!({ "ok": false, "err": "not found" }),
    };
    respond(req, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_replies() {
        assert_eq!(tidy_reply("Mitron, Mitron, mitron, you can do it!", "modi"), "Mitron, you can do it!");
        assert_eq!(tidy_reply("Mitron, rest well, friend.", "prime"), "Rest well, friend.");
        assert_eq!(tidy_reply("Keep going. Keep going. Keep going. Then sleep.", "prime"), "Friend, keep going. Then sleep.");
        assert_eq!(tidy_reply("One. Two. Three. Four.", "hype"), "One. Two.");
        assert_eq!(tidy_reply("Start with one small task.", "modi"), "Start with one small task.");
        assert_eq!(tidy_reply("Mitron, mitron, rest now.", "modi"), "Mitron, rest now.");
        assert_eq!(tidy_reply("Stand tall tonight.", "prime"), "Friend, stand tall tonight.");
        assert_eq!(tidy_reply("Mitron, focus is key Mitrons like you (mitrakshara) always win.", "modi"), "Mitron, focus is key like you always win.");
        assert!(foreign_reply("मित्रों, काम हो गया!", "prime"));
        assert!(!foreign_reply("मित्रों, काम हो गया!", "modi"));
        assert!(foreign_reply("Ha ha ha! Young man!", "modi"));
        assert!(echoes_prompt("Friend, you are a tiny desk robot and study buddy."));
        assert!(looks_like_list("Plan:\n- a\n- b\n- c"));
        assert!(!looks_like_list("error: x failed\n  at line 3\n  at line 9\nwhy does this fail?"));
        assert!(!echoes_prompt("Friend, finish one chapter tonight."));
    }

    #[test]
    fn pasted_due_dates() {
        // 2026-12-02 is a Wednesday
        assert_eq!(weekday("2026-12-02"), Some(2));
        let text = "Here's your plan for tomorrow:\n1. Finish the DBMS assignment - due Friday!!\n2. Call the bank";
        let mut items = vec![json!({"title": "Finish the DBMS assignment", "due": "today"}), json!({"title": "Call the bank", "due": "today"})];
        fill_due_from_text(&mut items, text, "2026-12-02");
        assert_eq!(items[0]["due"], "2026-12-04");
        assert_eq!(items[1]["due"], "2026-12-03");
        let mut plain = vec![json!({"title": "Buy milk", "due": "today"})];
        fill_due_from_text(&mut plain, "- buy milk\n- call mom", "2026-12-02");
        assert_eq!(plain[0]["due"], "");
    }
}

/// Speaks the persona's dialogue `n` (1-based, None = next in turn); the bubble shows when
/// the voice starts and the robot nods. Used by the app, the notch menu and "dialogue 3".
pub fn say_dialogue(shared: &SharedRef, tx: &Sender<AppEvent>, n: Option<usize>) -> Result<String, String> {
    let (persona, name) = shared.lock().map(|s| (s.store.prefs.personality.clone(), s.store.prefs.name.clone())).map_err(|_| "busy")?;
    let line = crate::prime::dialogue(&persona, &name, n)?;
    crate::device::post_async("/api/anim", json!({ "name": "nod" }));
    let (t2, l2) = (tx.clone(), line.clone());
    crate::voice::speak_with(&line, Some(Box::new(move || {
        let _ = t2.send(AppEvent::Reply(l2));
    })));
    Ok(line)
}
