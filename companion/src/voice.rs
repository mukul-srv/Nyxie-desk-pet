//! Local speech: whisper.cpp for speech-to-text; Kokoro / Piper / trained RVC voices out.
//! Binaries + models live in %APPDATA%\deskpet\ai\ (see RUNNING.md).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use serde_json::{json, Value};

const NO_WINDOW: u32 = 0x0800_0000;
const VOICE: &str = "en_US-lessac-medium.onnx";
const STT_MODEL: &str = "ggml-small.en.bin";

fn ai_dir() -> PathBuf {
    crate::store::path().with_file_name("ai")
}

/// First file called `name` under `dir` (zips nest binaries in subfolders).
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut sub = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sub.push(p);
        } else if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(p);
        }
    }
    sub.into_iter().find_map(|d| find(&d, name))
}

/// GPU build (ai\whisper-cuda) when it's there and works, else the CPU build.
fn whisper_exe() -> Option<PathBuf> {
    static GPU_OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let gpu = find(&ai_dir().join("whisper-cuda"), "whisper-cli.exe");
    if let Some(g) = &gpu {
        let ok = *GPU_OK.get_or_init(|| hidden(&mut Command::new(g)).arg("--help").output().is_ok_and(|o| o.status.success()));
        if ok {
            return gpu;
        }
    }
    let d = ai_dir().join("whisper");
    find(&d, "whisper-cli.exe").or_else(|| find(&d, "main.exe"))
}
fn piper_exe() -> Option<PathBuf> {
    find(&ai_dir().join("piper"), "piper.exe")
}

pub fn status() -> Value {
    let stt = whisper_exe().is_some() && ai_dir().join("whisper").join(STT_MODEL).exists();
    let tts = piper_exe().is_some() && ai_dir().join("voices").join(VOICE).exists();
    let kokoro = std::net::TcpStream::connect(("127.0.0.1", 8179)).is_ok();
    let (v, st) = CFG.lock().map(|c| c.clone()).unwrap_or_default();
    let rvc = rvc_selected().is_some() && rvc_up();
    json!({ "stt": stt, "tts": tts || kokoro || rvc, "engine": if rvc { "rvc" } else if kokoro { "kokoro" } else { "piper" },
            "rvc_voices": rvc_voices().into_iter().map(|(id, label)| json!({ "id": format!("rvc:{id}"), "label": label })).collect::<Vec<_>>(),
            "voice": if kokoro { v } else { VOICE.trim_end_matches(".onnx").to_string() }, "style": st, "muted": muted() })
}

/// Every helper (Kokoro, RVC, whisper, piper) runs hidden, at BELOW-NORMAL priority with a
/// 4-thread cap: at full speed they starved the audio engine (static over Spotify).
fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
    for k in ["BELL_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS", "OPENBLAS_NUM_THREADS"] {
        cmd.env(k, HELPER_THREADS);
    }
    cmd.creation_flags(NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
}
const HELPER_THREADS: &str = "4";

const STT_PORT: u16 = 8178;

