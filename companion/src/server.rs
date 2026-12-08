//! Local everyday app: http://localhost:7777 (bound to 127.0.0.1 only).
//! Serves the UI, a small JSON API over the store, and proxies /pet/* to the robot.

use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::planner;
use crate::sound::{self, Sound};
use crate::store::{add_days, parse_hm, Habit, Reminder, Store, Task};
use crate::win;

pub const PORT: u16 = 7777;
const APP_HTML: &str = include_str!("app.html");
const NYXIE_ICON_PNG: &[u8] = crate::pet_motion::CANONICAL_PNG;

#[derive(Default, Clone)]
pub struct Live {
    pub label: String,
    pub category: String,
    pub minutes: u64,
    pub playing: bool,
    pub track: String,
    pub artist: String,
    pub pet_online: bool,
    /// unix seconds when focus mode ends (0 = off)
    pub focus_until: u64,
    /// Previous foreground app, retained so an explicit request can target it after
    /// the user has moved focus to Nyxie's chat window.
    pub last_foreground: Option<crate::win::WindowTarget>,
    /// A direct Notepad launch can be followed by a typing command in a fresh wake session.
    pub notepad_followup_until: Option<u64>,
    /// A particular Claude/Codex approval control waiting for confirmation.
    pub pending_approval: Option<PendingApproval>,
    /// Windows UserNotificationListener consent state.
    pub notification_access: String,
    pub voice_status: String,
    pub voice_last_input: String,
    /// A fired reminder waiting for the voice thread to read it out.
    pub spoken_reminder: Option<String>,
    pub voice_partial: String,
    /// "Did you mean ...?" waiting for a spoken answer.
    pub pending_guess: Option<crate::guess::Pending>,
    /// "Which Chrome profile?" waiting for the next message.
    pub pending_profile: Option<crate::browser::Pending>,
    /// A "Teach Nyxie" word for the voice thread to listen for, until this Unix time.
    pub teach: Option<(String, u64)>,
    /// How the last lesson went, shown in Settings.
    pub teach_note: String,
    pub web_reference: Option<(String, String)>,
    pub pending_routine: Option<(crate::routines::Routine, u64)>,
    /// A recently captured notification; its voice prompt is armed until this Unix time.
    pub notification_prompt: Option<(u64, u64)>,
    /// Exact referent for "open it" after a read, independent of the wake window.
    pub notification_read_back: Option<(u64, u64)>,
    /// A request from voice or chat to display the saved item in the native panel.
    pub notification_panel: Option<(u64, u64, u64)>,
    /// A direct AI request to dismiss a notification, awaiting an explicit confirmation.
    pub pending_notification_dismiss: Option<u64>,
}

/// What a confirmation will do.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingAction {
    Approve,
    Send,
    Click,
    Key(String),
}

#[derive(Clone)]
pub struct PendingApproval {
    pub summary: String,
    pub target: crate::win::WindowTarget,
    pub runtime_id: Vec<i32>,
    pub action: PendingAction,
    pub expires_at: u64,
}

pub struct Shared {
    pub store: Store,
    pub live: Live,
}

pub type SharedRef = Arc<Mutex<Shared>>;

pub enum AppEvent {
    TaskDone(String),
    Claude { state: String, project: String },
    Say(String),
    ReadNotification(String),
    PetReaction(crate::pet_motion::Reaction),
    PetScene(crate::pet_life::Scene),
    NotchStyle(crate::notch::Style),
    PetLook(crate::overlay::LookUpdate),
    FocusStarted(u32),
    NotificationCaptured { source: String, prompted: bool },
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn start(shared: SharedRef, tx: Sender<AppEvent>, pet_host: String) {
    let server = match Server::http(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => {
            crate::log(&format!("app server failed to start on {PORT}: {e}"));
            return;
        }
    };
    crate::log(&format!("app at http://localhost:{PORT}"));
    let proxy = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            if !local_request(&req) {
                let _ = req.respond(json_resp(json!({"ok": false, "err": "Nyxie only accepts requests from her local app."}), 403));
                continue;
            }
            if req.url().starts_with("/api/media") {
                // Uploads + ffmpeg take seconds: own thread.
                std::thread::spawn(move || crate::robot_media::handle(req));
                continue;
            }
            if req.url().starts_with("/api/ai/") {
                // Model calls take seconds; don't stall the rest of the app.
                let (sh, t) = (shared.clone(), tx.clone());
                std::thread::spawn(move || crate::ai::handle(req, sh, t));
                continue;
            }
            handle(req, &shared, &tx, &proxy, &pet_host);
        }
    });
}

