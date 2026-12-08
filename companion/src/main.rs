//! Nyxie: Mukul's animated desktop pet and task helper, with an optional ESP32
//! desk display. Her replies are text; expression sounds are synthesized cats.
//!
//! Usage:
//!   nyxie [--host <display-ip>] [--name Mukul] [--no-overlay]
//!   nyxie --once                 print what it detects right now
//!   nyxie --test-toast           send a toast to test the Windows notification relay
//!   nyxie --claude <state>       Claude Code hook: working|waiting|done|none
//!   nyxie --install|--uninstall  autostart at login (HKCU Run key)

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod ai;
mod appwin;
mod art;
mod banners;
mod browser;
mod commands;
mod control;
mod feeds;
mod guess;
mod costume;
mod desktop;
mod device;
mod hindi;
mod hype;
mod intent;
mod lyrics;
mod media;
mod notifications;
mod nyxie;
mod notch;
mod online;
mod overlay;
mod pet_motion;
mod pet_rig;
mod pet_fx;
mod pet_life;
mod pet_react;
mod planner;
mod reply_cache;
mod tool_phrase;
mod robot_media;
mod routines;
mod server;
mod sound;
mod spotify;
mod store;
mod teach;
mod voice;
mod whatsapp;
mod win;

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Read, Write};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

use activity::{classify, Tracker};
use device::Device;
use hype::{Hype, Say};
use win::ExeCache;

const DEFAULT_HOST: &str = "";
const DEFAULT_NAME: &str = "Mukul";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Nyxie";
const CHILD_ENV: &str = "DESKPET_HOOK_CHILD";

static LOG: OnceLock<Mutex<Option<File>>> = OnceLock::new();

pub fn log(msg: &str) {
    let line = format!("[{}] {msg}\n", unix_secs());
    #[cfg(debug_assertions)]
    eprint!("{line}");
    let lock = LOG.get_or_init(|| {
        let path = std::env::temp_dir().join("nyxie.log");
        // Append: helper processes (hook, app window) must not wipe the pet's log.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
            let _ = std::fs::remove_file(&path);
        }
        Mutex::new(OpenOptions::new().create(true).append(true).open(path).ok())
    });
    if let Ok(mut f) = lock.lock() {
        if let Some(f) = f.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Release builds have no console; borrow the parent terminal for CLI output.
fn attach_console() {
    #[cfg(not(debug_assertions))]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
}

struct Config {
    host: String,
    name: String,
    overlay: bool,
}

enum Cmd {
    Run(Config),
    App,
    Once,
    TestToast,
    PreviewMotion(String),
    Claude(Config, String, Option<String>),
    Install(Config),
    Uninstall,
    Help,
}

fn parse_args() -> Result<Cmd, String> {
    let mut host = std::env::var("DESKPET_HOST").unwrap_or_else(|_| DEFAULT_HOST.to_string());
    let mut name = DEFAULT_NAME.to_string();
    let mut mode = "run";
    let mut claude_state = String::new();
    let mut project = None;
    let mut overlay = true;
    let mut preview_dir = String::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--host" => host = args.next().ok_or("--host needs a value")?,
            "--name" => name = args.next().ok_or("--name needs a value")?,
            "--project" => project = Some(args.next().ok_or("--project needs a value")?),
            "--preview-motion" => {
                mode = "preview-motion";
                preview_dir = args.next().ok_or("--preview-motion needs an output directory")?;
            }
            "--once" => mode = "once",
            "--test-toast" => mode = "test-toast",
            "--no-overlay" => overlay = false,
            "--claude" => {
                mode = "claude";
                claude_state = args.next().ok_or("--claude needs a state")?;
            }
            "--app" => mode = "app",
            "--install" => mode = "install",
            "--uninstall" => mode = "uninstall",
            "-h" | "--help" => mode = "help",
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let cfg = Config {
        host,
        name,
        overlay,
    };
    Ok(match mode {
        "once" => Cmd::Once,
        "preview-motion" => Cmd::PreviewMotion(preview_dir),
        "test-toast" => Cmd::TestToast,
        "claude" => Cmd::Claude(cfg, claude_state, project),
        "install" => Cmd::Install(cfg),
        "app" => Cmd::App,
        "uninstall" => Cmd::Uninstall,
        "help" => Cmd::Help,
        _ => Cmd::Run(cfg),
    })
}

fn install(cfg: &Config) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmdline = format!("\"{}\"", exe.display());
    if !cfg.host.trim().is_empty() {
        cmdline.push_str(&format!(" --host \"{}\"", cfg.host));
    }
    cmdline.push_str(&format!(" --name \"{}\"", cfg.name));
    if !cfg.overlay {
        cmdline.push_str(" --no-overlay");
    }
    let status = std::process::Command::new("reg")
        .args([
            "add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &cmdline, "/f",
        ])
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("reg add failed: {status}"))
    }
}

