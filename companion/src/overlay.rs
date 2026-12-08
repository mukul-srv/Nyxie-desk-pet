//! Nyxie on your desktop: a borderless, always-on-top, per-pixel-alpha window
//! with the pet's face. Transparent pixels are click-through. Drag to move,
//! click to pet, double-click to open the app, right-click for the menu.
//!
//! Runs on its own thread with its own message loop and renders in step with
//! the desktop compositor (DwmFlush), so it stays smooth even while the main
//! companion loop is waiting on the network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Dark context menus (Win10 1903+/Win11) via uxtheme's unnamed exports.
fn enable_dark_menus(hwnd: HWND) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if lib.is_null() {
            return;
        }
        // 135 SetPreferredAppMode(ForceDark=2), 133 AllowDarkModeForWindow, 136 FlushMenuThemes
        if let Some(f) = GetProcAddress(lib, 135 as *const u8) {
            let f: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            f(2);
        }
        if let Some(f) = GetProcAddress(lib, 133 as *const u8) {
            let f: extern "system" fn(HWND, i32) -> i32 = std::mem::transmute(f);
            f(hwnd, 1);
        }
        if let Some(f) = GetProcAddress(lib, 136 as *const u8) {
            let f: extern "system" fn() = std::mem::transmute(f);
            f();
        }
    }
}

