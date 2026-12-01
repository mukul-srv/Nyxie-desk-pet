//! Local speech: whisper.cpp for speech-to-text, Piper for a natural voice.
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
    json!({ "stt": stt, "tts": tts, "voice": VOICE.trim_end_matches(".onnx") })
}

fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(NO_WINDOW)
}

/// 16 kHz mono WAV bytes -> text.
pub fn transcribe(wav: &[u8]) -> Result<String, String> {
    let exe = whisper_exe().ok_or("speech-to-text not installed")?;
    let model = ai_dir().join("whisper").join(STT_MODEL);
    let tmp = std::env::temp_dir().join(format!("bell-stt-{}.wav", std::process::id()));
    std::fs::write(&tmp, wav).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(4).to_string();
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

static SPEAKING: Mutex<()> = Mutex::new(());

/// Speaks `text` with Piper in the background (lines queue up, never overlap).
/// Silently does nothing if Piper isn't installed: no robotic fallback.
pub fn speak(text: &str) {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .filter(|c| c.is_alphanumeric() || " .,!?'-:;%".contains(*c))
        .collect();
    if text.trim().is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let (Some(exe), voice) = (piper_exe(), ai_dir().join("voices").join(VOICE)) else { return };
        if !voice.exists() {
            return;
        }
        let _g = SPEAKING.lock();
        let wav = std::env::temp_dir().join(format!("bell-say-{}.wav", std::process::id()));
        let child = hidden(Command::new(&exe).arg("--model").arg(&voice).arg("--output_file").arg(&wav).args([
            "--length_scale", "0.95", "--sentence_silence", "0.15",
        ]))
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
        let Ok(mut child) = child else { return };
        if let Some(mut si) = child.stdin.take() {
            use std::io::Write;
            let _ = si.write_all(text.as_bytes());
        }
        if child.wait().is_ok_and(|s| s.success()) {
            crate::sound::play_wav_sync(&wav);
        }
        let _ = std::fs::remove_file(&wav);
    });
}