fn uninstall() -> Result<(), String> {
    let status = std::process::Command::new("reg")
        .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("reg delete failed: {status}"))
    }
}

fn print_once() {
    let mut cache = ExeCache::new();
    let idle = Duration::from_millis(win::idle_ms());
    let fg = win::foreground(&mut cache);
    println!("foreground : {:?}", fg);
    println!("activity   : {:?}", classify(fg, idle));
    println!("idle       : {}s", idle.as_secs());
    match media::Media::new() {
        Some(m) => {
            let t = m.track();
            println!("media      : {:?}", t);
            if t.is_some() {
                let art = m.thumbnail().and_then(|b| art::process(&b));
                println!(
                    "album art  : {}",
                    art.map(|a| format!("ok, accent {}", a.color))
                        .unwrap_or("none".into())
                );
            }
        }
        None => println!("media      : session manager unavailable"),
    }
    println!("spotify win: {:?}", spotify::now_playing(&mut cache));
}

/// Claude Code hook. Returns instantly: the HTTP call happens in a detached
/// child so Claude is never slowed down, even if the pet is offline.
fn claude_hook(cfg: Config, state: String, project: Option<String>) {
    if std::env::var_os(CHILD_ENV).is_some() {
        let project = project.unwrap_or_default();
        // Prefer the running companion (plays laptop sounds); fall back to the pet directly.
        let local = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(600))
            .build();
        let via_app = local
            .post(&format!("http://127.0.0.1:{}/api/claude", server::PORT))
            .send_json(json!({ "state": state, "project": project }))
            .is_ok();
        if !via_app {
            let dev = Device::with_timeout(&cfg.host, Duration::from_millis(2500));
            dev.send_claude(&state, &project);
        }
        return;
    }

    // Hook input arrives as JSON on stdin; take the project folder name from "cwd".
    let mut cwd = None;
    if !std::io::stdin().is_terminal() {
        let mut buf = String::new();
        let _ = std::io::stdin().take(1 << 20).read_to_string(&mut buf);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&buf) {
            cwd = v["cwd"].as_str().map(str::to_string);
        }
    }
    let project = project.or_else(|| {
        let dir = cwd
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::current_dir().ok())?;
        dir.file_name().map(|n| n.to_string_lossy().into_owned())
    });

    if let Ok(exe) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new(exe);
        if !cfg.host.trim().is_empty() {
            cmd.args(["--host", &cfg.host]);
        }
        cmd.args(["--claude", &state]);
        if let Some(p) = &project {
            cmd.args(["--project", p]);
        }
        let _ = cmd
            .env(CHILD_ENV, "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Now-playing info merged from the media session (preferred) or the window title.
struct NowPlaying {
    music: spotify::Music,
    track: Option<media::Track>,
}

fn now_playing(media: Option<&media::Media>, cache: &mut ExeCache) -> NowPlaying {
    if let Some(t) = media.and_then(|m| m.track()) {
        let music = spotify::Music {
            playing: t.playing,
            track: t.title.clone(),
            artist: t.artist.clone(),
        };
        return NowPlaying {
            music,
            track: Some(t),
        };
    }
    NowPlaying {
        music: spotify::now_playing(cache),
        track: None,
    }
}

fn run(cfg: Config) {
    if !win::single_instance("Local\\NyxieDesktopPet") {
        log("another instance is already running; exiting");
        return;
    }
    if cfg.host.trim().is_empty() {
        log(&format!(
            "nyxie started (standalone desktop pet, name {})",
            cfg.name
        ));
    } else {
        log(&format!(
            "nyxie started (desk display at {}, name {})",
            cfg.host, cfg.name
        ));
    }

    let shared: server::SharedRef = std::sync::Arc::new(std::sync::Mutex::new(server::Shared {
        store: store::Store::load(),
        live: server::Live::default(),
    }));
    let (tx, rx) = std::sync::mpsc::channel::<server::AppEvent>();
    ai::spawn_inbox_watcher(shared.clone(), tx.clone());
    notifications::spawn(shared.clone(), tx.clone());
    voice::spawn(shared.clone(), tx.clone());
    server::start(shared.clone(), tx.clone(), cfg.host.clone());
    log("background services started");

    let mic_enabled = shared
        .lock()
        .map(|state| state.store.prefs.voice_enabled)
        .unwrap_or(false);
    let pet = cfg.overlay.then(|| overlay::start(shared.clone(), mic_enabled));
    log("overlay startup requested");
    let mut overlay_said: Option<Instant> = None;

    let media = media::Media::new();
    if media.is_none() {
        log("media session unavailable; falling back to Spotify window title");
    }
    let mut lyr = lyrics::Lyrics::new();
    let mut cache = ExeCache::new();
    let mut device = Device::new(&cfg.host);
    let start = Instant::now();
    let mut tracker = Tracker::new(start);
    let mut hype = Hype::new(cfg.name.clone(), start);
    {
        // Set Nyxie's name before the first tick so the startup greeting is personalized.
        let p = &shared.lock().unwrap().store.prefs;
        hype.set_name(&p.name);
    }
    let mut last_tick = start;
    let mut unlogged_secs = 0.0_f32;
    let mut last_save = start;
    let mut last_checks: Option<Instant> = None;
    let mut pomo_focus_min: u64 = 25;
    let mut focus_warned: Option<Instant> = None;

    let mut np = NowPlaying {
        music: spotify::Music::default(),
        track: None,
    };
    let mut last_music_poll: Option<Instant> = None;
    let mut last_payload = String::new();
    let mut last_send: Option<Instant> = None;
    let mut last_ok = true;
    let mut last_pos_sent: Option<(u64, Instant)> = None;
    let mut pending_say: Option<(Say, Instant)> = None;
    let mut notification_read_at = None;
    let mut spoken: Option<String> = None; // last line that triggered a cat sound
    let mut notification_sources = Vec::<(String, bool)>::new();
    let mut queued_event = None;

    let mut art_key = String::new(); // track whose art the pet has
    let mut art_color: Option<String> = None;
    let mut art_tries = 0u32;
    let mut last_settings_poll: Option<Instant> = None;
    let mut was_online = false;
    let mut startup_trace = true;

    loop {
        if startup_trace {
            log("startup trace: main loop entered");
        }
        let now = Instant::now();
        let idle = Duration::from_millis(win::idle_ms());
        let foreground = win::foreground(&mut cache);
        let last_foreground = cache.last_other();
        let seen = classify(foreground, idle);
        let transition = tracker.update(seen.clone(), now, idle);
        if startup_trace {
            log("startup trace: activity classified");
        }

        let music_every = if np.music.playing {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(2)
        };
        if last_music_poll.is_none_or(|t| now.duration_since(t) >= music_every) {
            np = now_playing(media.as_ref(), &mut cache);
            last_music_poll = Some(now);
        }
        if startup_trace {
            log("startup trace: media state ready");
        }

        // Pull hype level / name from the pet's web app every 30 s.
        if device.is_online()
            && last_settings_poll.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30))
        {
            last_settings_poll = Some(now);
            if let Some((level, pomo)) = device.settings() {
                hype.set_level(level, "");
                pomo_focus_min = pomo;
            }
        }

        let committed = tracker.current().clone();
        let minutes = tracker.minutes(now);
        let (hour, day) = win::local_hour_and_day();
        // Idle bubbles stay out of focus mode and anything already on screen.
        let may_chat = shared.lock().unwrap().live.focus_until <= server::unix_now()
            && pet.as_ref().is_none_or(|p| !p.busy());

        if let Some(mut s) = hype.tick(
            now,
            &committed,
            minutes,
            transition.as_ref(),
            &np.music,
            hour,
            day,
            may_chat,
        ) {
            s.text = nyxie::vary_opener(&s.text);
            log(&format!("say [{}]: {}", s.mood, s.text));
            pending_say = Some((s, now));
        }
        if startup_trace {
            log("startup trace: companion state ready");
        }
        // ---- everyday app: prefs, stats, app events, reminders, habits, focus ----
        let lt = win::local_now();
        let today = lt.date();
        let (prefs, plan) = {
            let mut sh = shared.lock().unwrap();
            let dt = now.duration_since(last_tick).as_secs_f32().min(5.0);
            if committed.category != activity::Category::Away {
                let secs = whole_seconds(&mut unlogged_secs, dt);
                let d = sh.store.day(&today);
                *d.per_cat
                    .entry(committed.category.as_str().to_string())
                    .or_insert(0) += secs;
                if committed.category == activity::Category::Code {
                    d.code_by_hour[lt.hour as usize] += secs;
                }
            }
            sh.live.label = seen.label.clone();
            sh.live.category = seen.category.as_str().to_string();
            sh.live.minutes = if seen.category == committed.category {
                minutes
            } else {
                0
            };
            sh.live.playing = np.music.playing;
            sh.live.track = np.music.track.clone();
            sh.live.artist = np.music.artist.clone();
            sh.live.pet_online = device.is_online();
            sh.live.last_foreground = last_foreground.clone();
            if now.duration_since(last_save) >= Duration::from_secs(60) {
                sh.store.prune();
                sh.store.save();
                last_save = now;
            }
            (sh.store.prefs.clone(), planner::plan(&sh.store, &lt))
        };
        last_tick = now;
        hype.set_name(&prefs.name);
        if let Some(n) = overlay::take_dialogue_pick() {
            if let Err(e) = ai::say_dialogue(&shared, &tx, (n > 0).then_some(n)) {
                crate::log(&format!("dialogue: {e}"));
            }
        }

        while let Some(ev) = queued_event.take().or_else(|| rx.try_recv().ok()) {
            match ev {
                server::AppEvent::TaskDone(title) => {
                    pending_say = Some((hype.task_done(now, &title), now));
                    if let Some(p) = &pet {
                        p.react(crate::pet_motion::Reaction::Celebrate);
                    }
                    gesture(&device, "laugh");
                }
                event @ (server::AppEvent::Say(_) | server::AppEvent::ReadNotification(_)) => {
                    let text = match event {
                        server::AppEvent::ReadNotification(text) => { notification_read_at = Some(now); text }
                        server::AppEvent::Say(text) => { notification_read_at = None; text }
                        _ => unreachable!(),
                    };
                    let say_ms = (2500u32
                        .saturating_add(text.chars().count().min(1000) as u32 * 55))
                    .clamp(5000, 60_000);
                    let mood = sound::reply_mood(&text);
                    pending_say = Some((
                        Say {
                            text,
                            mood,
                            ms: say_ms,
                            sound: Some(sound::for_mood(mood)),
                        },
                        now,
                    ))
                }
                server::AppEvent::PetReaction(reaction) => {
                    if let Some(p) = &pet {
                        p.react(reaction);
                    }
                    if prefs.sounds {
                        sound::play(reaction.sound());
                    }
                }
                server::AppEvent::PetScene(scene) => {
                    if let Some(p) = &pet {
                        p.perform(scene);
                    }
                }
                server::AppEvent::NotchStyle(style) => {
                    if let Some(p) = &pet {
                        p.set_style(style);
                    }
                }
                server::AppEvent::PetLook(update) => {
                    if let Some(p) = &pet { p.update_look(update); }
                }
                server::AppEvent::FocusStarted(m) => {
                    let text = format!("Focus mode: {m} min. Distractions blocked. Let's go!");
                    pending_say = Some((
                        Say {
                            text,
                            mood: "focus",
                            ms: 5000,
                            sound: Some(sound::Sound::Meow),
                        },
                        now,
                    ));
                }
                server::AppEvent::NotificationCaptured { source, prompted } => {
                    notification_sources.push((source, prompted));
                    if let Some(p) = &pet {
                        p.react(crate::pet_motion::Reaction::Startle);
                    }
                }
                server::AppEvent::Claude { state, project } => {
                    if let Some(p) = &pet {
                        p.set_claude(&state, &project);
                    }
                    device.send_claude(&state, &project);
                    if prefs.sounds {
                        match state.as_str() {
                            "waiting" => sound::play(sound::Sound::Meow),
                            "done" => sound::play(sound::Sound::Purr),
                            _ => {}
                        }
                    }
                }
            }
        }
        if !notification_sources.is_empty() {
            let count = notification_sources.len();
            let listening_for_reply = notification_sources.iter().any(|(_, prompted)| *prompted);
            let sources: Vec<String> = notification_sources
                .iter()
                .map(|(source, _)| source.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(3)
                .map(|name| name.chars().take(32).collect())
                .collect();
            let names = sources.join(", ");
            let text = if count == 1 && listening_for_reply {
                format!("New notification from {names}. I'm listening: say ‘read it’, ‘open it’, or ‘no’, nyah :3")
            } else if count == 1 {
                format!("I saved a notification from {names}. Say ‘Nyxie, read my last notification’ any time, nyah :3")
            } else if listening_for_reply {
                format!("I saved {count} notifications, including {names}. I'm listening for ‘read it’, ‘open it’, or ‘no’ for the newest, nyah :3")
            } else {
                format!("I saved {count} notifications, including {names}. Say ‘Nyxie, read my last notification’ any time, nyah :3")
            };
            pending_say = Some((
                Say {
                    text,
                    mood: "surprised",
                    ms: if listening_for_reply { 60_000 } else { 9_000 },
                    sound: Some(sound::Sound::Mrrp),
                },
                now,
            ));
            notification_sources.clear();
        }

        if last_checks.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(10)) {
            last_checks = Some(now);
            let nowm = lt.minutes_of_day();
            let unix = server::unix_now() as i64;
            let in_day = match (
                store::parse_hm(&prefs.day_start),
                store::parse_hm(&prefs.day_end),
            ) {
                (Some(a), Some(b)) => nowm >= a && nowm <= b,
                _ => true,
            };
            let mut sh = shared.lock().unwrap();
            let mut fired: Option<String> = None;
            for r in sh.store.reminders.iter_mut().filter(|r| r.enabled) {
                let at = r.time.as_deref().and_then(store::parse_hm);
                let fired_recently = r.last_fired > 0 && unix - r.last_fired < 20 * 3600;
                let due = match r.kind.as_str() {
                    "every" => in_day && unix - r.last_fired >= r.every_min as i64 * 60,
                    "daily" => at.is_some_and(|t| nowm >= t && nowm < t + 30) && !fired_recently,
                    "once" => once_due(r.date.as_deref(), at, &today, nowm),
                    _ => false,
                };
                if due && fired.is_none() {
                    r.last_fired = unix;
                    if r.kind == "once" {
                        r.enabled = false;
                    }
                    fired = Some(commands::reminder_line(&r.text));
                }
            }
            if fired.is_none() {
                for h in sh.store.habits.iter_mut() {
                    let at = h.time.as_deref().and_then(store::parse_hm);
                    if at.is_some_and(|t| nowm >= t)
                        && !h.done_on(&today)
                        && h.nudged_on.as_deref() != Some(today.as_str())
                    {
                        h.nudged_on = Some(today.clone());
                        let streak = h.streak(&today);
                        fired = Some(if streak > 0 {
                            format!("{}? Keep your {}-day streak!", h.name, streak)
                        } else {
                            format!("Habit time: {}", h.name)
                        });
                        break;
                    }
                }
            }
            if let Some(text) = fired {
                sh.store.save();
                log(&format!("reminder: {text}"));
                sh.live.spoken_reminder = Some(text.clone());
                pending_say = Some((
                    Say {
                        text,
                        mood: "surprised",
                        ms: 9000,
                        sound: Some(sound::Sound::Meow),
                    },
                    now,
                ));
            }
        }

        // Focus mode: warn, then minimise distracting windows.
        let focus_on = shared.lock().unwrap().live.focus_until > server::unix_now();
        if focus_on {
            // Only what's on the user's block list (YouTube is fine: lectures).
            let label = seen.label.to_lowercase();
            let distracting = prefs
                .focus_block
                .iter()
                .any(|b| !b.is_empty() && label.contains(b.as_str()));
            if distracting {
                match focus_warned {
                    None => {
                        focus_warned = Some(now);
                        gesture(&device, "shake");
                        let text = format!("Focus mode! Not now, {}.", seen.label);
                        pending_say = Some((
                            Say {
                                text,
                                mood: "angry",
                                ms: 4000,
                                sound: Some(sound::Sound::Hiss),
                            },
                            now,
                        ));
                    }
                    Some(t)
                        if prefs.auto_minimize
                            && now.duration_since(t) >= Duration::from_secs(4) =>
                    {
                        win::minimize_foreground();
                        focus_warned = None;
                    }
                    _ => {}
                }
            } else {
                focus_warned = None;
            }
        }

        if pending_say
            .as_ref()
            .is_some_and(|(_, t)| now.duration_since(*t) > Duration::from_secs(15))
        {
            pending_say = None;
        }

        let (disp, disp_min) = if seen.category == committed.category {
            (committed.clone(), minutes)
        } else {
            (seen.clone(), 0)
        };

        // Album art: push once per track (retry a few times; Spotify sets it late).
        let track_key = np.track.as_ref().map(|t| t.key()).unwrap_or_default();
        if device.is_online() && !was_online {
            art_key.clear(); // pet may have rebooted
        }
        was_online = device.is_online();
        if let (Some(m), Some(_)) = (media.as_ref(), np.track.as_ref()) {
            if track_key != art_key && device.is_online() {
                if art_tries == 0 || art_tries.is_multiple_of(4) {
                    if let Some(a) = m.thumbnail().and_then(|b| art::process(&b)) {
                        if device.send_art(&a.raw) {
                            art_key = track_key.clone();
                            art_color = Some(a.color);
                            art_tries = 0;
                        }
                    }
                }
                art_tries += 1;
                if art_tries > 40 {
                    art_key = track_key.clone(); // give up on this track
                    art_color = None;
                    art_tries = 0;
                }
            }
        }

        // Synced lyrics.
        let (pos_ms, dur_ms) = np
            .track
            .as_ref()
            .map(|t| (t.position_ms, t.duration_ms))
            .unwrap_or((0, 0));
        let (lyric_cur, lyric_next, line_ms) = match np.track.as_ref() {
            Some(t) if t.playing => {
                let req = lyrics::Request {
                    key: t.key(),
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    duration_s: t.duration_ms / 1000,
                };
                lyr.get(req)
                    .map(|lines| lyrics::at(lines, pos_ms))
                    .unwrap_or_default()
            }
            _ => Default::default(),
        };

        if let Some(p) = &pet {
            p.pet_preferences(prefs.sounds, prefs.playful_idle);
            p.set_mood(Hype::mood_for(&disp, disp_min));
            p.set_music(
                np.music.playing,
                &np.music.track,
                &np.music.artist,
                &lyric_cur,
                line_ms as u32,
            );
            if let Some((s, t)) = &pending_say {
                if overlay_said != Some(*t) {
                    overlay_said = Some(*t);
                    let read_notification = notification_read_at.take() == Some(*t);
                    if read_notification {
                        p.say(&s.text, s.mood, s.ms, true);
                    } else {
                        p.say(&hindi::for_voice(&s.text), s.mood, s.ms, false);
                    }
                }
            }
        }
        if startup_trace {
            log("startup trace: overlay state sent");
        }

        let mut payload = json!({
            "name": prefs.name,
            "activity": { "label": disp.label, "category": disp.category.as_str(), "minutes": disp_min },
            "music": {
                "playing": np.music.playing,
                "track": np.music.track,
                "artist": np.music.artist,
                "duration_ms": dur_ms,
                "color": art_color.clone().unwrap_or_default(),
            },
            "lyrics": { "cur": lyric_cur, "next": lyric_next, "line_ms": line_ms },
            "task": {
                "title": plan.now.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
                "est_min": plan.now.as_ref().map(|t| t.est_min).unwrap_or(0),
                "left": plan.today.len() + usize::from(plan.now.is_some()),
            },
            "mood": Hype::mood_for(&disp, disp_min),
            // Nyxie's fixed mascot rig on the optional desk display.
            "persona": "nyxie",
            "face": "character",
            "talk": pending_say.is_some(),
        });
        if startup_trace {
            log("startup trace: device payload built");
        }
        // Position isn't part of the change key (it changes constantly).
        let key = payload.to_string();
        payload["music"]["position_ms"] = json!(pos_ms);

        // Resync when the user seeks (position jumps vs. what the pet extrapolates).
        let drift = last_pos_sent.is_some_and(|(p, t)| {
            let expected = p + if np.music.playing {
                now.duration_since(t).as_millis() as u64
            } else {
                0
            };
            expected.abs_diff(pos_ms) > 2000
        });

        if let Some((s, _)) = &pending_say {
            if spoken.as_deref() != Some(s.text.as_str()) {
                if let Some(cry) = s.sound.filter(|_| prefs.sounds) {
                    sound::play(cry);
                }
                spoken = Some(s.text.clone());
            }
        }
        if startup_trace {
            log("startup trace: expression sound handled");
        }

        let since_send = last_send.map_or(Duration::MAX, |t| now.duration_since(t));
        let changed = key != last_payload || pending_say.is_some() || drift;
        let backoff = if last_ok {
            Duration::ZERO
        } else {
            Duration::from_secs(5)
        };
        if (changed && since_send >= backoff) || since_send >= Duration::from_secs(5) {
            if let Some((s, _)) = &pending_say {
                // Robot font is ASCII-only: Hindi lines are transliterated.
                payload["say"] =
                    json!({ "text": hindi::for_robot(&s.text), "mood": s.mood, "ms": s.ms });
            }
            let events = device.send_state(&payload);
            last_ok = events.is_some();
            last_send = Some(now);
            if startup_trace {
                log("startup trace: device state sent");
            }
            for ev in events.iter().flatten() {
                let mut sh = shared.lock().unwrap();
                match ev.as_str() {
                    "pomo_start" | "pomo_focus" => {
                        sh.live.focus_until = server::unix_now() + pomo_focus_min * 60;
                        if prefs.sounds {
                            sound::play(sound::Sound::Meow);
                        }
                    }
                    "timer_done" => {
                        if prefs.sounds {
                            sound::play(sound::Sound::Meow);
                        }
                    }
                    "pomo_break" => {
                        sh.live.focus_until = 0;
                        if prefs.sounds {
                            sound::play(sound::Sound::Purr);
                        }
                    }
                    _ => {}
                }
            }
            if last_ok {
                last_payload = key;
                last_pos_sent = Some((pos_ms, now));
                pending_say = None;
            }
        }

        let tick = if np.music.playing { 250 } else { 1000 };
        if startup_trace {
            log("startup trace: first tick completed");
            startup_trace = false;
        }
        queued_event = rx.recv_timeout(Duration::from_millis(tick)).ok();
    }
}

