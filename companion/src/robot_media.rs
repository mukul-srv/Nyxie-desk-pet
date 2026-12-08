//! Images, GIFs and videos on the robot screen.
//!
//! Upload in the app -> saved in %APPDATA%\deskpet\media\<id>\ -> ffmpeg turns it into
//! 320x240 JPEG frames (8 fps for GIF/video, max 60 s) -> streamed to the robot's
//! /api/frame one by one, looping. The robot decodes each JPEG straight to the panel
//! (no frame buffer, the ESP32 has no room for one). A still image is sent once and stays.
//!
//!   GET    /api/media                  list + what's playing
//!   POST   /api/media/upload?name=x    raw file bytes -> import + play
//!   POST   /api/media/play {"id"}      POST /api/media/stop     DELETE /api/media/<id>
//!   POST   /api/media/rotate {"id"}    turn 90° clockwise (re-renders, replays if showing)
//!   POST   /api/media/invert {"id"}    toggle colour negative
//!   POST   /api/media/crop {"id","crop":[x,y,w,h] | null}   fractions of the rotated picture
//!   GET    /api/media/preview/<id>      rotated original (for the crop box)

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response};

const FPS: u32 = 8;
const MAX_SECS: u32 = 60;
const MAX_FRAME: u64 = 10_500; // video frames: small enough to stream at 8 fps over the robot's WiFi
const MAX_STILL: u64 = 40_000; // stills are sent once: robot keeps up to 48 KB (in its idle face sprite)
const MAX_UPLOAD: u64 = 200 * 1024 * 1024;

static GEN: AtomicU64 = AtomicU64::new(0);
static PLAYING: Mutex<Option<String>> = Mutex::new(None);

pub fn dir() -> PathBuf {
    crate::store::path().with_file_name("media")
}