fn local_request(req: &Request) -> bool {
    let header = |name| req.headers().iter().find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str());
    let Some(host) = header("Host") else { return false };
    if !matches!(host, "127.0.0.1:7777" | "localhost:7777") {
        return false;
    }
    if header("Sec-Fetch-Site").is_some_and(|site| site != "same-origin" && site != "none") {
        return false;
    }
    if let Some(origin) = header("Origin") {
        if origin.strip_prefix("http://") != Some(host) {
            return false;
        }
    }
    let path = req.url().split('?').next().unwrap_or("");
    if req.method() == &Method::Post && (matches!(path, "/api/ai/chat" | "/api/ai/confirmation" | "/api/prefs" | "/api/reply-cache/clear" | "/api/pet-reaction" | "/api/pet-scene" | "/api/notch-style" | "/api/pet-look" | "/api/notification-panel/seen" | "/api/routines/forget" | "/api/contacts/import" | "/api/teach" | "/api/teach/forget")
        || (path.starts_with("/api/notifications/") && path.ends_with("/open-app"))) {
        return header("Content-Type")
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    }
    true
}

fn json_resp(v: Value, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(v.to_string())
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
}

fn body_json(req: &mut Request) -> Value {
    let mut s = String::new();
    let _ = req.as_reader().take(1 << 20).read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or(Value::Null)
}

/// "Finish lab report 40m ! tomorrow #hard" -> Task fields.
pub fn quick_add(input: &str, today: &str, id: u64) -> Option<Task> {
    let mut title = Vec::new();
    let mut est = 30;
    let mut prio = 1;
    let mut due = None;
    let mut hard = false;
    for tok in input.split_whitespace() {
        let lower = tok.to_lowercase();
        let num = |suffix: char| {
            lower
                .strip_suffix(suffix)
                .and_then(|n| n.parse::<u32>().ok())
        };
        if let Some(m) = num('m') {
            est = m.clamp(5, 600);
        } else if let Some(h) = num('h') {
            est = h.saturating_mul(60).clamp(5, 600);
        } else if lower == "!" || lower == "!!" {
            prio = 2;
        } else if lower == "today" {
            due = Some(today.to_string());
        } else if lower == "tomorrow" || lower == "tmrw" {
            due = Some(add_days(today, 1));
        } else if lower == "#hard" || lower == "#deep" {
            hard = true;
        } else {
            title.push(tok);
        }
    }
    let title = title.join(" ");
    (!title.is_empty()).then_some(Task {
        id,
        title,
        done: false,
        done_on: None,
        due,
        est_min: est,
        priority: prio,
        hard,
    })
}