/// Ticks can be 250 ms, so keep the fraction instead of rounding each one away.
fn whole_seconds(carry: &mut f32, dt: f32) -> u32 {
    *carry += dt;
    let secs = *carry as u32;
    *carry -= secs as f32;
    secs
}

/// A one-off missed while the laptop was off still fires on the next run.
fn once_due(date: Option<&str>, at: Option<u32>, today: &str, nowm: u32) -> bool {
    matches!((date, at), (Some(d), Some(t)) if d < today || (d == today && nowm >= t))
}

#[cfg(test)]
#[test]
fn short_ticks_add_up_and_missed_reminders_fire() {
    let mut carry = 0.0;
    assert_eq!((0..8).map(|_| whole_seconds(&mut carry, 0.25)).sum::<u32>(), 2);
    assert!(once_due(Some("2026-12-07"), Some(600), "2026-12-08", 0));
    assert!(!once_due(Some("2026-12-08"), Some(600), "2026-12-08", 599));
    assert!(!once_due(Some("2026-12-09"), Some(0), "2026-12-08", 600));
}

/// Plays a face gesture on the robot (nod, shake, wink, laugh, dizzy, shy, pop, eyeroll...).
fn gesture(device: &device::Device, name: &str) {
    if device.is_online() {
        let _ = device.post("/api/anim", &json!({ "name": name }));
    }
}