fn frames(id: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir().join(id))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name().is_some_and(|n| {
                        n.to_string_lossy().starts_with("f")
                            && n.to_string_lossy().ends_with(".jpg")
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn list() -> Vec<Value> {
    let mut out: Vec<(u64, Value)> = Vec::new();
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let meta: Value = std::fs::read_to_string(e.path().join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        if meta.is_null() {
            continue;
        }
        out.push((meta["added"].as_u64().unwrap_or(0), meta));
    }
    out.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    out.into_iter().map(|(_, m)| m).collect()
}

fn ffmpeg(args: &[&str]) -> Result<(), String> {
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let out = cmd
        .output()
        .map_err(|e| format!("ffmpeg not found ({e})"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("ffmpeg failed")
            .to_string())
    }
}

/// The user's edits, kept in meta.json and applied to the original on every render.
struct Edit {
    rot: u32,               // clockwise degrees: 0 / 90 / 180 / 270
    crop: Option<[f64; 4]>, // x, y, w, h as fractions of the rotated picture
    neg: bool,              // colour negative
}

impl Edit {
    fn from_meta(m: &Value) -> Self {
        let crop = m["crop"].as_array().and_then(|a| {
            let v: Vec<f64> = a.iter().filter_map(|x| x.as_f64()).collect();
            (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
        });
        Edit {
            rot: m["rot"].as_u64().unwrap_or(0) as u32 % 360,
            crop,
            neg: m["neg"].as_bool().unwrap_or(false),
        }
    }

    /// ffmpeg filters (ending in ',') applied before fitting to the robot screen.
    fn filters(&self) -> String {
        let mut f = String::from(match self.rot {
            90 => "transpose=1,",
            180 => "transpose=1,transpose=1,",
            270 => "transpose=2,",
            _ => "",
        });
        if let Some([x, y, w, h]) = self.crop {
            f += &format!("crop=trunc(iw*{w:.4}/2)*2:trunc(ih*{h:.4}/2)*2:iw*{x:.4}:ih*{y:.4},");
        }
        if self.neg {
            f += "negate,";
        }
        f
    }
}

/// Clamps a crop box to the picture; None when it is (almost) the whole picture or too small.
fn clean_crop(c: [f64; 4]) -> Option<[f64; 4]> {
    let x = c[0].clamp(0.0, 0.98);
    let y = c[1].clamp(0.0, 0.98);
    let w = c[2].clamp(0.02, 1.0 - x);
    let h = c[3].clamp(0.02, 1.0 - y);
    (w * h < 0.995).then_some([x, y, w, h])
}

fn convert(folder: &Path, src: &Path, still: bool, q: u32, edit: &Edit) -> Result<usize, String> {
    for f in frames(&folder.file_name().unwrap().to_string_lossy()) {
        let _ = std::fs::remove_file(f);
    }
    let fit = format!("{}scale=320:240:force_original_aspect_ratio=decrease,pad=320:240:(ow-iw)/2:(oh-ih)/2:black", edit.filters());
    let fit = fit.as_str();
    let out = folder.join("f%04d.jpg");
    let (src, out, qs) = (
        src.to_string_lossy().to_string(),
        out.to_string_lossy().to_string(),
        q.to_string(),
    );
    if still {
        ffmpeg(&["-i", &src, "-vf", fit, "-frames:v", "1", "-q:v", &qs, &out])?;
    // 4:2:0 (robot decoder's MCU strip is 16 rows)
    } else {
        let vf = format!("fps={FPS},{fit}");
        let t = MAX_SECS.to_string();
        ffmpeg(&["-i", &src, "-t", &t, "-vf", &vf, "-an", "-q:v", &qs, &out])?;
    }
    Ok(frames(&folder.file_name().unwrap().to_string_lossy()).len())
}

/// Makes the robot frames for `id` with its edits, at the best JPEG quality that fits the
/// robot's buffer. Returns the frame count.
fn render(id: &str, src: &Path, still: bool, edit: &Edit) -> Result<usize, String> {
    let folder = dir().join(id);
    let mut n = 0;
    let (cap, qs): (u64, &[u32]) = if still {
        (MAX_STILL, &[2, 3, 5, 9, 14, 20, 31])
    } else {
        (MAX_FRAME, &[5, 9, 14, 20, 28, 31])
    };
    for &q in qs {
        n = convert(&folder, src, still, q, edit)?;
        let too_big = frames(id)
            .iter()
            .any(|f| std::fs::metadata(f).map(|m| m.len() > cap).unwrap_or(true));
        if !too_big {
            break;
        }
    }
    Ok(n)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\', '.'])
}

fn source_of(id: &str) -> Result<PathBuf, String> {
    std::fs::read_dir(dir().join(id))
        .map_err(|_| "no such media".to_string())?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_stem().is_some_and(|s| s == "src"))
        .ok_or_else(|| "original file is gone".to_string())
}

/// Changes `id`'s edits (rotate / crop / invert), re-renders its frames from the original and
/// replays it if it was on the robot.
pub fn edit(id: &str, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    if !valid_id(id) {
        return Err("no such media".into());
    }
    let folder = dir().join(id);
    let mut meta: Value = std::fs::read_to_string(folder.join("meta.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or("no such media")?;
    let src = source_of(id)?;
    change(&mut meta);
    let still = meta["fps"].as_u64().unwrap_or(0) == 0;
    let was_playing = playing().as_deref() == Some(id);
    if was_playing {
        stop_stream(); // don't stream frames while they're being rewritten
    }
    let n = render(id, &src, still, &Edit::from_meta(&meta))?;
    meta["frames"] = json!(n);
    std::fs::write(folder.join("meta.json"), meta.to_string()).map_err(|e| e.to_string())?;
    crate::log(&format!(
        "media: edited {id} (rot {}, crop {}, neg {})",
        meta["rot"], meta["crop"], meta["neg"]
    ));
    if was_playing {
        play(id)?;
    }
    Ok(())
}

/// Turns `id` 90° clockwise; a crop box turns with the picture.
pub fn rotate(id: &str) -> Result<(), String> {
    edit(id, |m| {
        let rot = (m["rot"].as_u64().unwrap_or(0) + 90) % 360;
        m["rot"] = json!(rot);
        if let Some([x, y, w, h]) = Edit::from_meta(m).crop {
            m["crop"] = json!([1.0 - y - h, x, h, w]);
        }
    })
}

/// Preview of the original with its rotation only (what the crop box is drawn on), <= 640 px.
fn preview(id: &str) -> Result<Vec<u8>, String> {
    if !valid_id(id) {
        return Err("no such media".into());
    }
    let folder = dir().join(id);
    let meta: Value = std::fs::read_to_string(folder.join("meta.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or("no such media")?;
    let rot = Edit::from_meta(&meta).rot;
    let out = folder.join(format!("preview_{rot}.jpg"));
    if !out.exists() {
        let e = Edit {
            rot,
            crop: None,
            neg: false,
        };
        let vf = format!("{}scale='min(640,iw)':-2", e.filters());
        let (src, o) = (
            source_of(id)?.to_string_lossy().to_string(),
            out.to_string_lossy().to_string(),
        );
        ffmpeg(&["-i", &src, "-vf", &vf, "-frames:v", "1", "-q:v", "3", &o])?;
    }
    std::fs::read(&out).map_err(|e| e.to_string())
}

/// Saves an upload and turns it into robot frames. Returns its id.
pub fn import(name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("empty file".into());
    }
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let still = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp");
    let kind = if still {
        "image"
    } else if ext == "gif" {
        "gif"
    } else {
        "video"
    };
    let stem: String = Path::new(name)
        .file_stem()
        .map(|s| {
            s.to_string_lossy()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(24)
                .collect()
        })
        .unwrap_or_default();
    let added = crate::server::unix_now();
    let id = format!("{}-{added}", if stem.is_empty() { "media" } else { &stem });
    let folder = dir().join(&id);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let src = folder.join(format!("src.{}", if ext.is_empty() { "bin" } else { &ext }));
    std::fs::write(&src, bytes).map_err(|e| e.to_string())?;
    let n = render(
        &id,
        &src,
        still,
        &Edit {
            rot: 0,
            crop: None,
            neg: false,
        },
    )?;
    if n == 0 {
        let _ = std::fs::remove_dir_all(&folder);
        return Err("couldn't read that file".into());
    }
    let meta = json!({ "id": id, "name": name, "kind": kind, "frames": n, "fps": if still { 0 } else { FPS }, "added": added, "rot": 0, "crop": null, "neg": false });
    std::fs::write(folder.join("meta.json"), meta.to_string()).map_err(|e| e.to_string())?;
    crate::log(&format!("media: imported {name} -> {id} ({n} frames)"));
    Ok(id)
}

fn send_frame(agent: &ureq::Agent, base: &str, jpg: &[u8]) -> Result<(), String> {
    const B: &str = "NyxieFrameBoundary7d3";
    let mut body = Vec::with_capacity(jpg.len() + 200);
    body.extend_from_slice(format!("--{B}\r\nContent-Disposition: form-data; name=\"f\"; filename=\"f.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").as_bytes());
    body.extend_from_slice(jpg);
    body.extend_from_slice(format!("\r\n--{B}--\r\n").as_bytes());
    agent
        .post(&format!("{base}/api/frame"))
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={B}"),
        )
        .send_bytes(&body)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn playing() -> Option<String> {
    PLAYING.lock().ok().and_then(|p| p.clone())
}

/// Starts showing `id` on the robot (loops GIFs/videos until stop or another play).
pub fn play(id: &str) -> Result<(), String> {
    let fr = frames(id);
    if fr.is_empty() {
        return Err("no such media".into());
    }
    let meta: Value = std::fs::read_to_string(dir().join(id).join("meta.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let fps = meta["fps"].as_u64().unwrap_or(0) as u32;
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut p) = PLAYING.lock() {
        *p = Some(id.to_string());
    }
    let id = id.to_string();
    std::thread::spawn(move || {
        let jpgs: Vec<Vec<u8>> = fr.iter().filter_map(|p| std::fs::read(p).ok()).collect();
        if jpgs.is_empty() {
            return;
        }
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(4))
            .build();
        let frame_time = if fps > 0 {
            Duration::from_millis(1000 / fps as u64)
        } else {
            Duration::ZERO
        };
        let mut fails = 0;
        let mut shown = 0u64;
        let started = Instant::now();
        'outer: loop {
            if GEN.load(Ordering::SeqCst) != gen {
                break;
            }
            for jpg in &jpgs {
                if GEN.load(Ordering::SeqCst) != gen {
                    break 'outer;
                }
                let t0 = Instant::now();
                let Some(base) = crate::device::current_base() else {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                };
                // Raw port-81 link (crash-free, faster); HTTP multipart only if it's down.
                let sent = match crate::device::send_raw(b'J', jpg) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("robot couldn't show the frame".to_string()),
                    Err(_) => send_frame(&agent, &base, jpg), // old firmware / stream down: HTTP
                };
                match sent {
                    Ok(()) => {
                        fails = 0;
                        shown += 1;
                    }
                    Err(e) => {
                        fails += 1;
                        if fails == 1 || fails % 10 == 0 {
                            crate::log(&format!("media: frame failed ({e})"));
                        }
                        std::thread::sleep(Duration::from_secs(1));
                        if fails > 30 {
                            break 'outer;
                        }
                    }
                }
                if let Some(rest) = frame_time.checked_sub(t0.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            if fps == 0 {
                // Still image: resend every 3 s. The robot drops media mode after 6 s without a
                // frame, so a crashed/closed Nyxie never leaves it frozen on a picture.
                for _ in 0..30 {
                    if GEN.load(Ordering::SeqCst) != gen {
                        break 'outer;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        let secs = started.elapsed().as_secs_f32().max(0.1);
        crate::log(&format!(
            "media: {id} stopped after {shown} frames ({:.1} fps)",
            shown as f32 / secs
        ));
        if GEN.load(Ordering::SeqCst) == gen && fps > 0 {
            if let Ok(mut p) = PLAYING.lock() {
                *p = None;
            }
        }
    });
    Ok(())
}

/// Stops the stream only (the robot itself is leaving media mode, e.g. a screen was picked).
pub fn stop_stream() {
    GEN.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut p) = PLAYING.lock() {
        *p = None;
    }
}

/// Stops streaming and hands the screen back to the face.
pub fn stop() {
    stop_stream();
    if let Some(base) = crate::device::current_base() {
        let _ = base;
        crate::device::post_async("/api/media", json!({ "action": "stop" }));
    }
}

fn respond(req: Request, v: Value) {
    let code = if v["ok"] == false { 400 } else { 200 };
    let _ = req.respond(
        Response::from_string(v.to_string())
            .with_status_code(code)
            .with_header(Header::from_bytes("Content-Type", "application/json").unwrap()),
    );
}

fn state() -> Value {
    json!({ "ok": true, "items": list(), "playing": playing() })
}

/// /api/media* (runs on its own thread: imports can take a few seconds).
pub fn handle(mut req: Request) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let path = path.to_string();
    let method = req.method().clone();
    let v = match (method, path.as_str()) {
        (Method::Get, "/api/media") => state(),
        (Method::Post, "/api/media/upload") => {
            let name = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("name="))
                .map(|n| urlencoding_decode(n))
                .unwrap_or_else(|| "upload.bin".into());
            let mut bytes = Vec::new();
            let _ = req.as_reader().take(MAX_UPLOAD).read_to_end(&mut bytes);
            match import(&name, &bytes).and_then(|id| play(&id).map(|_| id)) {
                Ok(id) => json!({ "ok": true, "id": id, "items": list(), "playing": playing() }),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/media/play") => {
            let mut s = String::new();
            let _ = req.as_reader().take(1 << 16).read_to_string(&mut s);
            let id = serde_json::from_str::<Value>(&s)
                .ok()
                .and_then(|b| b["id"].as_str().map(String::from))
                .unwrap_or_default();
            match play(&id) {
                Ok(()) => state(),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/media/rotate") => {
            let mut s = String::new();
            let _ = req.as_reader().take(1 << 16).read_to_string(&mut s);
            let id = serde_json::from_str::<Value>(&s)
                .ok()
                .and_then(|b| b["id"].as_str().map(String::from))
                .unwrap_or_default();
            match rotate(&id) {
                Ok(()) => state(),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/media/invert") => {
            let mut s = String::new();
            let _ = req.as_reader().take(1 << 16).read_to_string(&mut s);
            let id = serde_json::from_str::<Value>(&s)
                .ok()
                .and_then(|b| b["id"].as_str().map(String::from))
                .unwrap_or_default();
            match edit(&id, |m| {
                m["neg"] = json!(!m["neg"].as_bool().unwrap_or(false))
            }) {
                Ok(()) => state(),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/media/crop") => {
            // {"id", "crop": [x, y, w, h] fractions of the rotated picture} or "crop": null to reset
            let mut s = String::new();
            let _ = req.as_reader().take(1 << 16).read_to_string(&mut s);
            let b: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
            let id = b["id"].as_str().unwrap_or("").to_string();
            let crop = Edit::from_meta(&json!({ "crop": b["crop"] }))
                .crop
                .and_then(clean_crop);
            match edit(&id, |m| m["crop"] = json!(crop)) {
                Ok(()) => state(),
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Get, p) if p.starts_with("/api/media/preview/") => {
            match preview(&p["/api/media/preview/".len()..]) {
                Ok(jpg) => {
                    let _ = req
                        .respond(Response::from_data(jpg).with_header(
                            Header::from_bytes("Content-Type", "image/jpeg").unwrap(),
                        ));
                    return;
                }
                Err(e) => json!({ "ok": false, "err": e }),
            }
        }
        (Method::Post, "/api/media/stop") => {
            stop();
            state()
        }
        (Method::Delete, p) if p.starts_with("/api/media/") => {
            let id = &p["/api/media/".len()..];
            if valid_id(id) {
                if playing().as_deref() == Some(id) {
                    stop();
                }
                let _ = std::fs::remove_dir_all(dir().join(id));
            }
            state()
        }
        _ => json!({ "ok": false, "err": "not found" }),
    };
    respond(req, v);
}

fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