fn state_json(sh: &Shared) -> Value {
    let (cached_replies, learned_tool_phrases) = crate::reply_cache::counts();
    let now = win::local_now();
    let today = now.date();
    let plan = planner::plan(&sh.store, &now);
    let habits: Vec<Value> = sh
        .store
        .habits
        .iter()
        .map(|h| json!({"id": h.id, "name": h.name, "time": h.time, "done_today": h.done_on(&today), "streak": h.streak(&today)}))
        .collect();
    let day = sh.store.stats.get(&today).cloned().unwrap_or_default();
    let focus_left = sh.live.focus_until.saturating_sub(unix_now());
    json!({
        "today": today,
        "hour": now.hour,
        "prefs": sh.store.prefs,
        "tasks": sh.store.tasks,
        "reminders": sh.store.reminders,
        "habits": habits,
        "notes": sh.store.notes,
        "routines": sh.store.routines,
        "learned_words": crate::teach::learned(),
        "plan": plan,
        "stats": { "per_cat": day.per_cat, "tasks_done": day.tasks_done, "code_by_hour": day.code_by_hour },
        "live": {
            "label": sh.live.label, "category": sh.live.category, "minutes": sh.live.minutes,
            "playing": sh.live.playing, "track": sh.live.track, "artist": sh.live.artist,
            "pet_online": sh.live.pet_online, "focus_left_s": focus_left,
            "notch_style": crate::overlay::active_style().key(),
            "pet_look": crate::overlay::active_look(),
            "notification_panel": sh.live.notification_panel.filter(|(_, _, until)| *until >= unix_now()).map(|(id, request, _)| json!({"id":id,"request":request})),
            "notification_access": sh.live.notification_access,
            "voice_status": sh.live.voice_status,
            "voice_last_input": sh.live.voice_last_input,
            "voice_partial": sh.live.voice_partial,
            "teach_note": sh.live.teach_note,
            "cached_replies": cached_replies,
            "learned_tool_phrases": learned_tool_phrases,
            "web_source": sh.live.web_reference.as_ref().map(|(title, url)| json!({"title":title,"url":url})),
            "notification_count": sh.store.notifications.len(),
            "unread_notifications": sh.store.notifications.iter().filter(|n| !n.read).count(),
            "notification_prompt_active": sh.live.notification_prompt.is_some_and(|(_, until)| until >= unix_now()),
            "notification_dismiss_pending": sh.live.pending_notification_dismiss.is_some(),
            "approval": sh.live.pending_approval.as_ref().filter(|a| a.expires_at >= unix_now()).map(|a| json!({
                "summary": &a.summary,
                "window": &a.target.title,
                "app": &a.target.exe,
            })),
        },
    })
}

fn id_from(path: &str, prefix: &str) -> Option<u64> {
    path.strip_prefix(prefix)?.split('/').next()?.parse().ok()
}