/// Keeps whisper-server running (model stays loaded) so each question is
/// ~0.5 s instead of reloading the model every time.
pub fn start_server() {
    std::thread::spawn(|| loop {
        // Already running (e.g. left over from a previous Bell)? Reuse it.
        if std::net::TcpStream::connect(("127.0.0.1", STT_PORT)).is_ok() {
            std::thread::sleep(std::time::Duration::from_secs(30));
            continue;
        }
        let Some(exe) = whisper_exe() else {
            std::thread::sleep(std::time::Duration::from_secs(60));
            continue;
        };
        let server = exe.with_file_name("whisper-server.exe");
        let model = ai_dir().join("whisper").join(STT_MODEL);
        if !server.exists() || !model.exists() {
            return;
        }
        let threads = HELPER_THREADS.to_string();
        let child = hidden(&mut Command::new(&server))
            .arg("-m")
            .arg(&model)
            .args(["--host", "127.0.0.1", "--port", &STT_PORT.to_string(), "-t", &threads, "-l", "en", "-nt", "-ac", "768"])
            .current_dir(server.parent().unwrap_or(Path::new(".")))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut c) => {
                crate::log("whisper-server up");
                let _ = c.wait(); // restart if it dies
            }
            Err(e) => {
                crate::log(&format!("whisper-server failed: {e}"));
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

fn transcribe_server(wav: &[u8]) -> Option<String> {
    const B: &str = "----bellboundary7f3a";
    let mut body = Vec::with_capacity(wav.len() + 512);
    body.extend_from_slice(
        format!("--{B}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(
        format!("\r\n--{B}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n--{B}--\r\n").as_bytes(),
    );
    let v: Value = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .post(&format!("http://127.0.0.1:{STT_PORT}/inference"))
        .set("Content-Type", &format!("multipart/form-data; boundary={B}"))
        .send_bytes(&body)
        .ok()?
        .into_json()
        .ok()?;
    let t = v["text"].as_str()?.replace(['\n', '\r'], " ");
    Some(t.split_whitespace().filter(|w| !w.starts_with('[')).collect::<Vec<_>>().join(" "))
}

/// 16 kHz mono WAV bytes -> text.
pub fn transcribe(wav: &[u8]) -> Result<String, String> {
    if let Some(t) = transcribe_server(wav) {
        return Ok(t);
    }
    let exe = whisper_exe().ok_or("speech-to-text not installed")?;
    let model = ai_dir().join("whisper").join(STT_MODEL);
    let tmp = std::env::temp_dir().join(format!("bell-stt-{}.wav", std::process::id()));
    std::fs::write(&tmp, wav).map_err(|e| e.to_string())?;
    let threads = HELPER_THREADS.to_string();
    let out = hidden(Command::new(exe).args(["-m"]).arg(&model).arg("-f").arg(&tmp).args([
        "-nt", "-np", "-l", "en", "-t", &threads, "-bs", "1", "-ac", "768", "--prompt",
        "Bell, Spotify, pomodoro, stopwatch, timer, task, remind me.",
    ]))
    .output()
    .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&tmp);
    let text = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('[') && !l.starts_with('('))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(text.trim().to_string())
}

// ---------------------------------------------------------------- voice out

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static SPEAK_LOCK: Mutex<()> = Mutex::new(());
static SPEAKING: AtomicBool = AtomicBool::new(false);
static MUTED: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0); // bumped by stop(): queued lines drop out
static SPOKE_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static CFG: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
const TTS_PORT: u16 = 8179;
const TTS_SCRIPT: &str = include_str!("../tts/tts_server.py");

/// Voice id + style from prefs (main loop keeps this in sync).
pub fn configure(voice: &str, style: &str) {
    if let Ok(mut c) = CFG.lock() {
        if c.0 != voice || c.1 != style {
            *c = (voice.to_string(), style.to_string());
        }
    }
}

pub fn is_speaking() -> bool {
    SPEAKING.load(Ordering::Relaxed)
}
/// Bell talked within the last `ms` (mic hears its own echo).
pub fn spoke_within(ms: u64) -> bool {
    is_speaking() || SPOKE_AT.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed().as_millis() < ms as u128)
}
pub fn muted() -> bool {
    MUTED.load(Ordering::Relaxed)
}
pub fn set_muted(m: bool) {
    MUTED.store(m, Ordering::Relaxed);
    if m {
        stop();
    }
}

/// Cuts Bell off mid-sentence and drops anything queued.
pub fn stop() {
    GEN.fetch_add(1, Ordering::Relaxed);
    unsafe {
        windows_sys::Win32::Media::Audio::PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
    }
}

fn venv_python() -> PathBuf {
    ai_dir().join("tts-venv").join("Scripts").join("pythonw.exe")
}

/// Keeps the Kokoro voice server running (if the venv + model are installed).
pub fn start_tts_server() {
    std::thread::spawn(|| loop {
        if std::net::TcpStream::connect(("127.0.0.1", TTS_PORT)).is_ok() {
            std::thread::sleep(std::time::Duration::from_secs(30));
            continue;
        }
        let py = venv_python();
        let has_model = ["kokoro-v1.0.onnx", "kokoro-v1.0.fp16.onnx", "kokoro-v1.0.int8.onnx"]
            .iter()
            .any(|m| ai_dir().join("kokoro").join(m).exists());
        if !py.exists() || !has_model {
            std::thread::sleep(std::time::Duration::from_secs(60));
            continue;
        }
        let script = ai_dir().join("tts_server.py");
        let _ = std::fs::write(&script, TTS_SCRIPT);
        match hidden(&mut Command::new(&py)).arg(&script).arg(TTS_PORT.to_string()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(mut c) => {
                crate::log("voice server up");
                let _ = c.wait();
            }
            Err(e) => crate::log(&format!("voice server failed: {e}")),
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

fn kokoro_wav(text: &str) -> Option<Vec<u8>> {
    let (voice, style) = CFG.lock().ok()?.clone();
    // Hindi text (Modi persona) can't go through an English voice: use Kokoro's Hindi voice.
    let hindi = text.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c));
    let voice = if hindi {
        "hm_omega".to_string()
    } else if voice.is_empty() || voice.starts_with("rvc:") {
        "am_onyx".to_string()
    } else {
        voice
    };
    let style = if hindi { "natural".to_string() } else if style.is_empty() { "commanding".to_string() } else { style };
    let resp = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(40))
        .build()
        .post(&format!("http://127.0.0.1:{TTS_PORT}/tts"))
        .send_json(json!({ "text": text, "voice": voice, "style": style }))
        .ok()?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).ok()?;
    (buf.len() > 44).then_some(buf)
}