/// Dialogue picked from the menu (1-based, 0 = next in turn), drained by the main loop.
static DIALOGUE_PICK: Mutex<Option<usize>> = Mutex::new(None);
pub fn take_dialogue_pick() -> Option<usize> {
    DIALOGUE_PICK.lock().ok()?.take()
}

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tiny_skia::{IntRect, 
    Color, FillRule, LineCap, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::pet_motion::{Appearance, Attention, Motion, Reaction, FIT};
use crate::pet_life::Scene;
use crate::pet_react::Sense;
use crate::notch::{self, Dock, Edge, Style};
use crate::costume::Costume;
use crate::pet_rig::Face;

const APP_URL: &str = "http://localhost:7777";

// Logical drawing surface at 96 DPI. The frame is centered in it, with room
// for the speech bubble on either side of the frame.
const WIN_W: f32 = 600.0;
const WIN_H: f32 = 210.0;
const NOTCH_W: f32 = 190.0;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleSize { Compact, #[default] Standard, Wide }

impl BubbleSize {
    const CHOICES: [(Self, &str); 3] = [(Self::Compact, "Compact"), (Self::Standard, "Standard"), (Self::Wide, "Wide")];

    fn widths(self) -> (f32, f32) {
        match self { Self::Compact => (212., 340.), Self::Standard => (300., 560.), Self::Wide => (416., 700.) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize { Small, #[default] Standard, Large }

impl TextSize {
    const CHOICES: [(Self, &str); 3] = [(Self::Small, "Small"), (Self::Standard, "Standard"), (Self::Large, "Large")];

    fn px(self) -> f32 {
        match self { Self::Small => 13.5, Self::Standard => 16.5, Self::Large => 21.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Typeface { #[default] Segoe, Georgia, Consolas }

impl Typeface {
    const CHOICES: [(Self, &str); 3] = [(Self::Segoe, "Segoe UI"), (Self::Georgia, "Georgia"), (Self::Consolas, "Consolas")];
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    costume: Costume,
    bubble_size: BubbleSize,
    text_size: TextSize,
    typeface: Typeface,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LookUpdate {
    costume: Option<Costume>,
    bubble_size: Option<BubbleSize>,
    text_size: Option<TextSize>,
    typeface: Option<Typeface>,
}

const SIZES: [(&str, f32); 3] = [("Small", 0.8), ("Medium", 1.0), ("Large", 1.3)];

// ---------------------------------------------------------------- feed (main thread -> overlay)

#[derive(Default)]
struct Feed {
    mood: String,
    say_seq: u64,
    say_text: String,
    say_mood: String,
    say_ms: u32,
    say_is_notification: bool,
    claude: String,
    claude_project: String,
    playing: bool,
    track: String,
    artist: String,
    lyric: String,
    line_ms: u32,
    reaction: Option<Reaction>,
    scene: Option<Scene>,
    style: Option<Style>,
    look_updates: Vec<LookUpdate>,
    cat_sounds: bool,
    playful_idle: bool,
    /// Set by the overlay: an idle bubble would be unwelcome right now.
    busy: bool,
}

#[derive(Clone)]
pub struct Overlay(Arc<Mutex<Feed>>);

impl Overlay {
    pub fn update_look(&self, update: LookUpdate) {
        if let Ok(mut feed) = self.0.lock() { feed.look_updates.push(update); }
    }

    pub fn set_style(&self, style: Style) {
        if let Ok(mut feed) = self.0.lock() {
            feed.style = Some(style);
        }
    }
    pub fn busy(&self) -> bool {
        self.0.lock().is_ok_and(|feed| feed.busy)
    }
    pub fn react(&self, reaction: Reaction) {
        if let Ok(mut feed) = self.0.lock() {
            feed.reaction = Some(reaction);
        }
    }
    pub fn perform(&self, scene: Scene) {
        if let Ok(mut feed) = self.0.lock() {
            feed.scene = Some(scene);
        }
    }
    pub fn pet_preferences(&self, sounds: bool, playful_idle: bool) {
        if let Ok(mut feed) = self.0.lock() {
            feed.cat_sounds = sounds;
            feed.playful_idle = playful_idle;
        }
    }
    pub fn set_mood(&self, mood: &str) {
        let mut f = self.0.lock().unwrap();
        if f.mood != mood {
            f.mood = mood.to_string();
        }
    }
    pub fn say(&self, text: &str, mood: &str, ms: u32, notification: bool) {
        let mut f = self.0.lock().unwrap();
        f.say_seq += 1;
        f.say_text = text.to_string();
        f.say_mood = mood.to_string();
        f.say_is_notification = notification;
        f.say_ms = ms;
    }
    pub fn set_claude(&self, state: &str, project: &str) {
        let mut f = self.0.lock().unwrap();
        f.claude = state.to_string();
        f.claude_project = project.to_string();
    }
    pub fn set_music(&self, playing: bool, track: &str, artist: &str, lyric: &str, line_ms: u32) {
        let mut f = self.0.lock().unwrap();
        f.playing = playing;
        if f.track != track {
            f.track = track.to_string();
        }
        if f.artist != artist {
            f.artist = artist.to_string();
        }
        if f.lyric != lyric {
            f.lyric = lyric.to_string();
        }
        f.line_ms = line_ms;
    }
}

pub fn start(shared: crate::server::SharedRef, request_microphone: bool) -> Overlay {
    let feed = Arc::new(Mutex::new(Feed {
        mood: "idle".into(),
        ..Default::default()
    }));
    let f2 = feed.clone();
    std::thread::Builder::new()
        .name("overlay".into())
        .spawn(move || {
            if let Err(e) = run(f2, &shared, request_microphone) {
                crate::log(&format!("overlay stopped: {e}"));
            }
        })
        .expect("spawn overlay thread");
    Overlay(feed)
}

// ---------------------------------------------------------------- persisted prefs

#[derive(Serialize, Deserialize, Clone)]
struct Prefs {
    x: Option<i32>,
    y: Option<i32>,
    size: usize,
    lyrics: bool,
    follow_mouse: bool,
    /// Stay tucked into the dock edge between messages.
    #[serde(default)]
    quiet: bool,
    /// Slowly follow the monitor perimeter, including square corner turns.
    #[serde(default = "default_roam_edge")]
    roam_edge: bool,
    #[serde(default)]
    style: Style,
    #[serde(default)]
    look: Look,
    #[serde(default)]
    dock_center: Option<(f32, f32)>,
}

fn default_roam_edge() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            x: None,
            y: None,
            size: 1,
            lyrics: true,
            follow_mouse: true,
            quiet: false,
            roam_edge: true,
            style: Style::default(),
            look: Look::default(),
            dock_center: None,
        }
    }
}

fn prefs_path() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("nyxie").join("overlay.json")
}

impl Prefs {
    fn load() -> Prefs {
        std::fs::read_to_string(prefs_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        let p = prefs_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, s);
        }
    }
}

// ---------------------------------------------------------------- text

struct Text {
    font: fontdue::Font,
    cache: HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
    /// Hindi: Segoe UI has no Devanagari and fontdue can't shape it (matras, conjuncts).
    /// Lines with Devanagari are shaped with rustybuzz and drawn with Nirmala UI.
    hi: Option<HiFont>,
}

struct HiFont {
    bytes: Vec<u8>,
    index: u32,
    font: fontdue::Font,
    cache: HashMap<(u16, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl HiFont {
    fn load(dir: &str) -> Option<HiFont> {
        let bytes = std::fs::read(format!("{dir}\\Fonts\\Nirmala.ttc")).ok()?;
        // Prefer the bold face (matches segoeuib), else regular Nirmala UI.
        let n = rustybuzz::ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
        let mut pick: Option<(u32, i32)> = None;
        for i in 0..n {
            let Ok(face) = rustybuzz::ttf_parser::Face::parse(&bytes, i) else {
                continue;
            };
            let full = face
                .names()
                .into_iter()
                .filter(|nm| nm.name_id == rustybuzz::ttf_parser::name_id::FULL_NAME)
                .find_map(|nm| nm.to_string())
                .unwrap_or_default();
            let score = match full.as_str() {
                "Nirmala UI Bold" => 3,
                "Nirmala UI" => 2,
                f if f.starts_with("Nirmala UI") => 1,
                _ => 0,
            };
            if score > 0 && pick.is_none_or(|(_, s)| score > s) {
                pick = Some((i, score));
            }
        }
        let index = pick.map(|p| p.0).unwrap_or(0);
        let font = fontdue::Font::from_bytes(
            bytes.as_slice(),
            fontdue::FontSettings {
                collection_index: index,
                ..Default::default()
            },
        )
        .ok()?;
        crate::log(&format!("overlay: Hindi font Nirmala.ttc face {index}"));
        Some(HiFont {
            bytes,
            index,
            font,
            cache: HashMap::new(),
        })
    }

    /// (glyph id, x offset px, y offset px, advance px) per glyph.
    fn shape(&self, s: &str, px: f32) -> Vec<(u16, f32, f32, f32)> {
        let Some(face) = rustybuzz::Face::from_slice(&self.bytes, self.index) else {
            return Vec::new();
        };
        let scale = px / face.units_per_em() as f32;
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(s);
        let gb = rustybuzz::shape(&face, &[], buf);
        gb.glyph_infos()
            .iter()
            .zip(gb.glyph_positions())
            .map(|(i, p)| {
                (
                    i.glyph_id as u16,
                    p.x_offset as f32 * scale,
                    p.y_offset as f32 * scale,
                    p.x_advance as f32 * scale,
                )
            })
            .collect()
    }

    fn glyph(&mut self, id: u16, px: f32) -> (fontdue::Metrics, Vec<u8>) {
        let key = (id, (px * 4.0) as u32);
        if self.cache.len() > 2000 {
            self.cache.clear();
        }
        let font = &self.font;
        self.cache
            .entry(key)
            .or_insert_with(|| font.rasterize_indexed(id, key.1 as f32 / 4.0))
            .clone()
    }
}

fn blit(pm: &mut Pixmap, m: &fontdue::Metrics, bmp: &[u8], gx: i32, gy: i32, col: [u8; 4]) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    for row in 0..m.height as i32 {
        let yy = gy + row;
        if yy < 0 || yy >= ph {
            continue;
        }
        for colx in 0..m.width as i32 {
            let xx = gx + colx;
            if xx < 0 || xx >= pw {
                continue;
            }
            let cov = bmp[(row * m.width as i32 + colx) as usize] as u32;
            if cov == 0 {
                continue;
            }
            let sa = cov * col[3] as u32 / 255;
            let i = ((yy * pw + xx) * 4) as usize;
            let inv = 255 - sa;
            for c in 0..3 {
                data[i + c] = ((col[c] as u32 * sa + data[i + c] as u32 * inv) / 255) as u8;
            }
            data[i + 3] = (sa + data[i + 3] as u32 * inv / 255) as u8;
        }
    }
}

impl Text {
    fn load() -> Option<Text> {
        Self::load_typeface(Typeface::Segoe)
    }

    fn load_typeface(typeface: Typeface) -> Option<Text> {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let preferred: &[&str] = match typeface {
            Typeface::Segoe => &[],
            Typeface::Georgia => &["georgia.ttf"],
            Typeface::Consolas => &["consola.ttf"],
        };
        for f in preferred.iter().copied().chain([
            "segoeuib.ttf",
            "seguisb.ttf",
            "segoeui.ttf",
            "arialbd.ttf",
            "arial.ttf",
        ]) {
            if let Ok(bytes) = std::fs::read(format!("{dir}\\Fonts\\{f}")) {
                if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
                {
                    return Some(Text {
                        font,
                        cache: HashMap::new(),
                        hi: HiFont::load(&dir),
                    });
                }
            }
        }
        None
    }

    fn glyph(&mut self, ch: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let key = (ch, (px * 4.0) as u32);
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        let font = &self.font;
        self.cache
            .entry(key)
            .or_insert_with(|| font.rasterize(ch, key.1 as f32 / 4.0))
    }

    fn width(&mut self, s: &str, px: f32) -> f32 {
        if let Some(hi) = self.hi.as_ref().filter(|_| crate::hindi::has_devanagari(s)) {
            return hi.shape(s, px).iter().map(|g| g.3).sum();
        }
        s.chars().map(|c| self.glyph(c, px).0.advance_width).sum()
    }

    /// Draws `s` with its baseline at `y`. `col` is straight (non-premultiplied) RGBA.
    fn draw(&mut self, pm: &mut Pixmap, s: &str, x: f32, y: f32, px: f32, col: [u8; 4]) {
        if crate::hindi::has_devanagari(s) {
            if let Some(hi) = self.hi.as_mut() {
                let mut pen = x;
                for (id, dx, dy, adv) in hi.shape(s, px) {
                    let (m, bmp) = hi.glyph(id, px);
                    let gx = (pen + dx + m.xmin as f32).round() as i32;
                    let gy = (y - dy - (m.height as i32 + m.ymin) as f32).round() as i32;
                    blit(pm, &m, &bmp, gx, gy, col);
                    pen += adv;
                }
                return;
            }
        }
        let (pw, ph) = (pm.width() as i32, pm.height() as i32);
        let mut pen = x;
        for ch in s.chars() {
            let (m, bmp) = {
                let g = self.glyph(ch, px);
                (g.0, g.1.clone())
            };
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (y - (m.height as i32 + m.ymin) as f32).round() as i32;
            let data = pm.data_mut();
            for row in 0..m.height as i32 {
                let yy = gy + row;
                if yy < 0 || yy >= ph {
                    continue;
                }
                for colx in 0..m.width as i32 {
                    let xx = gx + colx;
                    if xx < 0 || xx >= pw {
                        continue;
                    }
                    let cov = bmp[(row * m.width as i32 + colx) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let sa = cov * col[3] as u32 / 255;
                    let i = ((yy * pw + xx) * 4) as usize;
                    let inv = 255 - sa;
                    for c in 0..3 {
                        data[i + c] = ((col[c] as u32 * sa + data[i + c] as u32 * inv) / 255) as u8;
                    }
                    data[i + 3] = (sa + data[i + 3] as u32 * inv / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
    }

    fn wrap(&mut self, s: &str, px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        'paragraphs: for paragraph in s.lines() {
            let mut cur = String::new();
            for word in paragraph.split_whitespace() {
                if !cur.is_empty() {
                    if self.width(&format!("{cur} {word}"), px) <= max_w {
                        cur.push(' ');
                        cur.push_str(word);
                        continue;
                    }
                    lines.push(std::mem::take(&mut cur));
                }
                if self.width(word, px) <= max_w {
                    cur.push_str(word);
                } else {
                    for ch in word.chars() {
                        cur.push(ch);
                        if cur.len() > ch.len_utf8() && self.width(&cur, px) > max_w {
                            cur.pop();
                            lines.push(std::mem::take(&mut cur));
                            cur.push(ch);
                        }
                        if lines.len() > max_lines { break 'paragraphs; }
                    }
                }
                if lines.len() > max_lines { break 'paragraphs; }
            }
            lines.push(cur);
            if lines.len() > max_lines { break; }
        }
        if lines.len() > max_lines {
            lines.truncate(max_lines);
            let last = lines.last_mut().unwrap();
            while !last.is_empty() && self.width(&format!("{last}…"), px) > max_w {
                last.pop();
            }
            last.push('…');
        }
        lines
    }
}

// ---------------------------------------------------------------- bubble

#[derive(Clone, Copy, PartialEq, Eq)]
enum BubbleKind {
    Say,
    Notification,
    Listening,
    Heard,
    Claude,
    Track,
    Lyric,
}

struct Bubble {
    kind: BubbleKind,
    text: String,
    start: f32,
    until: f32,
}

// ---------------------------------------------------------------- input from the window proc

#[derive(Clone, Copy)]
enum Input {
    LDown,
    LUp,
    LDouble,
    RUp,
}

thread_local! {
    static INPUTS: std::cell::RefCell<Vec<Input>> = const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |i: Input| INPUTS.with(|q| q.borrow_mut().push(i));
    match msg {
        WM_LBUTTONDOWN => {
            push(Input::LDown);
            0
        }
        WM_LBUTTONUP => {
            push(Input::LUp);
            0
        }
        WM_LBUTTONDBLCLK => {
            push(Input::LDouble);
            0
        }
        WM_RBUTTONUP => {
            push(Input::RUp);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Full bounds of the monitor nearest to (x, y).
fn monitor_at(x: i32, y: i32) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        mi.rcMonitor
    }
}

/// A rectangle around the monitor, inset by half the cat's footprint.
/// Square corners let the clipped mascot sit flush on both edges at once.
fn perimeter_points(m: RECT, inset_x: f32, inset_y: f32, corner: f32) -> Vec<(f32, f32)> {
    let left = m.left as f32 + inset_x;
    let right = m.right as f32 - inset_x;
    let top = m.top as f32 + inset_y;
    let bottom = m.bottom as f32 - inset_y;
    let r = corner
        .min((right - left).max(0.0) / 2.0)
        .min((bottom - top).max(0.0) / 2.0);
    if r <= f32::EPSILON {
        return vec![
            (left, top),
            (right, top),
            (right, bottom),
            (left, bottom),
            (left, top),
        ];
    }
    let mut points = vec![(left + r, top), (right - r, top)];
    let arcs = [
        (right - r, top + r, -90.0f32, 0.0f32),
        (right - r, bottom - r, 0.0, 90.0),
        (left + r, bottom - r, 90.0, 180.0),
        (left + r, top + r, 180.0, 270.0),
    ];
    for (index, (cx, cy, start, end)) in arcs.into_iter().enumerate() {
        if index == 1 {
            points.push((right, bottom - r));
        } else if index == 2 {
            points.push((left + r, bottom));
        } else if index == 3 {
            points.push((left, top + r));
        }
        for step in 1..=16 {
            let angle = (start + (end - start) * step as f32 / 16.0).to_radians();
            points.push((cx + r * angle.cos(), cy + r * angle.sin()));
        }
        if index == 0 {
            points.push((right, bottom - r));
        }
    }
    points
}

fn perimeter_length(points: &[(f32, f32)]) -> f32 {
    points
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .sum()
}

/// Return distance along the path and the nearest point to a cursor/anchor.
fn nearest_perimeter_point(points: &[(f32, f32)], x: f32, y: f32) -> (f32, f32, f32) {
    let mut best = (
        f32::INFINITY,
        0.0,
        points.first().copied().unwrap_or((x, y)),
    );
    let mut distance = 0.0;
    for pair in points.windows(2) {
        let (ax, ay) = pair[0];
        let (bx, by) = pair[1];
        let dx = bx - ax;
        let dy = by - ay;
        let length_sq = dx * dx + dy * dy;
        let length = length_sq.sqrt();
        let t = if length_sq > 0.0 {
            (((x - ax) * dx + (y - ay) * dy) / length_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let px = ax + dx * t;
        let py = ay + dy * t;
        let error = (x - px).hypot(y - py);
        if error < best.0 {
            best = (error, distance + length * t, (px, py));
        }
        distance += length;
    }
    (best.1, best.2 .0, best.2 .1)
}

/// When the dragged body comes close to a corner, snap its center to the
/// exact corner point. This makes the two-edge clip easy to reach by hand.
fn nearest_perimeter_point_with_corner_snap(
    points: &[(f32, f32)],
    x: f32,
    y: f32,
    snap_radius: f32,
) -> (f32, f32, f32) {
    let (distance, px, py) = nearest_perimeter_point(points, x, y);
    if points.len() < 5 {
        return (distance, px, py);
    }

    let corner = points[..points.len() - 1]
        .iter()
        .copied()
        .map(|point| ((x - point.0).hypot(y - point.1), point))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, (cx, cy))) = corner.filter(|(error, _)| *error <= snap_radius) {
        let (along, _, _) = nearest_perimeter_point(points, cx, cy);
        return (along, cx, cy);
    }
    (distance, px, py)
}

fn perimeter_point_at(points: &[(f32, f32)], distance: f32) -> (f32, f32) {
    let total = perimeter_length(points);
    if points.len() < 2 || total <= 0.0 {
        return points.first().copied().unwrap_or((0.0, 0.0));
    }
    let mut left = distance.rem_euclid(total);
    for pair in points.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        let length = dx.hypot(dy);
        if left <= length {
            let t = if length > 0.0 { left / length } else { 0.0 };
            return (pair[0].0 + dx * t, pair[0].1 + dy * t);
        }
        left -= length;
    }
    points[0]
}

fn work_area_at(x: i32, y: i32) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    }
}

/// True when the foreground window covers its whole monitor (games, videos, slides).
fn fullscreen_app_active(me: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == me {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32);
        let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        // Maximised windows overhang the monitor too; real fullscreen has no caption.
        if IsZoomed(fg) != 0 || (GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION) == WS_CAPTION {
            return false;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(fg, &mut r) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

pub(crate) fn open_app() -> Result<(), String> {
    // Native window (nyxie.exe --app); browser only as a fallback.
    let spawned = std::env::current_exe().ok().is_some_and(|exe| {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(exe)
            .arg("--app")
            .creation_flags(0x0000_0008)
            .spawn()
            .is_ok()
    });
    if spawned { return Ok(()); }
    std::process::Command::new("explorer").arg(format!("{APP_URL}/?notification_panel=1")).spawn()
        .map(|_| ()).map_err(|error| error.to_string())
}

fn approach(cur: f32, target: f32, dt: f32, tau: f32) -> f32 {
    cur + (target - cur) * (1.0 - (-dt / tau).exp())
}

// ---------------------------------------------------------------- surface (DIB for UpdateLayeredWindow)

struct Surface {
    w: i32,
    h: i32,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: *mut core::ffi::c_void,
    bits: *mut u8,
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Surface> {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem);
                ReleaseDC(std::ptr::null_mut(), screen);
                return None;
            }
            let old = SelectObject(mem, bmp);
            Some(Surface {
                w,
                h,
                screen,
                mem,
                bmp,
                old,
                bits: bits as *mut u8,
            })
        }
    }

    fn present(&mut self, hwnd: HWND, pm: &Pixmap, x: i32, y: i32, alpha: u8) {
        let n = (self.w * self.h * 4) as usize;
        let src = pm.data();
        let dst = unsafe { std::slice::from_raw_parts_mut(self.bits, n) };
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let pos = POINT { x, y };
        let size = SIZE {
            cx: self.w,
            cy: self.h,
        };
        let zero = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                self.screen,
                &pos,
                &size,
                self.mem,
                &zero,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.mem);
            ReleaseDC(std::ptr::null_mut(), self.screen);
        }
    }
}

// ---------------------------------------------------------------- the pet

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mood {
    Idle,
    Sleepy,
    Occupied,
}

impl Mood {
    fn parse(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "sleepy" => Self::Sleepy,
            "happy" | "excited" | "focus" | "music" | "sus" | "sad" | "angry"
            | "surprised" | "love" => Self::Occupied,
            _ => Self::Idle,
        }
    }
}

struct Pet {
    hwnd: HWND,
    prefs: Prefs,
    text: Option<Text>,
    t0: Instant,

    scale: f32, // dpi * size preset
    dpi: u32,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    roam_monitor: Option<RECT>,
    roam_distance: f32,
    canvas: Pixmap,
    layer: Pixmap,
    surface: Surface,

    // interaction
    pressed: Option<((i32, i32), (f32, f32), f32)>, // cursor and body center at press, time
    dragging: bool,
    hover: f32,
    squash: f32,
    edge_hover: bool,
    hover_visit: Option<(f32, bool)>,
    gaze: (f32, f32),
    temp_mood: Option<(Mood, f32)>,
    /// Grin or wide eyes while a reply with that mood is fresh.
    expression: Option<(Face, f32)>,
    /// What the last presented frame showed, while she is only sitting.
    drawn: Option<Still>,

    // feed tracking
    say_seq: u64,
    last_track: String,
    last_lyric: String,
    claude: String,
    voice_status: String,
    voice_partial: String,
    attention: Attention,
    motion: Motion,
    senses: crate::pet_react::Senses,
    reduced_motion: bool,
    cat_sounds: bool,
    playful_idle: bool,
    pet_count: u32,

    // talking bar
    bubble: Option<Bubble>,
    bubble_a: f32,
    bar_x: f32,
    bar_w: f32,
    bar_h: f32,
    bar_lines: Vec<String>,
    bar_kind: BubbleKind,
    bar_start: f32,
    bar_px: f32,

    hidden_until: Option<Instant>,
    fs_hidden: bool,
    alpha: f32,
    last_checks: f32,
    appear: f32,
    /// Between 23:00 and 05:00, for yawns.
    night: bool,
    hop: Option<Hop>,
    /// Pointer position and when it last changed.
    pointer: ((i32, i32), f32),
}

/// Length of a stroll each way and its rest at the far end.
const HOP_REACH: f32 = 150.0;
const HOP_REST_MS: f32 = 6000.0;

/// A short walk along the docked edge and back.
#[derive(Clone, Copy)]
struct Hop {
    /// Where she is docked; strolling never moves this.
    home: (f32, f32),
    far: f32,
    /// Infinite until she reaches the far end.
    back_at: f32,
}

impl Hop {
    fn goal(&self, now: f32) -> f32 {
        if now < self.back_at { self.far } else { self.home.0 }
    }
}

/// The far end of a stroll, or None when she should stay put: she only walks
/// along a top or bottom edge, wholly inside the work area (never over the
/// taskbar), and never toward the pointer.
fn hop_target(home: (f32, f32), body: (f32, f32), work: RECT, reach: f32, way: f32, pointer: (f32, f32)) -> Option<f32> {
    let (half_w, half_h) = (body.0 * 0.5, body.1 * 0.5);
    let (top, bottom) = (home.1 - half_h, home.1 + half_h);
    let (left, right) = (work.left as f32 + half_w, work.right as f32 - half_w);
    let on_edge = (top - work.top as f32).abs() <= 3.0 || (work.bottom as f32 - bottom).abs() <= 3.0;
    let inside = top >= work.top as f32 - 3.0 && bottom <= work.bottom as f32 + 3.0
        && home.0 >= left - 3.0 && home.0 <= right + 3.0;
    if !on_edge || !inside || left >= right {
        return None;
    }
    let margin = body.1;
    [way, -way].into_iter().find_map(|way| {
        let far = (home.0 + way * reach).clamp(left, right);
        let near_path = pointer.0 > home.0.min(far) - half_w - margin && pointer.0 < home.0.max(far) + half_w + margin
            && pointer.1 > top - margin && pointer.1 < bottom + margin;
        ((far - home.0).abs() >= reach * 0.4 && !near_path).then_some(far)
    })
}

#[derive(PartialEq)]
struct Still {
    frame: crate::pet_motion::Frame,
    window: [i32; 4],
    placed: [u32; 6],
    style: Style,
    costume: Costume,
}

/// Pixel geometry for the current frame.
struct Geo {
    body: (f32, f32, f32, f32),
    bar: (f32, f32, f32),
    bar_y: f32,
    face: (f32, f32),
    k: f32,
}

static NOTCH_STYLE: Mutex<Style> = Mutex::new(Style::Classic);
static LOOK: Mutex<Look> = Mutex::new(Look {
    costume: Costume::None, bubble_size: BubbleSize::Standard, text_size: TextSize::Standard, typeface: Typeface::Segoe,
});

pub fn active_look() -> Look { LOOK.lock().map(|look| *look).unwrap_or_default() }

pub fn active_style() -> Style {
    NOTCH_STYLE.lock().map(|style| *style).unwrap_or_default()
}

fn new_pixmap(w: i32, h: i32) -> Result<Pixmap, String> {
    Pixmap::new(w as u32, h as u32).ok_or_else(|| "pixmap alloc failed".to_string())
}

fn fill(pm: &mut Pixmap, path: &tiny_skia::Path, c: Color) {
    let mut p = Paint::default();
    p.anti_alias = true;
    p.set_color(c);
    pm.fill_path(path, &p, FillRule::Winding, Transform::identity(), None);
}

fn frame_details(pm: &mut Pixmap, style: Style, (x, y, w, h): (f32, f32, f32, f32), s: f32) {
    let cx = x + w * 0.5;
    match style {
        Style::Classic => {}
        Style::Capsule => {
            // A restrained edge light leaves the silhouette and artwork readable.
            if let Some(path) = Rect::from_xywh(cx - 12.0 * s, y + h - 8.0 * s, 24.0 * s, 1.7 * s)
                .and_then(PathBuilder::from_oval)
            {
                fill(pm, &path, Color::from_rgba8(133, 115, 155, 185));
            }
        }
        Style::Pixel => {
            let px = (3.0 * s).round().max(1.0);
            for (column, row) in [(-2, 0), (0, 0), (2, 0), (-1, -1), (1, -1)] {
                if let Some(square) = Rect::from_xywh((cx + column as f32 * px).round(), (y + h - 2.5 * px + row as f32 * px).round(), px, px) {
                    fill(pm, &PathBuilder::from_rect(square), Color::from_rgba8(170, 255, 49, 215));
                }
            }
        }
        Style::Chisel => {
            line(pm, cx - 12.0*s, y+h-8.0*s, cx - 2.0*s, y+h-8.0*s, 1.4*s, Color::from_rgba8(118, 157, 155, 255));
            line(pm, cx + 2.0*s, y+h-8.0*s, cx + 12.0*s, y+h-8.0*s, 1.4*s, Color::from_rgba8(118, 157, 155, 255));
        }
    }
}

fn pixelate(pm: &mut Pixmap, (x, y, w, h): (f32, f32, f32, f32), block: usize) {
    let stride = pm.width() as usize;
    let height = pm.height() as usize;
    let block = block.max(1);
    let left = (x.floor().max(0.0) as usize).min(stride);
    let top = (y.floor().max(0.0) as usize).min(height);
    let right = ((x + w).ceil().max(0.0) as usize).min(stride);
    let bottom = ((y + h).ceil().max(0.0) as usize).min(height);
    let pix = pm.pixels_mut();
    for row in (top..bottom).step_by(block) {
        for col in (left..right).step_by(block) {
            let sample_y = (row + block / 2).min(bottom - 1);
            let sample_x = (col + block / 2).min(right - 1);
            let color = pix[sample_y * stride + sample_x];
            let end = (col + block).min(right);
            for yy in row..(row + block).min(bottom) {
                pix[yy * stride + col..yy * stride + end].fill(color);
            }
        }
    }
}

/// The part of `area` that has anything drawn, grown by the rim's reach.
fn drawn_area(layer: &Pixmap, area: IntRect, margin: i32) -> Option<IntRect> {
    let (data, stride) = (layer.data(), layer.width() as i32);
    let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in area.y()..area.bottom() {
        for x in area.x()..area.right() {
            if data[((y * stride + x) * 4 + 3) as usize] != 0 {
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    if left > right {
        return None;
    }
    let left = (left - margin).max(area.x());
    let top = (top - margin).max(area.y());
    IntRect::from_xywh(
        left,
        top,
        ((right + margin).min(area.right()) - left) as u32,
        ((bottom + margin).min(area.bottom()) - top) as u32,
    )
}

fn composite_mascot(
    canvas: &mut Pixmap,
    layer: &Pixmap,
    path: &tiny_skia::Path,
    body: (f32, f32, f32, f32),
    style: Style,
    scale: f32,
) {
    let pixel = style == Style::Pixel;
    // Only the notch shows her, and the rim pass visits every pixel it is given.
    let (left, top) = (body.0.floor().max(0.0) as i32, body.1.floor().max(0.0) as i32);
    let right = ((body.0 + body.2).ceil().max(0.0) as u32).min(layer.width());
    let bottom = ((body.1 + body.3).ceil().max(0.0) as u32).min(layer.height());
    let inside = IntRect::from_xywh(left, top, right.saturating_sub(left as u32), bottom.saturating_sub(top as u32));
    // The pixel grid must not move with her, so it keeps the whole notch.
    let inside = if pixel { inside } else { inside.and_then(|area| drawn_area(layer, area, (4.0 * scale).ceil() as i32)) };
    if let (Some(area), Some(mut mask)) = (inside, Mask::new(canvas.width(), canvas.height())) {
        let Some(mut mascot) = layer.clone_rect(area) else { return };
        crate::pet_fx::finish_mascot(&mut mascot, scale);
        if pixel {
            let whole = (0.0, 0.0, mascot.width() as f32, mascot.height() as f32);
            pixelate(&mut mascot, whole, (3.0 * scale).round() as usize);
        }
        mask.fill_path(path, FillRule::Winding, !pixel, Transform::identity());
        canvas.draw_pixmap(area.x(), area.y(), mascot.as_ref(), &PixmapPaint::default(), Transform::identity(), Some(&mask));
    }
    frame_details(canvas, style, body, scale);
}

fn line(pm: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color) {
    let mut builder = PathBuilder::new();
    builder.move_to(x0, y0);
    builder.line_to(x1, y1);
    if let Some(path) = builder.finish() {
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(color);
        let stroke = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn asterisk(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, spin: f32, w: f32) {
    let orange = Color::from_rgba8(217, 119, 87, 255);
    for i in 0..4 {
        let a = i as f32 * std::f32::consts::PI / 4.0 + spin;
        let (dx, dy) = (a.cos() * r, a.sin() * r);
        line(pm, cx - dx, cy - dy, cx + dx, cy + dy, w, orange);
    }
}

impl Pet {
    fn new(hwnd: HWND, prefs: Prefs) -> Result<Self, String> {
        Ok(Pet {
            hwnd,
            text: Text::load_typeface(prefs.look.typeface),
            prefs,
            t0: Instant::now(),
            scale: 1.0,
            dpi: 0,
            w: 0,
            h: 0,
            x: 0,
            y: 0,
            roam_monitor: None,
            roam_distance: 0.0,
            canvas: new_pixmap(1, 1)?,
            layer: new_pixmap(1, 1)?,
            surface: Surface::new(1, 1).ok_or("DIB alloc failed")?,
            pressed: None,
            dragging: false,
            hover: 0.0,
            squash: 0.0,
            edge_hover: false,
            hover_visit: None,
            gaze: (0.0, 0.0),
            temp_mood: None,
            expression: None,
            drawn: None,
            say_seq: 0,
            last_track: String::new(),
            last_lyric: String::new(),
            claude: String::new(),
            voice_status: String::new(),
            voice_partial: String::new(),
            attention: Default::default(),
            motion: Default::default(),
            senses: Default::default(),
            reduced_motion: reduced_motion(),
            cat_sounds: false,
            playful_idle: true,
            pet_count: 0,
            bubble: None,
            bubble_a: 0.0,
            bar_x: 0.0,
            bar_w: 0.0,
            bar_h: 0.0,
            bar_lines: Vec::new(),
            bar_kind: BubbleKind::Say,
            bar_start: 0.0,
            bar_px: 16.0,
            hidden_until: None,
            fs_hidden: false,
            alpha: 0.0,
            last_checks: 0.0,
            appear: 0.0,
            night: false,
            hop: None,
            pointer: ((0, 0), 0.0),
        })
    }

    fn ms(&self) -> f32 {
        self.t0.elapsed().as_secs_f32() * 1000.0
    }

    fn resize(&mut self) -> Result<(), String> {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        let scale = dpi as f32 / 96.0 * SIZES[self.prefs.size.min(SIZES.len() - 1)].1;
        let (_, logical_h, _) = self.prefs.style.geometry();
        let needed = (logical_h * 1.1 + 24.0) * scale + self.bar_h * 2.0;
        let bucket = 96.0 * scale;
        let h = (WIN_H * scale).max((needed / bucket).ceil() * bucket).ceil() as i32;
        let width = if self.bar_h > 1.0 && self.prefs.look.bubble_size == BubbleSize::Wide { 760.0 } else { WIN_W };
        let (w, h) = (
            (width * scale).round() as i32,
            if self.dpi == dpi && self.bar_h > 1.0 { h.max(self.h) } else { h },
        );
        if w == self.w && h == self.h && dpi == self.dpi {
            return Ok(());
        }
        if dpi != self.dpi {
            self.go_home();
        }
        let previous = (self.w > 0).then(|| (self.anchor(), self.dock(), self.current_monitor()));
        let old_scale = self.scale;
        self.dpi = dpi;
        self.scale = scale;
        self.w = w;
        self.h = h;
        self.bar_w *= scale / old_scale;
        self.canvas = new_pixmap(w, h)?;
        self.layer = new_pixmap(w, h)?;
        self.surface = Surface::new(w, h).ok_or("DIB alloc failed")?;
        if let Some((anchor, dock, monitor)) = previous {
            self.move_to_anchor(anchor.0, anchor.1);
            self.reattach(dock, monitor);
        }
        Ok(())
    }

    fn geo(&self) -> Geo {
        let s = self.scale;
        let (bw, bh) = self.body_size();
        let (cx, cy) = (self.w as f32 * 0.5, self.h as f32 * 0.5);
        let dock = self.dock();
        let hidden = 1.0 - self.appear;
        let (dx, dy) = match dock.edge {
            Edge::Top => (0.0, -(bh - 5.0 * s) * hidden),
            Edge::Right => ((bw - 5.0 * s) * hidden, 0.0),
            Edge::Bottom => (0.0, (bh - 5.0 * s) * hidden),
            Edge::Left => (-(bw - 5.0 * s) * hidden, 0.0),
        };
        let bx = cx - bw * 0.5 + dx;
        let by = cy - bh * 0.5 + dy;
        let m = self.current_monitor();
        let place_above = match dock.edge {
            Edge::Top => false,
            Edge::Bottom => true,
            _ => self.anchor().1 > (m.top + m.bottom) as f32 * 0.5,
        };
        let gap = 8.0 * s;
        let ideal = if place_above { by - gap - self.bar_h } else { by + bh + gap };
        let min = (m.top - self.y) as f32;
        let max = ((m.bottom - self.y) as f32 - self.bar_h).max(min);
        let bar_y = ideal.clamp(min, max);
        let k = (bw / 330.0).min(bh / 181.0);
        Geo {
            body: (bx, by, bw, bh),
            bar: (self.bar_x, self.bar_w, self.bar_h),
            bar_y,
            face: (cx + dx, cy + dy + 2.0 * s),
            k,
        }
    }

    fn body_size(&self) -> (f32, f32) {
        let (w, h, _) = self.prefs.style.geometry();
        let pop = 1.0 + 0.04 * self.hover - 0.05 * self.squash;
        (w * self.scale * pop * (1.0 + 0.03 * self.squash), h * self.scale * pop)
    }

    fn current_monitor(&self) -> RECT {
        let (x, y) = self.anchor();
        self.roam_monitor.unwrap_or_else(|| monitor_at(x.round() as i32, y.round() as i32))
    }

    fn dock(&self) -> Dock {
        let (x, y) = self.anchor();
        let (w, h) = self.body_size();
        let m = self.current_monitor();
        Dock::from_gaps([
            y - h * 0.5 - m.top as f32,
            m.right as f32 - x - w * 0.5,
            m.bottom as f32 - y - h * 0.5,
            x - w * 0.5 - m.left as f32,
        ], 2.5)
    }

    fn local(&self, sx: i32, sy: i32) -> (f32, f32) {
        ((sx - self.x) as f32, (sy - self.y) as f32)
    }

    fn in_bar(&self, sx: i32, sy: i32) -> bool {
        let g = self.geo();
        let (rx, rw, rh) = g.bar;
        let (lx, ly) = self.local(sx, sy);
        rh > 2.0 && lx >= rx && lx <= rx + rw && ly >= g.bar_y && ly <= g.bar_y + rh
    }

    fn hit(&self, sx: i32, sy: i32) -> bool {
        let (bx, by, bw, bh) = self.geo().body;
        let (lx, ly) = self.local(sx, sy);
        (lx >= bx && lx <= bx + bw && ly >= by && ly <= by + bh) || self.in_bar(sx, sy)
    }

    fn update_edge_hover(&mut self, cursor: (i32, i32), hit: bool) {
        if !self.prefs.quiet {
            self.edge_hover = false;
            return;
        }
        let (x, y) = self.anchor();
        let (w, h) = self.body_size();
        let (cx, cy) = (cursor.0 as f32, cursor.1 as f32);
        let pad = 8.0 * self.scale;
        let monitor = self.current_monitor();
        let on_monitor = cursor.0 >= monitor.left && cursor.0 < monitor.right
            && cursor.1 >= monitor.top && cursor.1 < monitor.bottom;
        // Reveal from the visible strip, then hold over the stationary dock
        // footprint. The moving silhouette must never control its own exit.
        let over_dock = (cx - x).abs() <= w * 0.5 + pad && (cy - y).abs() <= h * 0.5 + pad;
        self.edge_hover = on_monitor && (hit || (self.edge_hover && over_dock));
    }

    fn perimeter(&self, m: RECT) -> Vec<(f32, f32)> {
        let (body_w, body_h) = self.body_size();
        perimeter_points(m, body_w / 2.0, body_h / 2.0, 0.0)
    }

    /// Center of the fully-visible black cat silhouette, excluding its slide-in
    /// offset. Using the current footprint keeps the drawn body against the edge
    /// while hover, drag, and speech animations change its size.
    fn anchor(&self) -> (f32, f32) {
        (self.x as f32 + self.w as f32 * 0.5, self.y as f32 + self.h as f32 * 0.5)
    }

    /// Correct subpixel rounding when the body is meant to touch a monitor edge.
    /// The layered window itself is positioned in integer pixels, while its
    /// body is drawn at fractional coordinates as hover/press scaling changes.
    fn edge_alignment_offset(&self) -> (f32, f32) {
        if self.appear < 0.98 {
            return (0.0, 0.0);
        }
        let (ax, ay) = self.anchor();
        let monitor = self
            .roam_monitor
            .unwrap_or_else(|| monitor_at(ax.round() as i32, ay.round() as i32));
        let (bx, by, bw, bh) = self.geo().body;
        let left = self.x as f32 + bx;
        let right = left + bw;
        let top = self.y as f32 + by;
        let bottom = top + bh;
        let snap = |delta: f32| if delta.abs() <= 2.0 { delta } else { 0.0 };
        let dx = if (left - monitor.left as f32).abs() <= 1.0 {
            snap(monitor.left as f32 - left)
        } else if (right - monitor.right as f32).abs() <= 1.0 {
            snap(monitor.right as f32 - right)
        } else {
            0.0
        };
        let dy = if (top - monitor.top as f32).abs() <= 2.0 {
            snap(monitor.top as f32 - top)
        } else if (bottom - monitor.bottom as f32).abs() <= 2.0 {
            snap(monitor.bottom as f32 - bottom)
        } else {
            0.0
        };
        (dx, dy)
    }

    fn visible_x_bounds(&self) -> (f32, f32) {
        let m = self.current_monitor();
        (
            (m.left - self.x).clamp(0, self.w) as f32,
            (m.right - self.x).clamp(0, self.w) as f32,
        )
    }

    fn move_to_anchor(&mut self, x: f32, y: f32) {
        self.x = (x - self.w as f32 * 0.5).round() as i32;
        self.y = (y - self.h as f32 * 0.5).round() as i32;
    }

    fn reattach(&mut self, dock: Dock, monitor: RECT) {
        let (w, h) = self.body_size();
        let (mut x, mut y) = self.anchor();
        if dock.touches(Edge::Top) { y = monitor.top as f32 + h * 0.5; }
        if dock.touches(Edge::Bottom) { y = monitor.bottom as f32 - h * 0.5; }
        if dock.touches(Edge::Left) { x = monitor.left as f32 + w * 0.5; }
        if dock.touches(Edge::Right) { x = monitor.right as f32 - w * 0.5; }
        self.move_to_anchor(x, y);
        self.snap_to_perimeter(monitor);
    }

    fn remember_dock(&mut self) {
        self.prefs.dock_center = Some(self.anchor());
        self.prefs.x = None;
        self.prefs.y = None;
    }

    fn snap_to_perimeter(&mut self, m: RECT) {
        let path = self.perimeter(m);
        let (ax, ay) = self.anchor();
        let (distance, x, y) = nearest_perimeter_point(&path, ax, ay);
        self.roam_distance = distance;
        self.roam_monitor = Some(m);
        self.move_to_anchor(x, y);
    }

    fn place_default(&mut self) {
        let (cx, cy) = cursor();
        let m = monitor_at(cx, cy);
        let path = self.perimeter(m);
        let (_, _, _, body_h) = self.geo().body;
        let target = ((m.left + m.right) as f32 / 2.0, m.top as f32 + body_h / 2.0);
        let (distance, x, y) = nearest_perimeter_point(&path, target.0, target.1);
        self.roam_distance = distance;
        self.roam_monitor = Some(m);
        self.move_to_anchor(x, y);
    }

    /// End a stroll at once, back on the docked spot.
    fn go_home(&mut self) {
        if let Some(hop) = self.hop.take() {
            self.move_to_anchor(hop.home.0, hop.home.1);
        }
    }

    /// Arrive at either end of a stroll; true while there is still ground to cover.
    fn follow_hop(&mut self, now: f32) -> bool {
        let x = self.anchor().0;
        let Some(hop) = self.hop.as_mut() else { return false };
        if (hop.goal(now) - x).abs() > 1.5 {
            return true;
        }
        if now >= hop.back_at {
            self.go_home();
        } else if hop.back_at.is_infinite() {
            hop.back_at = now + HOP_REST_MS;
        }
        false
    }

    fn advance_roaming(&mut self, dt: f32, now: f32) {
        let (ax, ay) = self.anchor();
        let m = self
            .roam_monitor
            .unwrap_or_else(|| monitor_at(ax.round() as i32, ay.round() as i32));
        let path = self.perimeter(m);
        let length = perimeter_length(&path);
        if length <= 0.0 {
            return;
        }
        // Reproject after every animated size change. This keeps the actual
        // silhouette flush when it settles from a hover, press, or bubble.
        let (distance, x, _) = nearest_perimeter_point(&path, ax, ay);
        self.roam_monitor = Some(m);
        if let Some(hop) = self.hop {
            if self.motion.advancing(now) {
                let dx = (hop.goal(now) - ax).clamp(-dt * 0.044, dt * 0.044);
                self.motion.face_travel(dx);
                self.move_to_anchor(ax + dx, ay);
            }
        } else if self.motion.advancing(now) {
            self.roam_distance = (distance + dt * 0.044).rem_euclid(length);
            let (next_x, next_y) = perimeter_point_at(&path, self.roam_distance);
            self.motion.face_travel(next_x - x);
            self.move_to_anchor(next_x, next_y);
        } else {
            let (distance, x, y) = nearest_perimeter_point_with_corner_snap(&path, ax, ay, 9.0 * self.scale);
            self.roam_distance = distance;
            self.move_to_anchor(x, y);
        }
    }

    // ------------------------------------------------------------ per-frame logic

    fn handle_input(&mut self, now: f32) {
        let inputs: Vec<Input> = INPUTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        for i in inputs {
            match i {
                Input::LDown => {
                    unsafe { SetCapture(self.hwnd) };
                    self.pressed = Some((cursor(), self.anchor(), now));
                    self.dragging = false;
                    self.squash = 1.0;
                }
                Input::LUp => {
                    unsafe { ReleaseCapture() };
                    let was_drag = self.dragging;
                    self.pressed = None;
                    self.dragging = false;
                    if was_drag {
                        self.prefs.roam_edge = false;
                        self.remember_dock();
                        self.prefs.save();
                        self.temp_mood = Some((Mood::Occupied, now + 1200.0));
                    } else {
                        let (cx, cy) = cursor();
                        if self.in_bar(cx, cy) && self.bubble.is_some() {
                            if let Some(b) = self.bubble.as_mut() {
                                b.until = now;
                            }
                        } else {
                            self.pet(now);
                        }
                    }
                }
                Input::LDouble => { let _ = open_app(); }
                Input::RUp => self.menu(),
            }
        }

        if let Some((c0, w0, _)) = self.pressed {
            let c = cursor();
            let dx = c.0 - c0.0;
            if !self.dragging && (dx.abs() > 4 || (c.1 - c0.1).abs() > 4) {
                self.dragging = true;
                self.prefs.roam_edge = false;
            }
            if self.dragging {
                self.hop = None;
                self.motion.cancel_play();
                // Project the dragged cat onto the closest point of the monitor's
                // perimeter. Square corners let the silhouette clip onto both edges.
                let m = monitor_at(c.0, c.1);
                let path = self.perimeter(m);
                let desired = (w0.0 + dx as f32, w0.1 + (c.1 - c0.1) as f32);
                let (distance, x, y) = nearest_perimeter_point_with_corner_snap(
                    &path,
                    desired.0,
                    desired.1,
                    48.0 * self.scale,
                );
                self.roam_distance = distance;
                self.roam_monitor = Some(m);
                self.move_to_anchor(x, y);
            }
        }
    }

    fn pet(&mut self, now: f32) {
        if self.motion.reacting(now) || self.motion.is_peeking(now)
            || self.motion.scene_active()
            || matches!(self.voice_status.as_str(), "listening" | "thinking" | "speaking")
        {
            return;
        }
        let sound = match self.pet_count % 5 {
            0 => {
                self.motion.react(Reaction::Affection, now);
                crate::sound::Sound::Purr
            }
            1 => {
                self.motion.start_peek(now);
                crate::sound::Sound::Mrrp
            }
            2 => {
                self.motion.perform(Scene::Hunt);
                crate::sound::Sound::Trill
            }
            3 => {
                self.motion.perform(Scene::Bath);
                crate::sound::Sound::Purr
            }
            _ => {
                self.motion.perform(Scene::Box);
                crate::sound::Sound::Mrrp
            }
        };
        self.pet_count = self.pet_count.wrapping_add(1);
        if self.cat_sounds {
            crate::sound::play(sound);
        }
    }

    /// Reactions to the pointer and to typing.
    fn notice(&mut self, now: f32, cursor: (i32, i32), interrupted: bool) {
        let g = self.geo();
        let at = (
            (cursor.0 as f32 - self.x as f32 - g.face.0) / self.scale,
            (cursor.1 as f32 - self.y as f32 - g.face.1) / self.scale,
        );
        let over = self.hit(cursor.0, cursor.1) && !self.in_bar(cursor.0, cursor.1);
        let sense = self.senses.sense(now, at, over, self.pressed.is_some(), crate::win::idle_ms() as f32);
        let Some(sense) = sense.filter(|_| !interrupted && !self.prefs.quiet) else { return };
        // Stroking is the user's doing; the rest is her own play.
        let sitting = !self.motion.scene_active() && !self.motion.reacting(now) && !self.motion.is_peeking(now);
        let own = self.playful_idle && !self.reduced_motion && sitting;
        match sense {
            Sense::Stroke => {
                // Reduced motion keeps the purr and skips the movement.
                if !self.reduced_motion {
                    self.motion.react(Reaction::Affection, now);
                }
                if self.cat_sounds {
                    crate::sound::play(crate::sound::Sound::Purr);
                }
            }
            Sense::Duck if own => self.motion.react(Reaction::Duck, now),
            Sense::Typing if own => self.motion.react(Reaction::Perk, now),
            _ => {}
        }
    }

    fn menu(&mut self) {
        const OPEN: usize = 1;
        const FOLLOW: usize = 2;
        const HIDE: usize = 3;
        const QUIT: usize = 4;
        const RESET: usize = 5;
        const QUIET: usize = 6;
        const ROAM: usize = 7;
        const QUIP: usize = 8;
        const LYRICS: usize = 9;
        const SCRITCH: usize = 10;
        const TRICK: usize = 11;
        const SIZE: usize = 20;
        const STYLE: usize = 30;
        const SCENE: usize = 40;
        const FOCUS: usize = 50;
        const COSTUME: usize = 60;
        const BUBBLE_WIDTH: usize = 80;
        const TEXT_SIZE: usize = 90;
        const TYPEFACE: usize = 100;
        let scenes = Scene::CHOICES;
        let focus = [("15 minutes", 15), ("25 minutes", 25), ("50 minutes", 50), ("End focus", 0)];
        unsafe {
            let menu = CreatePopupMenu();
            let add = |m, id, label: &str, checked| {
                AppendMenuW(m, MF_STRING | if checked { MF_CHECKED } else { 0 }, id, wide(label).as_ptr());
            };
            let submenu = |parent, label: &str| {
                let child = CreatePopupMenu();
                AppendMenuW(parent, MF_POPUP | MF_STRING, child as usize, wide(label).as_ptr());
                child
            };
            add(menu, OPEN, "Open Nyxie", false);
            let play = submenu(menu, "Play with Nyxie");
            add(play, SCRITCH, "Head scritch", false);
            add(play, TRICK, "Costume trick", false);
            for (index, (label, _)) in scenes.iter().enumerate() {
                add(play, SCENE + index, label, false);
            }
            add(play, QUIP, "Nyxie quip", false);
            let styles = submenu(menu, "Notch style");
            for (index, (style, label)) in Style::CHOICES.iter().enumerate() {
                add(styles, STYLE + index, label, self.prefs.style == *style);
            }
            let costumes = submenu(menu, "Costumes");
            for (index, (costume, _, label)) in Costume::CHOICES.iter().enumerate() {
                add(costumes, COSTUME + index, label, self.prefs.look.costume == *costume);
            }
            let bubble = submenu(menu, "Speech bubble");
            let widths = submenu(bubble, "Bubble width");
            let text_sizes = submenu(bubble, "Text size");
            let fonts = submenu(bubble, "Typeface");
            for (index, (width, label)) in BubbleSize::CHOICES.iter().enumerate() {
                add(widths, BUBBLE_WIDTH + index, label, self.prefs.look.bubble_size == *width);
            }
            for (index, (size, label)) in TextSize::CHOICES.iter().enumerate() {
                add(text_sizes, TEXT_SIZE + index, label, self.prefs.look.text_size == *size);
            }
            for (index, (font, label)) in Typeface::CHOICES.iter().enumerate() {
                add(fonts, TYPEFACE + index, label, self.prefs.look.typeface == *font);
            }
            let sizes = submenu(menu, "Pet size");
            for (index, (label, _)) in SIZES.iter().enumerate() {
                add(sizes, SIZE + index, label, self.prefs.size == index);
            }
            let clock = submenu(menu, "Focus timer");
            for (index, (label, _)) in focus.iter().enumerate() {
                add(clock, FOCUS + index, label, false);
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(menu, ROAM, "Roam around the monitor", self.prefs.roam_edge);
            add(menu, QUIET, "Tuck away between messages", self.prefs.quiet);
            add(menu, FOLLOW, "Eyes follow mouse", self.prefs.follow_mouse);
            add(menu, LYRICS, "Show lyrics", self.prefs.lyrics);
            add(menu, RESET, "Return to top centre", false);
            add(menu, HIDE, "Hide for 30 minutes", false);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(menu, QUIT, "Quit Nyxie", false);
            let (cx, cy) = cursor();
            SetForegroundWindow(self.hwnd);
            let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_TOPALIGN, cx, cy, 0, self.hwnd, std::ptr::null()) as usize;
            DestroyMenu(menu);
            match command {
                OPEN => { let _ = open_app(); }
                FOLLOW => self.prefs.follow_mouse = !self.prefs.follow_mouse,
                LYRICS => self.prefs.lyrics = !self.prefs.lyrics,
                HIDE => self.hidden_until = Some(Instant::now() + Duration::from_secs(1800)),
                QUIET => self.prefs.quiet = !self.prefs.quiet,
                ROAM => self.prefs.roam_edge = !self.prefs.roam_edge,
                QUIT => std::process::exit(0),
                QUIP => { if let Ok(mut choice) = DIALOGUE_PICK.lock() { *choice = Some(0); } }
                SCRITCH | TRICK => {
                    let reaction = if command == SCRITCH { Reaction::Affection } else { Reaction::Showtime };
                    self.motion.react(reaction, self.ms());
                    if self.cat_sounds { crate::sound::play(reaction.sound()); }
                }
                RESET => {
                    self.hop = None;
                    self.place_default();
                    self.prefs.roam_edge = false;
                    self.prefs.x = None;
                    self.prefs.y = None;
                    self.prefs.dock_center = None;
                }
                i if (SIZE..SIZE + SIZES.len()).contains(&i) => self.set_size(i - SIZE),
                i if (STYLE..STYLE + Style::CHOICES.len()).contains(&i) => self.apply_style(Style::CHOICES[i - STYLE].0),
                i if (COSTUME..COSTUME + Costume::CHOICES.len()).contains(&i) => self.apply_look(LookUpdate { costume: Some(Costume::CHOICES[i-COSTUME].0), ..Default::default() }),
                i if (BUBBLE_WIDTH..BUBBLE_WIDTH + BubbleSize::CHOICES.len()).contains(&i) => self.apply_look(LookUpdate { bubble_size: Some(BubbleSize::CHOICES[i-BUBBLE_WIDTH].0), ..Default::default() }),
                i if (TEXT_SIZE..TEXT_SIZE + TextSize::CHOICES.len()).contains(&i) => self.apply_look(LookUpdate { text_size: Some(TextSize::CHOICES[i-TEXT_SIZE].0), ..Default::default() }),
                i if (TYPEFACE..TYPEFACE + Typeface::CHOICES.len()).contains(&i) => self.apply_look(LookUpdate { typeface: Some(Typeface::CHOICES[i-TYPEFACE].0), ..Default::default() }),
                i if (SCENE..SCENE + scenes.len()).contains(&i) => self.motion.perform(scenes[i - SCENE].1),
                i if (FOCUS..FOCUS + focus.len()).contains(&i) => {
                    let minutes = focus[i - FOCUS].1;
                    std::thread::spawn(move || {
                        let _ = ureq::AgentBuilder::new().timeout(Duration::from_secs(2)).build()
                            .post("http://127.0.0.1:7777/api/focus")
                            .send_json(serde_json::json!({"minutes": minutes}));
                    });
                }
                _ => return,
            }
            self.prefs.save();
        }
    }

    fn set_size(&mut self, size: usize) {
        self.go_home();
        self.prefs.size = size;
        if let Err(error) = self.resize() { crate::log(&format!("resize Nyxie: {error}")); }
        if self.prefs.dock_center.is_some() { self.remember_dock(); }
    }

    fn apply_style(&mut self, style: Style) {
        self.go_home();
        let old_dock = self.dock();
        let monitor = self.current_monitor();
        self.prefs.style = style;
        self.reattach(old_dock, monitor);
        if self.prefs.dock_center.is_some() { self.remember_dock(); }
        if let Ok(mut current) = NOTCH_STYLE.lock() { *current = style; }
    }

    fn apply_look(&mut self, update: LookUpdate) {
        let look = &mut self.prefs.look;
        let changed_costume = update.costume.is_some_and(|costume| costume != look.costume);
        if let Some(value) = update.costume { look.costume = value; }
        if let Some(value) = update.bubble_size { look.bubble_size = value; }
        if let Some(value) = update.text_size { look.text_size = value; }
        if let Some(value) = update.typeface.filter(|font| *font != look.typeface) {
            if let Some(text) = Text::load_typeface(value) { self.text = Some(text); look.typeface = value; }
        }
        if let Ok(mut active) = LOOK.lock() { *active = *look; }
        if changed_costume && !matches!(self.voice_status.as_str(), "listening" | "thinking" | "speaking") {
            self.motion.react(Reaction::Showtime, self.ms());
        }
    }
    fn sync_feed(&mut self, feed: &Mutex<Feed>, voice_status: &str, now: f32) -> Mood {
        let mut f = feed.lock().unwrap();
        if let Some(style) = f.style.take() {
            self.apply_style(style);
            self.prefs.save();
        }
        if !f.look_updates.is_empty() {
            for update in std::mem::take(&mut f.look_updates) { self.apply_look(update); }
            self.prefs.save();
        }
        self.cat_sounds = f.cat_sounds;
        self.playful_idle = f.playful_idle;
        let unwanted = |reaction| reaction == Reaction::Startle && (self.reduced_motion || self.prefs.quiet);
        if let Some(reaction) = f.reaction.take().filter(|&reaction| !unwanted(reaction)) {
            self.motion.react(reaction, now);
        }
        if let Some(scene) = f.scene.take() {
            self.motion.perform(scene);
        }

        if f.say_seq != self.say_seq {
            self.say_seq = f.say_seq;
            if !f.say_text.is_empty() {
                let ms = f.say_ms.clamp(2500, 60_000) as f32;
                self.bubble = Some(Bubble {
                    kind: if f.say_is_notification {
                        BubbleKind::Notification
                    } else if voice_status == "listening" {
                        BubbleKind::Listening
                    } else {
                        BubbleKind::Say
                    },
                    text: f.say_text.clone(),
                    start: now,
                    until: if voice_status == "speaking" || (!f.say_is_notification && voice_status == "listening") {
                        f32::MAX
                    } else {
                        now + ms
                    },
                });
                self.temp_mood = Some((Mood::parse(&f.say_mood), now + ms.min(5000.0)));
                let face = match f.say_mood.as_str() {
                    "happy" | "excited" | "love" => Face::Happy,
                    "surprised" => Face::Surprised,
                    _ => Face::Neutral,
                };
                self.expression = Some((face, now + ms.min(5000.0)));
            }
        }

        if voice_status != self.voice_status {
            let was_listening = self.voice_status == "listening";
            let was_speaking = self.voice_status == "speaking";
            self.voice_status = voice_status.to_owned();
            self.attention.set_listening(self.voice_status == "listening", now);
            if self.voice_status == "speaking" {
                if let Some(bubble) = self
                    .bubble
                    .as_mut()
                    .filter(|bubble| matches!(bubble.kind, BubbleKind::Say | BubbleKind::Notification))
                {
                    bubble.until = f32::MAX;
                }
            } else if was_speaking {
                if let Some(bubble) = self
                    .bubble
                    .as_mut()
                    .filter(|bubble| matches!(bubble.kind, BubbleKind::Say | BubbleKind::Notification))
                {
                    let linger = (bubble.text.chars().count() as f32 * 24.0 + 1200.0)
                        .clamp(1800.0, 15_000.0);
                    bubble.until = now + linger;
                }
            }
            if self.voice_status == "listening" && !self.bubble.as_ref().is_some_and(|b| b.kind == BubbleKind::Notification && now <= b.until) {
                let text = self
                    .bubble
                    .as_ref()
                    .filter(|bubble| {
                        matches!(bubble.kind, BubbleKind::Say | BubbleKind::Listening)
                            && now <= bubble.until
                    })
                    .map(|bubble| bubble.text.clone())
                    .unwrap_or_default();
                self.bubble = Some(Bubble {
                    kind: BubbleKind::Listening,
                    text,
                    start: now,
                    until: f32::MAX,
                });
            } else if was_listening
                && self
                    .bubble
                    .as_ref()
                    .is_some_and(|b| b.kind == BubbleKind::Listening)
            {
                self.bubble.as_mut().unwrap().until = now;
            }
        }

        if f.claude != self.claude {
            self.claude = f.claude.clone();
            let claude_bubble = self
                .bubble
                .as_ref()
                .is_some_and(|x| x.kind == BubbleKind::Claude);
            match self.claude.as_str() {
                "waiting" => {
                    let what = if f.claude_project.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", f.claude_project)
                    };
                    if self
                        .bubble
                        .as_ref()
                        .is_none_or(|x| !matches!(x.kind, BubbleKind::Say | BubbleKind::Notification))
                    {
                        self.bubble = Some(Bubble {
                            kind: BubbleKind::Claude,
                            text: format!("Claude needs you{what}"),
                            start: now,
                            until: f32::MAX,
                        });
                    }
                }
                "done" => {
                    self.temp_mood = Some((Mood::Occupied, now + 2500.0));
                    if claude_bubble {
                        self.bubble.as_mut().unwrap().until = now;
                    }
                }
                _ => {
                    if claude_bubble {
                        self.bubble.as_mut().unwrap().until = now;
                    }
                }
            }
        }

        if f.playing && !f.track.is_empty() && f.track != self.last_track {
            let text = if f.artist.is_empty() {
                f.track.clone()
            } else {
                format!("{} — {}", f.track, f.artist)
            };
            if self
                .bubble
                .as_ref()
                .is_none_or(|b| matches!(b.kind, BubbleKind::Lyric | BubbleKind::Track))
            {
                self.bubble = Some(Bubble {
                    kind: BubbleKind::Track,
                    text,
                    start: now,
                    until: now + 5000.0,
                });
            }
        }
        if !f.track.is_empty() {
            self.last_track = f.track.clone();
        }

        // Lyric bubble.
        if f.lyric != self.last_lyric {
            self.last_lyric = f.lyric.clone();
            if self.prefs.lyrics
                && f.playing
                && !f.lyric.is_empty()
                && self.bubble.as_ref().is_none_or(|b| {
                    b.kind == BubbleKind::Lyric
                        || (b.kind == BubbleKind::Track && now - b.start > 2500.0)
                })
            {
                let ms = if f.line_ms > 0 {
                    f.line_ms as f32
                } else {
                    4000.0
                };
                self.bubble = Some(Bubble {
                    kind: BubbleKind::Lyric,
                    text: f.lyric.clone(),
                    start: now,
                    until: now + ms.clamp(1500.0, 9000.0),
                });
            }
        }
        // Mood priority: temporary > dragging > Claude > music > activity.
        if self.dragging {
            return Mood::Occupied;
        }
        if let Some((m, until)) = self.temp_mood {
            if now < until {
                return m;
            }
            self.temp_mood = None;
        }
        if matches!(self.claude.as_str(), "waiting" | "working") {
            return Mood::Occupied;
        }
        if f.playing {
            return Mood::Occupied;
        }
        Mood::parse(&f.mood)
    }

    /// Grow/shrink the talking bar toward the current bubble's size.
    fn update_bar(&mut self, now: f32, dt: f32) {
        let s = self.scale;
        let text_px = self.prefs.look.text_size.px() * s;
        let room = self.current_monitor();
        let available_height = (room.bottom - room.top) as f32 - self.body_size().1 - 80.0 * s;
        let line_limit = ((available_height / (text_px * 1.3)) as usize).clamp(1, 28);
        let (visible_left, visible_right) = self.visible_x_bounds();
        let visible_width = visible_right - visible_left;
        let (min_width, max_width) = self.prefs.look.bubble_size.widths();
        let max_width = visible_width.min(max_width * s);
        let min_width = (min_width * s).min(max_width);
        let quiet_skip = self.prefs.quiet
            && self
                .bubble
                .as_ref()
                .is_some_and(|b| matches!(b.kind, BubbleKind::Lyric | BubbleKind::Track));
        let live_text = match self.voice_status.as_str() {
            "listening" if !self.voice_partial.is_empty() => Some((self.voice_partial.clone(), BubbleKind::Listening)),
            "thinking" if !self.voice_partial.is_empty() => Some((format!("Heard: {}", self.voice_partial), BubbleKind::Heard)),
            _ => None,
        };
        let on = live_text.is_some() || (!quiet_skip && self.bubble.as_ref().is_some_and(|b| now <= b.until));
        if !on && self.bar_h < 1.0 {
            self.bubble = None;
        }
        let (tw, th) = if on {
            let (text, kind, start) = if let Some((text, kind)) = live_text {
                (text, kind, now)
            } else {
                let b = self.bubble.as_ref().unwrap();
                (b.text.clone(), b.kind, b.start)
            };
            if kind == BubbleKind::Listening {
                self.bar_kind = kind;
                self.bar_start = start;
                self.bar_px = text_px;
                if text.is_empty() {
                    self.bar_lines.clear();
                    (120.0 * s, 46.0 * s)
                } else if let Some(t) = self.text.as_mut() {
                    let px = self.bar_px;
                    let lines = t.wrap(&text, px, (max_width - 56.0 * s).max(64.0 * s), line_limit);
                    let tw = lines.iter().map(|l| t.width(l, px)).fold(0.0, f32::max);
                    let lh = px * 1.3;
                    self.bar_lines = lines;
                    (
                        ((tw + 56.0 * s).max(min_width)).min(max_width),
                        self.bar_lines.len() as f32 * lh + 64.0 * s,
                    )
                } else {
                    self.bar_lines.clear();
                    (120.0 * s, 46.0 * s)
                }
            } else {
                let px = text_px;
                let icon = if matches!(kind, BubbleKind::Say | BubbleKind::Notification | BubbleKind::Heard) {
                    0.0
                } else {
                    28.0 * s
                };
                let mut size = (NOTCH_W * s, 0.0);
                if let Some(t) = self.text.as_mut() {
                    let lines = t.wrap(&text, px, (max_width - 56.0 * s - icon).max(64.0 * s), line_limit);
                    let tw = lines.iter().map(|l| t.width(l, px)).fold(0.0, f32::max);
                    let lh = px * 1.3;
                    size = (
                        ((tw + icon + 56.0 * s).max(min_width)).min(max_width),
                        lines.len() as f32 * lh + 26.0 * s + self.notification_dots_height(kind),
                    );
                    self.bar_lines = lines;
                }
                self.bar_kind = kind;
                self.bar_start = start;
                self.bar_px = px;
                size
            }
        } else {
            (NOTCH_W * s, 0.0)
        };
        let tau = if on { 95.0 } else { 120.0 };
        self.bar_w = approach(self.bar_w, tw, dt, tau).min(visible_width);
        self.bar_x = visible_left + (visible_width - self.bar_w) / 2.0;
        self.bar_h = approach(self.bar_h, th, dt, tau);
        self.bubble_a = approach(
            self.bubble_a,
            if on { 1.0 } else { 0.0 },
            dt,
            if on { 160.0 } else { 50.0 },
        );
        if self.bar_h < 0.5 && !on {
            self.bar_h = 0.0;
            self.bar_lines.clear();
        }
    }

    fn frame(&mut self, feed: &Mutex<Feed>, shared: &crate::server::SharedRef, dt: f32) -> Result<(), String> {
        let now = self.ms();
        self.resize()?;
        self.handle_input(now);

        let voice_status = if let Ok(sh) = shared.try_lock() {
            self.voice_partial.clone_from(&sh.live.voice_partial);
            sh.live.voice_status.clone()
        } else {
            self.voice_status.clone()
        };
        let mood = self.sync_feed(feed, &voice_status, now);
        self.update_bar(now, dt);

        // Hover + gaze.
        let c = cursor();
        if c != self.pointer.0 || self.pressed.is_some() {
            self.pointer = (c, now);
        }
        let hovering = self.hit(c.0, c.1) || self.pressed.is_some();
        self.update_edge_hover(c, hovering);
        let hover_scale = hovering && !self.prefs.quiet && !self.reduced_motion;
        self.hover = approach(self.hover, if hover_scale { 1.0 } else { 0.0 }, dt, 90.0);
        self.squash = approach(
            self.squash,
            if self.pressed.is_some() && !self.dragging {
                0.6
            } else {
                0.0
            },
            dt,
            70.0,
        );
        let speaking = self.voice_status == "speaking" || self.bubble.as_ref().is_some_and(|b| {
            now <= b.until && matches!(b.kind, BubbleKind::Say | BubbleKind::Notification | BubbleKind::Claude)
        });
        let attention = self.attention.active(now);
        let show = !self.prefs.quiet || attention || speaking || self.edge_hover
            || self.pressed.is_some() || self.motion.scene_active() || self.motion.reacting(now)
            || self.voice_status == "thinking" || self.claude == "waiting";
        let target = if show { 1.0 } else { 0.0 };
        self.appear = if self.reduced_motion || (self.appear - target).abs() < 0.005 {
            target
        } else {
            approach(self.appear, target, dt, 70.0)
        };
        let interrupts_scene = attention || speaking || self.dragging || self.fs_hidden
            || self.hidden_until.is_some() || self.claude == "waiting"
            || matches!(self.voice_status.as_str(), "listening" | "thinking" | "speaking");
        let can_greet = hovering && self.appear > 0.96 && !self.in_bar(c.0, c.1)
            && self.pressed.is_none() && !interrupts_scene && !self.reduced_motion && self.playful_idle;
        if can_greet {
            let (entered, greeted) = self.hover_visit.get_or_insert((now, false));
            if !*greeted && now - *entered >= 700.0 && !self.motion.scene_active()
                && !self.motion.is_peeking(now) && !self.motion.reacting(now) && mood != Mood::Sleepy
            {
                *greeted = true;
                self.motion.react(Reaction::SlowBlink, now);
            }
        } else {
            self.hover_visit = None;
        }
        self.notice(now, c, interrupts_scene);
        // She plays while the user works or listens to music too, but not while they are away.
        let ambient = self.playful_idle && !self.prefs.quiet && !hovering
            && !self.reduced_motion && mood != Mood::Sleepy;
        // Nobody is watching, or the user changed how she moves: skip the walk home.
        if self.fs_hidden || self.hidden_until.is_some() || self.prefs.quiet || self.prefs.roam_edge || mood == Mood::Sleepy {
            self.go_home();
        }
        if interrupts_scene {
            if let Some(hop) = self.hop.as_mut() {
                hop.back_at = hop.back_at.min(now);
            }
        }
        let hop_walking = self.follow_hop(now);
        let can_stroll = !self.prefs.roam_edge && self.hop.is_none();
        self.motion.update_life(now, interrupts_scene, ambient && !hop_walking, self.night, can_stroll);
        // Not while the user has just been using the mouse.
        if let Some(way) = self.motion.take_stroll().filter(|_| can_stroll && now - self.pointer.1 >= 5000.0) {
            let home = self.anchor();
            let work = work_area_at(home.0.round() as i32, home.1.round() as i32);
            let far = hop_target(home, self.body_size(), work, HOP_REACH * self.scale, way, (c.0 as f32, c.1 as f32));
            self.hop = far.map(|far| Hop { home, far, back_at: f32::INFINITY });
        }
        let roaming = self.prefs.roam_edge && mood == Mood::Idle;
        let walking = (roaming || hop_walking) && !self.prefs.quiet && !hovering
            && !self.dragging && !speaking && !self.motion.is_peeking(now) && !self.motion.reacting(now)
            && !self.motion.scene_active();
        self.motion.update(now, mood == Mood::Sleepy, walking, attention || speaking);
        self.advance_roaming(dt, now);

        let g = self.geo();
        let (mut gx, mut gy) = (0.0, 0.0);
        if self.prefs.follow_mouse {
            let (dx, dy) = (c.0 as f32 - self.x as f32 - g.face.0, c.1 as f32 - self.y as f32 - g.face.1);
            let distance = dx.hypot(dy).max(100.0 * self.scale);
            gx = dx / distance;
            gy = dy / distance;
        }
        self.gaze.0 = approach(self.gaze.0, gx, dt, 110.0);
        self.gaze.1 = approach(self.gaze.1, gy, dt, 110.0);

        // Visibility: manual hide, fullscreen apps. Re-assert topmost now and then.
        if now - self.last_checks > 1000.0 {
            self.last_checks = now;
            self.fs_hidden = fullscreen_app_active(self.hwnd);
            self.night = !(5..23).contains(&crate::win::local_hour_and_day().0);
            // A monitor can be unplugged or resized: drop the cached rectangle.
            if !self.dragging {
                let (x, y) = self.anchor();
                self.roam_monitor = Some(monitor_at(x.round() as i32, y.round() as i32));
            }
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        if self.hidden_until.is_some_and(|t| Instant::now() >= t) {
            self.hidden_until = None;
        }
        let visible = !self.fs_hidden && self.hidden_until.is_none();
        let busy = !visible || self.prefs.quiet || self.dragging || self.bubble.is_some()
            || matches!(self.voice_status.as_str(), "listening" | "thinking" | "speaking");
        if let Ok(mut feed) = feed.lock() { feed.busy = busy; }
        let was_visible = self.alpha * 255.0 >= 0.5;
        self.alpha = approach(self.alpha, if visible { 1.0 } else { 0.0 }, dt, 110.0);

        let a = (self.alpha * 255.0).round() as u8;
        if a == 0 {
            self.drawn = None;
            if was_visible {
                self.surface.present(self.hwnd, &self.canvas, self.x, self.y, 0);
            }
            return Ok(());
        }
        // Nothing moved since the last present: leave the layered window as it is.
        let still = self.still(now, speaking).filter(|_| a == 255);
        if still.is_some() && still == self.drawn {
            return Ok(());
        }
        self.drawn = still;
        self.render(now, speaking);
        self.surface
            .present(self.hwnd, &self.canvas, self.x, self.y, a);
        Ok(())
    }

    // ------------------------------------------------------------ drawing

    fn appearance(&self, now: f32, speaking: bool) -> Appearance {
        let face = self.expression.filter(|(_, until)| now < *until).map_or(Face::Neutral, |(face, _)| face);
        Appearance { gaze: self.gaze, speaking, reduced_motion: self.reduced_motion, costume: self.prefs.look.costume, face }
    }

    /// `None` while anything besides the sitting cat is animating.
    fn still(&self, now: f32, speaking: bool) -> Option<Still> {
        let busy = self.bubble.is_some() || self.bar_h >= 1.0 || self.dragging || self.pressed.is_some()
            || self.hover > 0.01 || self.squash > 0.01 || matches!(self.claude.as_str(), "working" | "waiting");
        if busy {
            return None;
        }
        let frame = self.motion.still(now, &self.attention, self.appearance(now, speaking))?;
        let g = self.geo();
        let (dx, dy) = self.edge_alignment_offset();
        Some(Still {
            frame,
            window: [self.x, self.y, self.w, self.h],
            placed: [g.body.0, g.body.1, g.k, self.scale, dx, dy].map(f32::to_bits),
            style: self.prefs.style,
            costume: self.prefs.look.costume,
        })
    }

    fn render(&mut self, now: f32, speaking: bool) {
        let s = self.scale;
        let mut g = self.geo();
        let (edge_dx, edge_dy) = self.edge_alignment_offset();
        g.body.0 += edge_dx;
        g.body.1 += edge_dy;
        g.face.0 += edge_dx;
        g.face.1 += edge_dy;
        self.canvas.fill(Color::TRANSPARENT);
        self.layer.fill(Color::TRANSPARENT);
        let (bx, by, bw, bh) = g.body;
        let (rx, rw, rh) = g.bar;
        let style = self.prefs.style;
        let pixel = style == Style::Pixel;
        let (_, _, radius) = style.geometry();
        let body_path = notch::outline(g.body, self.dock().corners(radius * s), style);
        if let Some(path) = &body_path {
            fill(&mut self.canvas, path, style.color());
        }
        if rh > 1.0 {
            let radius = if pixel { 12.0 } else { 20.0 } * s;
            if let Some(path) = notch::outline((rx, g.bar_y, rw, rh), [radius; 4], style) {
                fill(&mut self.canvas, &path, style.color());
            }
        }
        let appearance = self.appearance(now, speaking);
        self.motion.draw(&mut self.layer, g.face, FIT * g.k, now, &self.attention, appearance);
        if let Some(path) = &body_path {
            composite_mascot(&mut self.canvas, &mut self.layer, path, g.body, style, s);
        }
        if self.prefs.look.costume != Costume::None {
            let cx = bx + bw * 0.5;
            let mark_y = by + 9.0 * s;
            line(&mut self.canvas, cx - 7.0*s, mark_y, cx + 7.0*s, mark_y, 1.6*s, self.prefs.look.costume.accent());
        }
        self.draw_claude_badge(now, bx + bw - 20.0 * s, by + bh * 0.48);
        self.draw_bar_text(now, &g);
    }

    fn draw_claude_badge(&mut self, now: f32, cx: f32, cy: f32) {
        let st = self.claude.as_str();
        if st != "working" && st != "waiting" {
            return;
        }
        let s = self.scale;
        let waiting = st == "waiting";
        let pulse = if waiting {
            0.5 + 0.5 * (now / 200.0).sin()
        } else {
            0.0
        };
        let r = (if waiting { 6.0 + 2.5 * pulse } else { 5.5 }) * s;
        let spin = now / if waiting { 700.0 } else { 260.0 };
        asterisk(&mut self.canvas, cx, cy, r, spin, 2.0 * s);
    }

    fn draw_bar_text(&mut self, now: f32, g: &Geo) {
        let (rx, rw, rh) = g.bar;
        if rh < 4.0 {
            return;
        }
        let s = self.scale;
        if self.bar_kind == BubbleKind::Listening {
            let center = rx + rw / 2.0;
            let px = self.bar_px;
            let lh = px * 1.3;
            let lines = self.bar_lines.clone();
            if !lines.is_empty() {
                let y0 = g.bar_y + (rh - lines.len() as f32 * lh - 32.0 * s) / 2.0;
                if let Some(t) = self.text.as_mut() {
                    for (index, line) in lines.iter().enumerate() {
                        let x = rx + (rw - t.width(line, px)) / 2.0;
                        t.draw(
                            &mut self.canvas,
                            line,
                            x,
                            y0 + lh * index as f32 + px,
                            px,
                            [255, 255, 255, (255.0 * self.bubble_a) as u8],
                        );
                    }
                }
            }
            let y = g.bar_y + if lines.is_empty() {
                rh / 2.0
            } else {
                rh - 18.0 * s
            };
            if self.voice_status == "listening" { self.draw_listening_dots(center, y, now); }
            return;
        }
        if self.bar_lines.is_empty() {
            return;
        }
        // Text fades in once the bar has mostly grown, and out as it shrinks.
        let dots_height = self.notification_dots_height(self.bar_kind);
        let full = self.bar_lines.len() as f32 * self.bar_px * 1.3 + 26.0 * s + dots_height;
        let grown = ((rh / full - 0.55) / 0.45).clamp(0.0, 1.0);
        let a = self.bubble_a.min(grown);
        if a < 0.02 {
            return;
        }
        let px = self.bar_px;
        let lh = px * 1.3;
        let kind = self.bar_kind;
        let icon = if matches!(kind, BubbleKind::Say | BubbleKind::Notification | BubbleKind::Heard) {
            0.0
        } else {
            28.0 * s
        };
        let lines = self.bar_lines.clone();
        let Some(t) = self.text.as_mut() else { return };
        let widest = lines.iter().map(|l| t.width(l, px)).fold(0.0, f32::max);
        let x0 = (rx + (rw - widest - icon) / 2.0).max(rx + 20.0 * s);
        let y0 = g.bar_y + (rh - dots_height - lines.len() as f32 * lh) / 2.0;

        let total: usize = lines.iter().map(|l| l.chars().count()).sum();
        let shown = match kind {
            BubbleKind::Say | BubbleKind::Notification | BubbleKind::Claude => {
                (((now - self.bar_start) / 22.0) as usize).min(total)
            }
            _ => total,
        };
        let mut left = shown;
        for (i, l) in lines.iter().enumerate() {
            if left == 0 {
                break;
            }
            let n = l.chars().count().min(left);
            left -= n;
            let part: String = l.chars().take(n).collect();
            let lx = x0 + icon + (widest - t.width(l, px)) / 2.0;
            let ly = y0 + lh * i as f32 + px;
            t.draw(
                &mut self.canvas,
                &part,
                lx,
                ly,
                px,
                [255, 255, 255, (255.0 * a) as u8],
            );
        }

        // Icon to the left of the text.
        let iy = g.bar_y + rh / 2.0;
        let ix = x0 + 9.0 * s;
        match kind {
            BubbleKind::Listening => {}
            BubbleKind::Lyric | BubbleKind::Track => {
                for i in 0..3 {
                    let ph = now / 180.0 + i as f32 * 1.9;
                    let hh = (4.0 + 5.0 * ph.sin().abs()) * s;
                    let x = ix - 6.0 * s + i as f32 * 6.0 * s;
                    let mut c = Color::from_rgba8(255, 196, 0, 255);
                    c.apply_opacity(a);
                    line(&mut self.canvas, x, iy - hh, x, iy + hh, 3.2 * s, c);
                }
            }
            BubbleKind::Claude => asterisk(&mut self.canvas, ix, iy, 7.0 * s, now / 700.0, 2.2 * s),
            BubbleKind::Notification if dots_height > 0.0 => self.draw_listening_dots(rx + rw * 0.5, g.bar_y + rh - 17.0 * s, now),
            BubbleKind::Say | BubbleKind::Notification | BubbleKind::Heard => {}
        }
    }

    fn notification_dots_height(&self, kind: BubbleKind) -> f32 {
        if kind == BubbleKind::Notification && self.voice_status == "listening" { 30.0 * self.scale } else { 0.0 }
    }

    fn draw_listening_dots(&mut self, x: f32, y: f32, now: f32) {
        let s = self.scale;
        for index in 0..3 {
            let phase = (now / 260.0 + index as f32 * 0.7).sin() * 0.5 + 0.5;
            let radius = (4.0 + phase * 2.0) * s;
            let color = Color::from_rgba8(185, 255, 0, (120.0 + phase * 135.0) as u8);
            let x = x + (index as f32 - 1.0) * 20.0 * s;
            if let Some(path) = PathBuilder::from_circle(x, y, radius) {
                fill(&mut self.canvas, &path, color);
            }
        }
    }
}

fn run(feed: Arc<Mutex<Feed>>, shared: &crate::server::SharedRef, request_microphone: bool) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("NyxieDeskPet");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("Nyxie").as_ptr(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowEx failed".into());
        }
        enable_dark_menus(hwnd);

        let prefs = Prefs::load();
        if let Ok(mut current) = NOTCH_STYLE.lock() { *current = prefs.style; }
        if let Ok(mut current) = LOOK.lock() { *current = prefs.look; }
        std::thread::spawn(crate::pet_rig::warm);
        let mut pet = Pet::new(hwnd, prefs.clone())?;
        if pet.text.is_none() {
            crate::log("overlay: no system font found, speech disabled");
        }
        pet.resize()?;
        if let Some((x, y)) = prefs.dock_center {
            pet.move_to_anchor(x, y);
            pet.snap_to_perimeter(monitor_at(x.round() as i32, y.round() as i32));
        } else if let Some(x) = prefs.x {
            pet.x = x;
            pet.y = prefs.y.unwrap_or(0) + (pet.body_size().1 as i32 - pet.h) / 2;
            pet.snap_to_perimeter(pet.current_monitor());
            pet.remember_dock();
            pet.prefs.save();
        } else {
            pet.place_default();
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        crate::log("overlay up");
        if request_microphone {
            match crate::voice::request_microphone_access_async() {
                Ok(()) => crate::log(
                    "Windows microphone permission request started from the Nyxie UI thread.",
                ),
                Err(e) => crate::log(&format!(
                    "Windows microphone permission request could not start: {e}"
                )),
            }
        }

        let mut last = Instant::now();
        let mut msg: MSG = std::mem::zeroed();
        loop {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let dt = last.elapsed().as_secs_f32() * 1000.0;
            let frame_ms = if pet.pressed.is_some() || (pet.prefs.roam_edge && !pet.prefs.quiet) {
                14.0
            } else if pet.bubble.is_some() || pet.hover > 0.05 {
                31.0
            } else if pet.motion.scene_active() || pet.hop.is_some() {
                // She plays often now: 15 frames a second keeps the CPU cost down.
                66.0
            } else {
                41.0
            };
            if dt >= frame_ms {
                last = Instant::now();
                pet.frame(&feed, shared, dt.min(100.0))?;
            }
            if pet.alpha < 0.005 && (pet.fs_hidden || pet.hidden_until.is_some()) {
                std::thread::sleep(Duration::from_millis(150));
            } else if DwmFlush() != 0 {
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }
}

fn reduced_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION, 0, (&mut enabled as *mut i32).cast(), 0,
        );
    }
    enabled == 0
}

/// Render the same sprite at the configured notch dimensions without starting voice services.
pub fn preview_motion(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};

    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let prefs = Prefs::load();
    let mut dpi = unsafe { GetDpiForSystem() };
    let mut dpi_y = dpi;
    unsafe {
        if let (Some(x), Some(y)) = (prefs.x, prefs.y) {
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        }
    }
    let scale = dpi.max(96) as f32 / 96.0 * SIZES[prefs.size.min(SIZES.len() - 1)].1;
    let (width, height, _) = prefs.style.geometry();
    let (w, h) = (width * scale, height * scale);
    let size = FIT * (w / 330.0).min(h / 181.0);
    let center = (w * 0.5, h * 0.5 + 2.0 * scale);
    let reduced_motion = reduced_motion();
    // NYXIE_PREVIEW_COSTUME=storm_sailor renders the scenes dressed, without changing settings.
    let preview_costume = std::env::var("NYXIE_PREVIEW_COSTUME").ok()
        .and_then(|wanted| Costume::CHOICES.into_iter().find(|(_, key, _)| *key == wanted).map(|(costume, ..)| costume));

    std::fs::create_dir_all(dir)?;
    preview_notches(&dir.join("notch-gallery.png"))?;
    preview_costumes(&dir.join("costume-gallery.png"), false)?;
    preview_costumes(&dir.join("costume-tricks.png"), true)?;
    for (costume, key, _) in Costume::CHOICES.into_iter().skip(1) {
        let mut sheet = crate::pet_motion::pose_sheet(costume);
        crate::pet_fx::finish_mascot(&mut sheet, 1.0);
        sheet.save_png(dir.join(format!("poses-{key}.png")))?;
    }
    preview_gaze(&dir.join("gaze-preview.png"))?;
    preview_rig(&dir.join("rig-sheet.png"))?;

    for (scene, frames) in [
        ("attention", 84), ("sleep", 67), ("walk", 74), ("peek", 57), ("speech", 57),
        ("idle", 300), ("curious", 32), ("slow-blink", 32), ("celebrate", 32), ("alert", 32), ("yawn", 32),
        ("big-stretch", 74), ("loaf", 232), ("toy-hunt", 112), ("paw-wash", 112), ("box-ambush", 112),
        ("head-scritch", 32), ("duck", 36), ("perk-up", 36), ("startle", 34), ("costume-trick", 38), ("catnap", 155), ("watch-a-butterfly", 92),
    ] {
        let action = scene.replace('-', " ");
        let dir = dir.join(scene);
        std::fs::create_dir_all(&dir)?;
        let mut attention = Attention::default();
        let mut motion = Motion::default();
        let mut walk_x = -29.0 * scale;
        for frame in 0..frames {
            let now = frame as f32 * 40.0;
            attention.set_listening(scene == "attention" && (1200.0..2520.0).contains(&now), now);
            let sleepy = scene == "sleep" && (400.0..1920.0).contains(&now);
            let walking = scene == "walk" && (400.0..2000.0).contains(&now);
            if scene == "peek" && frame == 10 {
                motion.start_peek(now);
            }
            if frame == 6 {
                if let Some(scene) = Scene::named(&action) {
                    motion.perform(scene);
                }
                if let Some(reaction) = Reaction::named(&action) {
                    motion.react(reaction, now);
                }
            }
            let speaking = scene == "speech" && (400.0..1920.0).contains(&now);
            motion.update_life(now, false, false, false, false);
            motion.update(now, sleepy, walking, attention.active(now) || speaking);
            let mut canvas = Pixmap::new(w.ceil() as u32, h.ceil() as u32)
                .ok_or("invalid preview dimensions")?;
            canvas.fill(Color::from_rgba8(0, 0, 0, 255));
            let mut center = center;
            if scene == "walk" {
                if motion.advancing(now) {
                    walk_x += 0.044 * 40.0;
                }
                center.0 += walk_x;
            }
            motion.draw(
                &mut canvas,
                center,
                size,
                now,
                &attention,
                Appearance { gaze: (0.0, 0.0), speaking, reduced_motion, costume: preview_costume.unwrap_or(prefs.look.costume), face: Face::Neutral },
            );
            canvas.save_png(dir.join(format!("frame-{frame:03}.png")))?;
        }
    }
    println!("Nyxie sprite canvas: {size:.1} px in a {w:.0} x {h:.0} px notch");
    Ok(())
}

fn preview_notches(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut gallery = Pixmap::new(1164, 858).ok_or("invalid gallery dimensions")?;
    gallery.fill(Color::from_rgba8(18, 21, 17, 255));
    let mut text = Text::load();
    let ink = [214, 224, 207, 255];
    let accent = [183, 253, 49, 255];
    if let Some(text) = text.as_mut() {
        text.draw(&mut gallery, "Nyxie / Desktop frames", 28.0, 19.0, 25.0, accent);
    }
    const W: u32 = 248;
    const H: u32 = 140;
    let positions = [
        ("Top", [true, false, false, false]),
        ("Right", [false, true, false, false]),
        ("Bottom", [false, false, true, false]),
        ("Left", [false, false, false, true]),
        ("Corner", [true, true, false, false]),
    ];
    for (column, (style, label)) in Style::CHOICES.into_iter().enumerate() {
        let tile_x = 92 + column as i32 * 264;
        if let Some(text) = text.as_mut() { text.draw(&mut gallery, label, tile_x as f32, 61.0, 19.0, ink); }
        let (w, h, r) = style.geometry();
        for (row, (edge, flags)) in positions.into_iter().enumerate() {
            let tile_y = 91 + row as i32 * 150;
            if column == 0 {
                if let Some(text) = text.as_mut() { text.draw(&mut gallery, edge, 28.0, tile_y as f32 + 59.0, 16.0, ink); }
            }
            let [top, right, bottom, left] = flags;
            let x = if left { 0.0 } else if right { W as f32 - w } else { (W as f32 - w) * 0.5 };
            let y = if top { 0.0 } else if bottom { H as f32 - h } else { (H as f32 - h) * 0.5 };
            let body = (x, y, w, h);
            let dock = Dock::from_gaps([y, W as f32 - x - w, H as f32 - y - h, x], 1.0);
            let outline = notch::outline(body, dock.corners(r), style).ok_or("invalid notch")?;
            let mut monitor = Pixmap::new(W, H).ok_or("invalid monitor dimensions")?;
            let mut layer = Pixmap::new(W, H).ok_or("invalid mascot dimensions")?;
            monitor.fill(Color::from_rgba8(56, 69, 52, 255));
            fill(&mut monitor, &outline, style.color());
            Motion::default().draw(
                &mut layer,
                (x + w * 0.5, y + h * 0.5 + 2.0),
                FIT * (w / 330.0).min(h / 181.0),
                1400.0,
                &Attention::default(),
                Appearance { gaze: (0.0, 0.0), speaking: false, reduced_motion: true, costume: Costume::None, face: Face::Neutral },
            );
            composite_mascot(&mut monitor, &mut layer, &outline, body, style, 1.0);
            gallery.draw_pixmap(tile_x, tile_y, monitor.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
    gallery.save_png(path)?;
    Ok(())
}

pub fn costume_preview(costume: Costume) -> Pixmap {
    let mut tile = Pixmap::new(148, 132).unwrap();
    Motion::default().draw(
        &mut tile, (74.0, 65.0), 126.0, 0.0, &Attention::default(),
        Appearance { gaze: (0.0, 0.0), speaking: false, reduced_motion: true, costume, face: Face::Neutral },
    );
    crate::pet_fx::finish_mascot(&mut tile, 1.0);
    tile
}

fn preview_costumes(path: &std::path::Path, showtime: bool) -> Result<(), Box<dyn std::error::Error>> {
    let mut gallery = Pixmap::new(890, 374).ok_or("invalid gallery dimensions")?;
    gallery.fill(Color::from_rgba8(18, 21, 17, 255));
    let mut text = Text::load();
    for (index, (costume, _, _)) in Costume::CHOICES.into_iter().enumerate() {
        let x = 20 + (index % 5) as i32 * 174;
        let y = 23 + (index / 5) as i32 * 173;
        let frame = notch::outline((x as f32, y as f32, 154.0, 134.0), [12.0; 4], Style::Chisel).unwrap();
        fill(&mut gallery, &frame, Color::from_rgba8(31, 35, 32, 255));
        let image = if showtime {
            let mut tile = Pixmap::new(148, 132).unwrap();
            let mut motion = Motion::default();
            motion.react(Reaction::Showtime, 0.0);
            motion.draw(&mut tile, (74.0, 65.0), 116.0, 370.0, &Attention::default(),
                Appearance { gaze: (0.0, 0.0), speaking: false, reduced_motion: false, costume, face: Face::Neutral });
            tile
        } else { costume_preview(costume) };
        gallery.draw_pixmap(x+3, y+1, image.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        if let Some(text) = text.as_mut() {
            let label = costume.label();
            let left = x as f32 + (154.0 - text.width(label, 16.0)) * 0.5;
            text.draw(&mut gallery, label, left, y as f32 + 155.0, 16.0, [228, 234, 225, 255]);
        }
    }
    gallery.save_png(path)?;
    Ok(())
}

/// Each rig motion at its extreme, large enough to check the joints.
fn preview_rig(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use crate::pet_rig::Pose;
    let rest = Pose::default();
    let poses = [
        rest,
        Pose { blink: true, ..rest },
        Pose { face: Face::Surprised, ..rest },
        Pose { face: Face::Happy, ..rest },
        Pose { tail: 7, ears: [-9, 0], ..rest },
        Pose { tail: -7, ears: [0, 9], ..rest },
        Pose { paws: [26, 0], talk: 4, ..rest },
        Pose { lift: 16, gaze: [4, 4], ..rest },
    ];
    let mut sheet = Pixmap::new(4 * 384, 2 * 384).ok_or("invalid rig preview dimensions")?;
    for (index, pose) in poses.into_iter().enumerate() {
        let offset = Transform::from_translate((index % 4) as f32 * 384.0, (index / 4) as f32 * 384.0);
        crate::pet_rig::draw(&mut sheet, offset, pose, None, 1.0);
    }
    crate::pet_fx::finish_mascot(&mut sheet, 2.0);
    let mut backdrop = Pixmap::new(sheet.width(), sheet.height()).ok_or("invalid rig preview dimensions")?;
    backdrop.fill(Color::from_rgba8(0, 0, 0, 255));
    backdrop.draw_pixmap(0, 0, sheet.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    backdrop.save_png(path)?;
    Ok(())
}

fn preview_gaze(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut gallery = Pixmap::new(624, 220).ok_or("invalid gaze preview dimensions")?;
    gallery.fill(Color::from_rgba8(39, 47, 40, 255));
    let mut text = Text::load();
    for (index, (label, direction)) in [("Left", -1.0), ("Centre", 0.0), ("Right", 1.0)].into_iter().enumerate() {
        let x = 104.0 + index as f32 * 208.0;
        Motion::default().draw(&mut gallery, (x, 93.0), 196.0, 0.0, &Attention::default(),
            Appearance { gaze: (direction, 0.0), speaking: false, reduced_motion: false, costume: Costume::None, face: Face::Neutral });
        if let Some(text) = text.as_mut() {
            let width = text.width(label, 16.0);
            text.draw(&mut gallery, label, x - width / 2.0, 199.0, 16.0, [224, 234, 223, 255]);
        }
    }
    gallery.save_png(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn strolls_stay_in_the_work_area_and_away_from_the_pointer() {
        let body = (200.0, 120.0);
        let far = (900.0, 900.0);
        assert_eq!(hop_target((900.0, 60.0), body, WORK, 150.0, 1.0, far), Some(1050.0));
        // Against the right end she goes the other way instead.
        assert_eq!(hop_target((1820.0, 60.0), body, WORK, 150.0, 1.0, far), Some(1670.0));
        // Over the taskbar, on a side edge or floating: stay put.
        assert_eq!(hop_target((900.0, 1020.0), body, WORK, 150.0, 1.0, (0.0, 0.0)), None);
        assert_eq!(hop_target((100.0, 500.0), body, WORK, 150.0, 1.0, far), None);
        // The pointer by the path blocks that direction only.
        assert_eq!(hop_target((900.0, 60.0), body, WORK, 150.0, 1.0, (1200.0, 80.0)), Some(750.0));
        assert_eq!(hop_target((900.0, 60.0), body, WORK, 150.0, 1.0, (900.0, 80.0)), None);
    }

    #[test]
    fn a_stroll_never_moves_the_saved_spot() {
        let prefs = Prefs { roam_edge: false, ..Default::default() };
        let mut pet = Pet::new(std::ptr::null_mut(), prefs).unwrap();
        pet.resize().unwrap();
        pet.place_default();
        pet.remember_dock();
        let saved = pet.prefs.dock_center.unwrap();
        let home = pet.anchor();
        let stroll = |pet: &mut Pet| {
            pet.motion = Default::default();
            pet.hop = Some(Hop { home: pet.anchor(), far: pet.anchor().0 + 150.0, back_at: f32::INFINITY });
            for frame in 0..60 {
                let now = frame as f32 * 41.0;
                pet.motion.update(now, false, true, false);
                pet.advance_roaming(41.0, now);
            }
            assert!(pet.anchor().0 > saved.0 + 40.0, "she did not walk");
        };

        // Walking back ends exactly on the docked spot.
        stroll(&mut pet);
        pet.hop.as_mut().unwrap().back_at = 0.0;
        for frame in 60..200 {
            let now = frame as f32 * 41.0;
            if pet.follow_hop(now) {
                pet.motion.update(now, false, true, false);
                pet.advance_roaming(41.0, now);
            }
        }
        assert!(pet.hop.is_none());
        assert_eq!(pet.anchor(), home);

        stroll(&mut pet);
        pet.apply_style(Style::Pixel);
        assert!((pet.prefs.dock_center.unwrap().0 - saved.0).abs() <= 1.0);
        stroll(&mut pet);
        pet.set_size(0);
        assert!((pet.prefs.dock_center.unwrap().0 - saved.0).abs() <= 1.0);
    }
}