fn handle(
    mut req: Request,
    shared: &SharedRef,
    tx: &Sender<AppEvent>,
    proxy: &ureq::Agent,
    pet_host: &str,
) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let method = req.method().clone();

    if method == Method::Post && path == "/api/reply-cache/clear" {
        let body = body_json(&mut req);
        if body["confirm"].as_bool() != Some(true) {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Confirm clearing saved replies and tool phrases."}), 400));
            return;
        }
        let (body, code) = match crate::reply_cache::clear() {
            Ok(()) => (json!({"ok":true}), 200),
            Err(error) => (json!({"ok":false,"err":error}), 500),
        };
        let _ = req.respond(json_resp(body, code));
        return;
    }

    if method == Method::Post && path == "/api/pet-look" {
        let body = body_json(&mut req);
        let Ok(update) = serde_json::from_value::<crate::overlay::LookUpdate>(body) else {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Unknown appearance setting"}), 400));
            return;
        };
        let ok = tx.send(AppEvent::PetLook(update)).is_ok();
        let _ = req.respond(json_resp(json!({"ok":ok}), if ok { 200 } else { 503 }));
        return;
    }
    if method == Method::Get {
        if let Some(costume) = path.strip_prefix("/assets/costume/").and_then(|name| name.strip_suffix(".png")).and_then(crate::costume::Costume::named) {
            if let Ok(bytes) = crate::overlay::costume_preview(costume).encode_png() {
                let _ = req.respond(Response::from_data(bytes).with_header(Header::from_bytes("Content-Type", "image/png").unwrap()));
                return;
            }
        }
    }

    if method == Method::Post && path == "/api/notch-style" {
        let body = body_json(&mut req);
        let Some(style) = body["style"].as_str().and_then(crate::notch::Style::named) else {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Unknown notch style"}), 400));
            return;
        };
        let ok = tx.send(AppEvent::NotchStyle(style)).is_ok();
        let _ = req.respond(json_resp(json!({"ok":ok}), if ok { 200 } else { 503 }));
        return;
    }
    if method == Method::Post && path == "/api/pet-scene" {
        let body = body_json(&mut req);
        let Some(scene) = body["name"].as_str().and_then(crate::pet_life::Scene::named) else {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Unknown Nyxie activity"}), 400));
            return;
        };
        let ok = tx.send(AppEvent::PetScene(scene)).is_ok();
        let _ = req.respond(json_resp(json!({"ok":ok}), if ok { 200 } else { 503 }));
        return;
    }
    if method == Method::Post && path == "/api/pet-reaction" {
        let body = body_json(&mut req);
        let Some(reaction) = body["name"].as_str().and_then(crate::pet_motion::Reaction::named) else {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Unknown Nyxie reaction"}), 400));
            return;
        };
        let ok = tx.send(AppEvent::PetReaction(reaction)).is_ok();
        let _ = req.respond(json_resp(json!({"ok":ok}), if ok { 200 } else { 503 }));
        return;
    }
    if method == Method::Post && path == "/api/routines/forget" {
        let body = body_json(&mut req);
        let key = body["name"].as_str().unwrap_or("").trim().to_lowercase();
        let mut sh = shared.lock().unwrap();
        if let Some(routine) = sh.store.routines.remove(&key) {
            if sh.store.save_checked().is_err() {
                sh.store.routines.insert(key, routine);
                let _ = req.respond(json_resp(json!({"ok":false,"err":"Couldn't save the routine list"}), 500));
                return;
            }
        }
        let _ = req.respond(json_resp(state_json(&sh), 200));
        return;
    }
    if method == Method::Get && (path == "/" || path == "/index.html") {
        let resp = Response::from_string(APP_HTML)
            .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap());
        let _ = req.respond(resp);
        return;
    }

    if method == Method::Get && path == "/assets/nyxie.png" {
        let resp = Response::from_data(NYXIE_ICON_PNG.to_vec())
            .with_header(Header::from_bytes("Content-Type", "image/png").unwrap());
        let _ = req.respond(resp);
        return;
    }

    if path == "/api/pet-url" {
        let url = crate::device::current_base()
            .or_else(|| (!pet_host.trim().is_empty()).then(|| format!("http://{pet_host}")));
        let _ = req.respond(json_resp(json!({ "ok": true, "url": url }), 200));
        return;
    }

    // Notification contents are returned only after an explicit inbox request.
    if method == Method::Get {
        if let Some(id) = path.strip_prefix("/api/notifications/").and_then(|id| id.parse::<u64>().ok()) {
            let sh = shared.lock().unwrap();
            let note = sh.store.notifications.iter().find(|note| note.id == id);
            let _ = req.respond(json_resp(json!({"ok":note.is_some(), "notification":note}), if note.is_some() { 200 } else { 404 }));
            return;
        }
    }
    if method == Method::Post && path == "/api/notification-panel/seen" {
        let body = body_json(&mut req);
        let mut sh = shared.lock().unwrap();
        if sh.live.notification_panel.is_some_and(|(_, request, _)| Some(request) == body["request"].as_u64()) {
            sh.live.notification_panel = None;
        }
        let _ = req.respond(json_resp(json!({"ok":true}), 200));
        return;
    }
    if method == Method::Get && path == "/api/notifications" {
        let sh = shared.lock().unwrap();
        let _ = req.respond(json_resp(
            json!({"ok": true, "notifications": sh.store.notifications}),
            200,
        ));
        return;
    }
    if method == Method::Post && path == "/api/notifications/confirmation" {
        let body = body_json(&mut req);
        let mut sh = shared.lock().unwrap();
        let Some(id) = sh.live.pending_notification_dismiss.take() else {
            let _ = req.respond(json_resp(
                json!({"ok": false, "err": "no notification dismissal is waiting"}),
                400,
            ));
            return;
        };
        if body["confirm"].as_bool().unwrap_or(false) {
            sh.store.notifications.retain(|n| n.id != id);
            if sh
                .live
                .notification_prompt
                .is_some_and(|(prompt_id, _)| prompt_id == id)
            {
                sh.live.notification_prompt = None;
            }
            sh.store.save();
        }
        let _ = req.respond(json_resp(state_json(&sh), 200));
        return;
    }
    if method == Method::Post && path.starts_with("/api/notifications/") {
        let id = match id_from(&path, "/api/notifications/") {
            Some(id) => id,
            None => {
                let _ = req.respond(json_resp(json!({"ok": false, "err": "bad id"}), 400));
                return;
            }
        };
        if path.ends_with("/open-app") {
            let note = shared.lock().unwrap().store.notifications.iter().find(|note| note.id == id).cloned();
            let result = note.ok_or_else(|| "Notification no longer in the inbox".to_string())
                .and_then(|note| crate::desktop::open_notification_app(&note.source_key, &note.source));
            let body = match result {
                Ok(result) => json!({"ok":true, "result":result}),
                Err(error) => json!({"ok":false, "err":error}),
            };
            let _ = req.respond(json_resp(body, 200));
            return;
        }
        if !path.ends_with("/read") {
            let _ = req.respond(json_resp(json!({"ok":false,"err":"Unknown notification action"}), 404));
            return;
        }
        let mut sh = shared.lock().unwrap();
        let Some(notification) = sh.store.notifications.iter_mut().find(|n| n.id == id) else {
            let _ = req.respond(json_resp(
                json!({"ok": false, "err": "notification not found"}),
                404,
            ));
            return;
        };
        notification.read = true;
        // Keep the short-lived voice referent after a user reads the item in
        // the inbox. That lets a follow-up like "open it" still target it.
        sh.store.save();
        sh.live.notification_read_back = Some((id, unix_now() + 300));
        let _ = req.respond(json_resp(state_json(&sh), 200));
        return;
    }
    if method == Method::Delete && path.starts_with("/api/notifications/") {
        let id = match id_from(&path, "/api/notifications/") {
            Some(id) => id,
            None => {
                let _ = req.respond(json_resp(json!({"ok": false, "err": "bad id"}), 400));
                return;
            }
        };
        let mut sh = shared.lock().unwrap();
        sh.store.notifications.retain(|n| n.id != id);
        if sh
            .live
            .notification_prompt
            .is_some_and(|(prompt_id, _)| prompt_id == id)
        {
            sh.live.notification_prompt = None;
        }
        sh.store.save();
        let _ = req.respond(json_resp(state_json(&sh), 200));
        return;
    }

    if let Some(rest) = path.strip_prefix("/pet/") {
        let Some(base) = crate::device::current_base()
            .or_else(|| (!pet_host.trim().is_empty()).then(|| format!("http://{pet_host}")))
        else {
            let _ = req.respond(json_resp(
                json!({"ok": false, "err": "optional desk display is not configured; start Nyxie with --host <IP> to enable it"}),
                503,
            ));
            return;
        };
        if rest.starts_with("api/view") {
            crate::robot_media::stop_stream(); // picking a screen ends a media stream
        }
        let target = format!("{base}/{rest}");
        let res = if method == Method::Post {
            let body = body_json(&mut req);
            proxy.post(&target).send_json(body)
        } else {
            proxy.get(&target).call()
        };
        let resp = match res {
            Ok(r) => json_resp(r.into_json::<Value>().unwrap_or(json!({"ok": true})), 200),
            Err(e) => json_resp(json!({"ok": false, "err": e.to_string()}), 502),
        };
        let _ = req.respond(resp);
        return;
    }

    let body = if method == Method::Post {
        body_json(&mut req)
    } else {
        Value::Null
    };
    if method == Method::Post && path == "/api/contacts/import" {
        let text = |key: &str| body.get(key).and_then(|v| v.as_str()).unwrap_or("");
        let reply = match crate::whatsapp::import(text("vcf"), text("country")) {
            Ok((added, skipped)) => json!({"ok": true, "added": added, "skipped": skipped}),
            Err(error) => json!({"ok": false, "err": error}),
        };
        let _ = req.respond(json_resp(reply, 200));
        return;
    }
    let today = win::local_now().date();
    let mut sh = shared.lock().unwrap();
    let mut changed = true;
    let sounds = sh.store.prefs.sounds;

    let result: Result<(), &str> = (|| {
        match (&method, path.as_str()) {
            (Method::Get, "/api/state") => {
                changed = false;
            }
            (Method::Post, "/api/teach") => {
                changed = false;
                if !sh.store.prefs.voice_enabled {
                    return Err("Turn on the wake word microphone first.");
                }
                if matches!(sh.live.voice_status.as_str(), "models_missing" | "mic_unavailable") {
                    return Err("The microphone or speech models aren't ready.");
                }
                if sh.live.teach.as_ref().is_some_and(|(_, until)| *until >= unix_now()) {
                    return Err("Nyxie is already learning a word.");
                }
                let meant = crate::teach::check(body["meant"].as_str().unwrap_or(""), &crate::teach::learned())?;
                sh.live.teach = Some((meant, unix_now() + 90));
                sh.live.teach_note.clear();
            }
            (Method::Post, "/api/teach/forget") => {
                changed = false;
                crate::teach::forget(body["meant"].as_str().unwrap_or(""))?;
            }
            (Method::Post, "/api/tasks") => {
                let id = sh.store.new_id();
                let task = if let Some(q) = body["quick"].as_str() {
                    quick_add(q, &today, id).ok_or("empty task")?
                } else {
                    let title = body["title"].as_str().unwrap_or("").trim().to_string();
                    if title.is_empty() {
                        return Err("title required");
                    }
                    Task {
                        id,
                        title,
                        done: false,
                        done_on: None,
                        due: body["due"].as_str().map(str::to_string),
                        est_min: body["est_min"].as_u64().unwrap_or(30).clamp(5, 600) as u32,
                        priority: body["priority"].as_u64().unwrap_or(1).min(2) as u8,
                        hard: body["hard"].as_bool().unwrap_or(false),
                    }
                };
                sh.store.tasks.push(task);
            }
            (Method::Post, p) if p.starts_with("/api/tasks/") => {
                let id = id_from(p, "/api/tasks/").ok_or("bad id")?;
                let mut done_title = None;
                {
                    let t = sh
                        .store
                        .tasks
                        .iter_mut()
                        .find(|t| t.id == id)
                        .ok_or("no task")?;
                    if let Some(d) = body["done"].as_bool() {
                        if d && !t.done {
                            done_title = Some(t.title.clone());
                            t.done_on = Some(today.clone());
                        }
                        if !d {
                            t.done_on = None;
                        }
                        t.done = d;
                    }
                    if let Some(v) = body["title"].as_str() {
                        t.title = v.to_string();
                    }
                    if let Some(v) = body["est_min"].as_u64() {
                        t.est_min = v.clamp(5, 600) as u32;
                    }
                    if body.get("due").is_some() {
                        t.due = body["due"].as_str().map(str::to_string);
                    }
                    if let Some(v) = body["priority"].as_u64() {
                        t.priority = v.min(2) as u8;
                    }
                    if let Some(v) = body["hard"].as_bool() {
                        t.hard = v;
                    }
                }
                if let Some(title) = done_title {
                    sh.store.day(&today).tasks_done += 1;
                    let _ = tx.send(AppEvent::TaskDone(title));
                }
            }
            (Method::Delete, p) if p.starts_with("/api/tasks/") => {
                let id = id_from(p, "/api/tasks/").ok_or("bad id")?;
                sh.store.tasks.retain(|t| t.id != id);
            }
            (Method::Post, "/api/tasks-clear-done") => {
                sh.store.tasks.retain(|t| !t.done);
            }
            (Method::Post, "/api/reminders") => {
                let text = body["text"].as_str().unwrap_or("").trim().to_string();
                let kind = body["kind"].as_str().unwrap_or("daily").to_string();
                if text.is_empty() || !["once", "daily", "every"].contains(&kind.as_str()) {
                    return Err("text and kind required");
                }
                let time = body["time"].as_str().map(str::to_string);
                if kind != "every" && time.as_deref().and_then(parse_hm).is_none() {
                    return Err("time HH:MM required");
                }
                let id = sh.store.new_id();
                sh.store.reminders.push(Reminder {
                    id,
                    text,
                    date: if kind == "once" {
                        Some(
                            body["date"]
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or(today.clone()),
                        )
                    } else {
                        None
                    },
                    kind,
                    time,
                    every_min: body["every_min"].as_u64().unwrap_or(60).clamp(5, 24 * 60) as u32,
                    enabled: true,
                    last_fired: unix_now() as i64,
                });
            }
            (Method::Post, p) if p.starts_with("/api/reminders/") => {
                let id = id_from(p, "/api/reminders/").ok_or("bad id")?;
                let r = sh
                    .store
                    .reminders
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or("no reminder")?;
                if let Some(e) = body["enabled"].as_bool() {
                    r.enabled = e;
                }
            }
            (Method::Delete, p) if p.starts_with("/api/reminders/") => {
                let id = id_from(p, "/api/reminders/").ok_or("bad id")?;
                sh.store.reminders.retain(|r| r.id != id);
            }
            (Method::Post, "/api/notes") => {
                let text = body["text"].as_str().unwrap_or("").trim().to_string();
                if text.is_empty() {
                    return Err("empty note");
                }
                let id = sh.store.new_id();
                sh.store.notes.insert(
                    0,
                    crate::store::Note {
                        id,
                        text,
                        at: unix_now(),
                        pinned: false,
                    },
                );
                sh.store.notes.truncate(500);
            }
            (Method::Post, p) if p.starts_with("/api/notes/") && p.ends_with("/pin") => {
                let id = id_from(p, "/api/notes/").ok_or("bad id")?;
                let n = sh
                    .store
                    .notes
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or("no note")?;
                n.pinned = !n.pinned;
            }
            (Method::Post, p) if p.starts_with("/api/notes/") && p.ends_with("/task") => {
                let id = id_from(p, "/api/notes/").ok_or("bad id")?;
                let text = sh
                    .store
                    .notes
                    .iter()
                    .find(|n| n.id == id)
                    .ok_or("no note")?
                    .text
                    .clone();
                let tid = sh.store.new_id();
                let t = quick_add(text.lines().next().unwrap_or(""), &today, tid).ok_or("empty")?;
                sh.store.tasks.push(t);
                sh.store.notes.retain(|n| n.id != id);
            }
            (Method::Delete, p) if p.starts_with("/api/notes/") => {
                let id = id_from(p, "/api/notes/").ok_or("bad id")?;
                sh.store.notes.retain(|n| n.id != id);
            }
            (Method::Post, "/api/habits") => {
                let name = body["name"].as_str().unwrap_or("").trim().to_string();
                if name.is_empty() {
                    return Err("name required");
                }
                let id = sh.store.new_id();
                let time = body["time"]
                    .as_str()
                    .filter(|t| parse_hm(t).is_some())
                    .map(str::to_string);
                sh.store.habits.push(Habit {
                    id,
                    name,
                    time,
                    done_days: vec![],
                    nudged_on: None,
                });
            }
            (Method::Post, p) if p.starts_with("/api/habits/") && p.ends_with("/check") => {
                let id = id_from(p, "/api/habits/").ok_or("bad id")?;
                let h = sh
                    .store
                    .habits
                    .iter_mut()
                    .find(|h| h.id == id)
                    .ok_or("no habit")?;
                if h.done_on(&today) {
                    h.done_days.retain(|d| d != &today);
                } else {
                    h.done_days.push(today.clone());
                    h.done_days.sort();
                    let streak = h.streak(&today);
                    let _ = tx.send(AppEvent::Say(format!(
                        "{} done! {}-day streak.",
                        h.name, streak
                    )));
                    if sounds {
                        sound::play(Sound::Purr);
                    }
                }
            }
            (Method::Delete, p) if p.starts_with("/api/habits/") => {
                let id = id_from(p, "/api/habits/").ok_or("bad id")?;
                sh.store.habits.retain(|h| h.id != id);
            }
            (Method::Post, "/api/prefs") => {
                let mut prefs = serde_json::to_value(&sh.store.prefs).unwrap_or(json!({}));
                if let (Some(dst), Some(src)) = (prefs.as_object_mut(), body.as_object()) {
                    for (k, v) in src {
                        if dst.contains_key(k) {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                }
                let mut updated: crate::store::Prefs =
                    serde_json::from_value(prefs).map_err(|_| "bad prefs")?;
                if body.get("whatsapp_contacts").is_some() {
                    let mut contacts = std::collections::BTreeMap::new();
                    if updated.whatsapp_contacts.len() > 128 {
                        return Err("Save up to 128 WhatsApp contacts.");
                    }
                    for (alias, number) in updated.whatsapp_contacts {
                        let alias = alias.trim().to_lowercase();
                        if alias.is_empty() || alias.chars().count() > 60
                            || alias.chars().any(char::is_control)
                        {
                            return Err("Use a WhatsApp contact name up to 60 characters.");
                        }
                        let digits = crate::desktop::whatsapp_number(number.trim())
                            .ok_or("Use an international phone number starting with +.")?;
                        if contacts.insert(alias, format!("+{digits}")).is_some() {
                            return Err("Each WhatsApp contact name must be unique.");
                        }
                    }
                    updated.whatsapp_contacts = contacts;
                }
                if !updated.hide_banners {
                    crate::banners::restore();
                }
                // Settings can remove corrections. Only an explicit correction
                // turn following an app request can create one.
                updated.app_name_corrections.retain(|name, app| {
                    sh.store.prefs.app_name_corrections.get(name) == Some(app)
                });
                sh.store.prefs = updated;
            }
            (Method::Post, "/api/focus") => {
                let mins = body["minutes"].as_u64().unwrap_or(0).min(240);
                sh.live.focus_until = if mins == 0 { 0 } else { unix_now() + mins * 60 };
                changed = false;
                if mins > 0 {
                    let _ = tx.send(AppEvent::FocusStarted(mins as u32));
                }
            }
            (Method::Post, "/api/claude") => {
                changed = false;
                let _ = tx.send(AppEvent::Claude {
                    state: body["state"].as_str().unwrap_or("none").to_string(),
                    project: body["project"].as_str().unwrap_or("").to_string(),
                });
            }
            (Method::Post, "/api/test-sound") => {
                changed = false;
                sound::play(Sound::Purr);
            }
            _ => return Err("not found"),
        }
        Ok(())
    })();

    let resp = match result {
        Ok(()) => {
            if changed {
                sh.store.save();
            }
            json_resp(state_json(&sh), 200)
        }
        Err("not found") => json_resp(json!({"ok": false, "err": "not found"}), 404),
        Err(e) => json_resp(json!({"ok": false, "err": e}), 400),
    };
    drop(sh);
    let _ = req.respond(resp);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_add_parses_tokens() {
        let t = quick_add("Finish lab report 40m ! tomorrow #hard", "2026-11-26", 1).unwrap();
        assert_eq!(t.title, "Finish lab report");
        assert_eq!(t.est_min, 40);
        assert_eq!(t.priority, 2);
        assert_eq!(t.due.as_deref(), Some("2026-11-27"));
        assert!(t.hard);
        assert!(quick_add("  1h ", "2026-11-26", 2).is_none());
    }

    #[test]
    fn notification_contents_are_not_in_polled_state() {
        let mut store = Store::default();
        store
            .notifications
            .push(crate::store::CapturedNotification {
                id: 1,
                source: "Mail".into(),
                source_key: "mail.app".into(),
                title: "Private title".into(),
                body: "Private body".into(),
                at: 1,
                platform_id: 1,
                platform_time: 1,
                read: false,
            });
        let shared = Shared {
            store,
            live: Live::default(),
        };
        let state = state_json(&shared);
        assert_eq!(state["live"]["unread_notifications"], 1);
        let serialized = state.to_string();
        assert!(!serialized.contains("Private title"));
        assert!(!serialized.contains("Private body"));
    }
}