// ---------------------------------------------------------------- trained (RVC) voices
//
// voice-rvc/ (repo root) runs base TTS -> RVC voice conversion -> sound design on the
// GPU. Each folder in voice-rvc/voices/ is a voice; picking "rvc:<folder>" in the menu
// starts the server (voice-rvc/.venv) and routes speech through it.

const RVC_PORT: u16 = 8180;
static PRERENDER: Mutex<Vec<String>> = Mutex::new(Vec::new());
static PRERENDER_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Fixed lines (Prime quotes, speeches...) the voice server renders ahead of time,
/// so they play with no delay. Chunked exactly the way `speak` chunks them.
/// Cheap to call every tick: only a changed set (persona or name switch) is re-sent.
pub fn set_prerender(texts: Vec<String>) {
    if let Ok(mut p) = PRERENDER.lock() {
        if *p != texts {
            *p = texts;
            PRERENDER_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn send_prerender(voice: &str) {
    let chunks: Vec<String> = PRERENDER.lock().map(|p| p.iter().flat_map(|t| sentences(t)).collect()).unwrap_or_default();
    if chunks.is_empty() {
        return;
    }
    let n = chunks.len();
    let ok = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .post(&format!("http://127.0.0.1:{RVC_PORT}/prerender"))
        .send_json(json!({ "texts": chunks, "voice": voice }))
        .is_ok();
    crate::log(&format!("rvc prerender: {n} lines queued ({ok})"));
}

fn rvc_dir() -> PathBuf {
    if let Ok(d) = std::env::var("BELL_RVC_DIR") {
        return PathBuf::from(d);
    }
    let local = ai_dir().join("voice-rvc");
    if local.exists() {
        return local;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("voice-rvc")
}

/// (folder id, label) for each trained voice: folders in voice-rvc/voices/ with a .pth.
pub fn rvc_voices() -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(rvc_dir().join("voices")) else { return Vec::new() };
    let mut out: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let dir = e.path();
            let has_pth = std::fs::read_dir(&dir).ok()?.flatten().any(|f| f.path().extension().is_some_and(|x| x == "pth"));
            if !has_pth {
                return None;
            }
            let id = e.file_name().to_string_lossy().to_string();
            let label = std::fs::read_to_string(dir.join("voice.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|j| j["label"].as_str().map(String::from))
                .unwrap_or_else(|| id.clone());
            Some((id, label))
        })
        .collect();
    out.sort();
    out
}

/// Voice id from prefs: a Kokoro id ("am_onyx") or "rvc:<folder>".
pub fn current_voice() -> String {
    CFG.lock().map(|c| c.0.clone()).unwrap_or_default()
}

fn rvc_selected() -> Option<String> {
    current_voice().strip_prefix("rvc:").map(String::from)
}

fn rvc_up() -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], RVC_PORT));
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(250)).is_ok()
}

/// Keeps the RVC voice server running while a trained voice is selected. It only
/// starts when needed (it holds ~0.7 GB of GPU memory). Until it's warm (~30 s on
/// first start) Bell falls back to Kokoro.
pub fn start_rvc_server() {
    // Pre-render watcher: once the server answers, hand it the fixed lines (again
    // after any restart). Separate thread: the keeper below blocks on the child process.
    std::thread::spawn(|| {
        let mut warmed: Option<(String, u64)> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            match rvc_selected() {
                Some(v) if rvc_up() => {
                    let key = (v.clone(), PRERENDER_GEN.load(std::sync::atomic::Ordering::Relaxed));
                    if warmed.as_ref() != Some(&key) {
                        send_prerender(&v);
                        warmed = Some(key);
                    }
                }
                Some(_) => warmed = None,
                None => {}
            }
        }
    });
    std::thread::spawn(|| {
        loop {
        let Some(voice) = rvc_selected() else {
            std::thread::sleep(std::time::Duration::from_secs(3));
            continue;
        };
        if rvc_up() {
            std::thread::sleep(std::time::Duration::from_secs(15));
            continue;
        }
        let dir = rvc_dir();
        let py = dir.join(".venv").join("Scripts").join("python.exe");
        if !py.exists() || !dir.join("server.py").exists() {
            std::thread::sleep(std::time::Duration::from_secs(60));
            continue;
        }
        let log = std::fs::File::create(dir.join("server.log")).ok();
        let mut cmd = Command::new(&py);
        hidden(&mut cmd).arg("server.py").current_dir(&dir).env("VOICE", &voice).env("PYTHONWARNINGS", "ignore");
        match log.as_ref().and_then(|f| Some((f.try_clone().ok()?, f.try_clone().ok()?))) {
            Some((o, e)) => cmd.stdout(o).stderr(e),
            None => cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        };
        match cmd.spawn() {
            Ok(mut c) => {
                crate::log(&format!("rvc voice server starting ({voice})"));
                let _ = c.wait();
                crate::log("rvc voice server exited");
            }
            Err(e) => crate::log(&format!("rvc voice server failed: {e}")),
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
        }
    });
}