fn main() {
    // Child used by document search: a parser panic ends this process only.
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == "--extract-text" {
        if let Ok(text) = pdf_extract::extract_text(&args[2]) {
            let _ = std::io::stdout().write_all(text.as_bytes());
        }
        return;
    }
    std::panic::set_hook(Box::new(|panic| {
        log(&format!("panic: {panic}"));
    }));
    let cmd = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            attach_console();
            eprintln!("error: {e}\nrun with --help for usage");
            std::process::exit(2);
        }
    };
    match cmd {
        Cmd::Run(cfg) => run(cfg),
        Cmd::App => appwin::run(),
        Cmd::Claude(cfg, state, project) => claude_hook(cfg, state, project),
        Cmd::Once => {
            attach_console();
            print_once();
        }
        Cmd::PreviewMotion(dir) => {
            attach_console();
            if let Err(error) = overlay::preview_motion(std::path::Path::new(&dir)) {
                eprintln!("could not render Nyxie's motion: {error}");
                std::process::exit(1);
            }
        }
        Cmd::TestToast => {
            attach_console();
            match notifications::send_test_toast() {
                Ok(()) => println!("Nyxie test toast sent; check the pet bubble and inbox."),
                Err(e) => eprintln!("could not send Nyxie's test toast: {e}"),
            }
        }
        Cmd::Install(cfg) => {
            attach_console();
            match install(&cfg) {
                Ok(()) => println!("autostart installed ({RUN_VALUE})"),
                Err(e) => eprintln!("install failed: {e}"),
            }
        }
        Cmd::Uninstall => {
            attach_console();
            match uninstall() {
                Ok(()) => println!("autostart removed"),
                Err(e) => eprintln!("uninstall failed: {e}"),
            }
        }
        Cmd::Help => {
            attach_console();
            println!(
                "nyxie [--host IP] [--name NAME] | --once | --preview-motion DIR | --test-toast | --claude STATE | --install | --uninstall\n\
                 optional desk display is disabled by default; set --host IP or DESKPET_HOST to enable it; default name {DEFAULT_NAME}"
            );
        }
    }
    log("main command returned");
}