fn rvc_wav(text: &str, voice: &str) -> Option<Vec<u8>> {
    let resp = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .post(&format!("http://127.0.0.1:{RVC_PORT}/tts"))
        .send_json(json!({ "text": text, "voice": voice }))
        .ok()?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).ok()?;
    (buf.len() > 44).then_some(buf)
}

fn piper_wav(text: &str, out: &Path) -> bool {
    let (Some(exe), voice) = (piper_exe(), ai_dir().join("voices").join(VOICE)) else { return false };
    if !voice.exists() {
        return false;
    }
    let child = hidden(Command::new(&exe).arg("--model").arg(&voice).arg("--output_file").arg(out).args([
        "--length_scale", "0.95", "--sentence_silence", "0.15",
    ]))
    .current_dir(exe.parent().unwrap_or(Path::new(".")))
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn();
    let Ok(mut child) = child else { return false };
    if let Some(mut si) = child.stdin.take() {
        use std::io::Write;
        let _ = si.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Speaks `text` in the background (Kokoro, else Piper). Lines queue up and never
/// overlap; nothing happens while muted.
pub fn speak(text: &str) {
    speak_with(text, None);
}

/// Like `speak`, and calls `on_start` the moment the first audio starts playing
/// (or right away if nothing will play), so text can appear in sync with the voice.
pub fn speak_with(text: &str, on_start: Option<Box<dyn FnOnce() + Send>>) {
    // Fires when audio starts, or after 4 s at the latest, so text never waits on a slow render.
    let slot = std::sync::Arc::new(Mutex::new(on_start));
    let timer = slot.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        if let Some(f) = timer.lock().ok().and_then(|mut s| s.take()) {
            f();
        }
    });
    let fire = move || {
        if let Some(f) = slot.lock().ok().and_then(|mut s| s.take()) {
            f();
        }
    };
    if muted() {
        fire();
        return;
    }
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        // Devanagari block kept whole: virama/nukta aren't "alphanumeric" and dropping them garbles Hindi.
        .filter(|c| c.is_alphanumeric() || " .,!?'-:;%।".contains(*c) || ('\u{0900}'..='\u{097F}').contains(c))
        .collect();
    if text.trim().is_empty() {
        fire();
        return;
    }
    let gen = GEN.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        let _g = SPEAK_LOCK.lock();
        // Sentence by sentence: render the next one while the current one plays.
        let parts = sentences(&text);
        let (wtx, wrx) = std::sync::mpsc::sync_channel::<Option<PathBuf>>(1);
        std::thread::spawn(move || {
            for (i, part) in parts.iter().enumerate() {
                if GEN.load(Ordering::Relaxed) != gen || muted() {
                    break;
                }
                let wav = std::env::temp_dir().join(format!("bell-say-{}-{gen}-{i}.wav", std::process::id()));
                // Trained RVC voice if selected and its server is up; else Kokoro; else Piper.
                let bytes = rvc_selected().filter(|_| rvc_up()).and_then(|v| rvc_wav(part, &v)).or_else(|| kokoro_wav(part));
                let ok = match bytes {
                    Some(bytes) => std::fs::write(&wav, bytes).is_ok(),
                    None => piper_wav(part, &wav),
                };
                if wtx.send(ok.then_some(wav)).is_err() {
                    break;
                }
            }
        });
        for wav in wrx.into_iter().flatten() {
            if GEN.load(Ordering::Relaxed) == gen && !muted() {
                SPEAKING.store(true, Ordering::Relaxed);
                fire();
                crate::sound::play_wav_sync(&wav);
                SPEAKING.store(false, Ordering::Relaxed);
                if let Ok(mut t) = SPOKE_AT.lock() {
                    *t = Some(std::time::Instant::now());
                }
            }
            let _ = std::fs::remove_file(&wav);
        }
        fire(); // nothing played (muted mid-way, or every engine failed)
    });
}

/// Splits into sentences, merging tiny ones so the voice keeps its flow.
fn sentences(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '।') && cur.trim().len() > 1 {
            let piece = cur.trim().to_string();
            cur.clear();
            let merge_ok = out.len() > 1; // keep the first sentence alone so the voice starts sooner
            match out.last_mut() {
                Some(last) if last.len() < 40 && merge_ok => {
                    last.push(' ');
                    last.push_str(&piece);
                }
                _ => out.push(piece),
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}
