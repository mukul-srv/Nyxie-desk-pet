//! Character faces for the notch: All Might, Optimus Prime (helmet), Modi (caricature).
//! Vector art on the same tiny-skia layers as the eyes, driven by the face's state:
//! blink, gaze, mood, beat and a talking amount (voice playing -> mouth / vents move).
//!
//! Units: about the size of the default eyes (x within ±80, y within -76..+70), times `k`.
//! The robot draws the same designs in firmware/src/character.cpp; keep them in step.

use tiny_skia::{BlendMode, Color, Pixmap};

use crate::face::{line, oval, poly, rrect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Character {
    AllMight,
    Prime,
    Modi,
}

impl Character {
    pub fn from_persona(p: &str) -> Option<Character> {
        match p {
            "allmight" => Some(Character::AllMight),
            "prime" => Some(Character::Prime),
            "modi" => Some(Character::Modi),
            _ => None,
        }
    }
}

/// Animation inputs, all computed by `Face`.
pub struct Anim {
    pub now: f32,
    /// 1 = eyes open, ~0 = closed (blink / sleepy)
    pub open: f32,
    pub look_x: f32,
    pub look_y: f32,
    /// 0..1 mouth open right now (talking)
    pub mouth: f32,
    /// 0..1 how much it's talking (smoothed)
    pub talk: f32,
    /// 0..1 happy / excited / laughing
    pub joy: f32,
    pub sad: f32,
    pub sparkles: f32,
}

const SS: BlendMode = BlendMode::SourceOver;

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn ca(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Scaled helpers: coordinates in design units around (cx, cy).
struct Pen<'a> {
    s: &'a mut Pixmap,
    cx: f32,
    cy: f32,
    k: f32,
    mode: BlendMode,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.cx + x * self.k, self.cy + y * self.k)
    }
    fn poly(&mut self, pts: &[(f32, f32)], col: Color) {
        let v: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        poly(self.s, &v, col, self.mode);
    }
    fn oval(&mut self, x: f32, y: f32, rx: f32, ry: f32, col: Color) {
        let (px, py) = self.p(x, y);
        oval(self.s, px, py, rx * self.k, ry * self.k, col, self.mode);
    }
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, col: Color) {
        let (px, py) = self.p(x, y);
        rrect(self.s, px, py, w * self.k, h * self.k, r * self.k, col, self.mode);
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, col: Color) {
        let (a, b) = self.p(x0, y0);
        let (d, e) = self.p(x1, y1);
        line(self.s, a, b, d, e, (w * self.k).max(1.0), col);
    }
    fn paint(&self, col: Color) -> tiny_skia::Paint<'static> {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(col);
        paint.anti_alias = true;
        paint.blend_mode = self.mode;
        paint
    }
    /// Smooth filled shape through the points (Catmull-Rom). Several contours fill even-odd,
    /// so an inner contour cuts a hole (e.g. the face inside the hair + beard).
    fn blob(&mut self, contours: &[&[(f32, f32)]], col: Color) {
        let mut pb = tiny_skia::PathBuilder::new();
        for pts in contours {
            let v: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
            smooth_into(&mut pb, &v, true);
        }
        if let Some(path) = pb.finish() {
            let paint = self.paint(col);
            self.s.fill_path(&path, &paint, tiny_skia::FillRule::EvenOdd, tiny_skia::Transform::identity(), None);
        }
    }
    /// Smooth open stroke through the points, round caps.
    fn stroke(&mut self, pts: &[(f32, f32)], w: f32, col: Color) {
        let v: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        let mut pb = tiny_skia::PathBuilder::new();
        smooth_into(&mut pb, &v, false);
        if let Some(path) = pb.finish() {
            let paint = self.paint(col);
            let st = tiny_skia::Stroke { width: (w * self.k).max(1.0), line_cap: tiny_skia::LineCap::Round, ..Default::default() };
            self.s.stroke_path(&path, &paint, &st, tiny_skia::Transform::identity(), None);
        }
    }
}

/// Catmull-Rom spline through `pts` as cubic Béziers (passes through every point).
fn smooth_into(pb: &mut tiny_skia::PathBuilder, pts: &[(f32, f32)], closed: bool) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let get = |i: isize| -> (f32, f32) {
        if closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else {
            pts[i.clamp(0, n as isize - 1) as usize]
        }
    };
    pb.move_to(pts[0].0, pts[0].1);
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs as isize {
        let (p0, p1, p2, p3) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        pb.cubic_to(
            p1.0 + (p2.0 - p0.0) / 6.0,
            p1.1 + (p2.1 - p0.1) / 6.0,
            p2.0 - (p3.0 - p1.0) / 6.0,
            p2.1 - (p3.1 - p1.1) / 6.0,
            p2.0,
            p2.1,
        );
    }
    if closed {
        pb.close();
    }
}

/// Mirror a right-half outline (x >= 0, top centre to bottom centre) into a full closed loop.
fn mirrored(half: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = half.to_vec();
    let n = half.len();
    v.extend(half[1..n - 1].iter().rev().map(|&(x, y)| (-x, y)));
    v
}

pub fn draw(ch: Character, layer: &mut Pixmap, fx: &mut Pixmap, cx: f32, cy: f32, k: f32, a: &Anim) {
    match ch {
        Character::AllMight => all_might(layer, fx, cx, cy, k, a),
        Character::Prime => prime(layer, fx, cx, cy, k, a),
        Character::Modi => modi(layer, fx, cx, cy, k, a),
    }
}

// ------------------------------------------------------------------ All Might

fn all_might(layer: &mut Pixmap, fx: &mut Pixmap, cx: f32, cy: f32, k: f32, a: &Anim) {
    let gold = c(250, 200, 45);
    let gold_dk = c(212, 146, 20);
    let skin = c(242, 198, 150);
    let skin_dk = c(198, 140, 96);
    let shadow = c(28, 28, 46);
    let ink = c(30, 22, 20);
    let blue = c(38, 72, 175);
    let red = c(205, 32, 48);
    // Antennae wobble while talking / laughing.
    let wob = (a.now / 85.0).sin() * 3.5 * (a.talk * 0.7 + a.joy * 0.6).min(1.0);

    let mut p = Pen { s: layer, cx, cy, k, mode: SS };
    // Suit shoulders + red collar
    p.rrect(-56.0, 52.0, 112.0, 22.0, 10.0, blue);
    p.poly(&[(-20.0, 52.0), (0.0, 68.0), (20.0, 52.0)], red);
    // Side hair behind the head
    p.poly(&[(-44.0, -34.0), (-62.0, 6.0), (-52.0, 36.0), (-36.0, 4.0)], gold);
    p.poly(&[(44.0, -34.0), (62.0, 6.0), (52.0, 36.0), (36.0, 4.0)], gold);
    // Head: round top, square heroic jaw
    p.oval(0.0, 2.0, 40.0, 42.0, skin);
    p.rrect(-37.0, 6.0, 74.0, 44.0, 15.0, skin);
    // The famous V antennae
    // Two long thin spikes from the middle of the fringe, curving out (his trademark).
    p.poly(&[(-2.0, -36.0), (-14.0, -40.0), (-30.0 + wob, -70.0), (-37.0 + wob, -82.0), (-22.0 + wob, -66.0), (-6.0, -46.0)], gold);
    p.poly(&[(2.0, -36.0), (14.0, -40.0), (30.0 - wob, -70.0), (37.0 - wob, -82.0), (22.0 - wob, -66.0), (6.0, -46.0)], gold);
    p.line(-8.0, -42.0, -32.0 + wob, -76.0, 1.6, gold_dk);
    p.line(8.0, -42.0, 32.0 - wob, -76.0, 1.6, gold_dk);
    // Hair cap + spiky fringe
    p.oval(0.0, -32.0, 39.0, 15.0, gold);
    p.poly(
        &[(-39.0, -34.0), (-31.0, -14.0), (-22.0, -30.0), (-12.0, -16.0), (0.0, -30.0), (12.0, -16.0), (22.0, -30.0),
          (31.0, -14.0), (39.0, -34.0), (30.0, -44.0), (-30.0, -44.0)],
        gold,
    );
    // Heavy brows
    p.line(-31.0, -15.0, -8.0, -9.0, 5.0, gold_dk);
    p.line(31.0, -15.0, 8.0, -9.0, 5.0, gold_dk);
    // Shadowed eye band with glowing pupils
    p.poly(&[(-33.0, -12.0), (-6.0, -6.0), (6.0, -6.0), (33.0, -12.0), (31.0, 4.0), (-31.0, 4.0)], shadow);
    let (lx, ly) = (a.look_x * 4.0, a.look_y * 2.0 + a.sad * 2.0);
    let ph = (3.6 * a.open).max(0.5);
    for side in [-1.0, 1.0] {
        p.oval(side * 17.0 + lx, -3.0 + ly, 4.6, ph, c(185, 228, 255));
    }
    // Cheek creases + nose
    p.line(-27.0, 8.0, -31.0, 24.0, 2.2, skin_dk);
    p.line(27.0, 8.0, 31.0, 24.0, 2.2, skin_dk);
    p.line(0.0, 0.0, 3.0, 11.0, 2.0, skin_dk);
    // The grin: upper teeth, open jaw, lower teeth
    let open = a.mouth * 11.0;
    let (mx, mw, top) = (-29.0, 58.0, 16.0);
    p.rrect(mx - 1.5, top - 1.5, mw + 3.0, 15.0 + open + 3.0, 7.0, ink);
    p.rrect(mx, top, mw, 15.0 + open, 6.0, c(250, 250, 250));
    if open > 1.0 {
        p.rrect(mx + 3.0, top + 6.5, mw - 6.0, open, 3.0, c(90, 20, 30));
    } else {
        p.line(mx + 2.0, top + 7.5, mx + mw - 2.0, top + 7.5, 1.4, ink);
    }
    for i in 1..6 {
        let x = mx + i as f32 * mw / 6.0;
        p.line(x, top + 1.0, x, top + 6.0, 1.2, ink);
        p.line(x, top + 9.0 + open, x, top + 14.0 + open, 1.2, ink);
    }
    // Shine + sparkles when excited
    if a.joy > 0.3 || a.sparkles > 0.1 {
        let amt = a.joy.max(a.sparkles);
        let mut f = Pen { s: fx, cx, cy, k, mode: SS };
        for i in 0..8 {
            let ang = i as f32 * std::f32::consts::PI / 4.0 + a.now / 1800.0;
            let tw = 0.5 + 0.5 * (a.now / 160.0 + i as f32 * 1.3).sin();
            let (r0, r1) = (70.0, 70.0 + 10.0 * tw * amt);
            f.line(ang.cos() * r0, ang.sin() * r0 * 0.75, ang.cos() * r1, ang.sin() * r1 * 0.75, 2.4, ca(255, 214, 60, amt));
        }
    }
}

// ------------------------------------------------------------------ Optimus Prime (helmet)

fn prime(layer: &mut Pixmap, fx: &mut Pixmap, cx: f32, cy: f32, k: f32, a: &Anim) {
    let blue = c(42, 84, 205);
    let blue_dk = c(24, 46, 132);
    let silver = c(204, 210, 218);
    let silver_dk = c(140, 148, 160);
    let visor = c(14, 22, 48);
    let pulse = 0.75 + 0.25 * (a.now / 450.0).sin();
    let glow = (pulse + a.talk * 0.3).min(1.0);

    let mut p = Pen { s: layer, cx, cy, k, mode: SS };
    // Antennae
    p.rrect(-48.0, -74.0, 8.0, 48.0, 3.0, blue);
    p.rrect(40.0, -74.0, 8.0, 48.0, 3.0, blue);
    p.rrect(-48.0, -74.0, 8.0, 8.0, 3.0, c(110, 150, 240));
    p.rrect(40.0, -74.0, 8.0, 8.0, 3.0, c(110, 150, 240));
    // Ear panels
    p.rrect(-56.0, -24.0, 16.0, 50.0, 5.0, blue_dk);
    p.rrect(40.0, -24.0, 16.0, 50.0, 5.0, blue_dk);
    // Helmet dome
    p.rrect(-42.0, -52.0, 84.0, 64.0, 20.0, blue);
    // Silver crest
    p.poly(&[(-9.0, -10.0), (-7.0, -50.0), (0.0, -58.0), (7.0, -50.0), (9.0, -10.0)], silver);
    p.line(0.0, -54.0, 0.0, -14.0, 1.6, silver_dk);
    // Faceplate
    p.poly(&[(-37.0, -4.0), (37.0, -4.0), (31.0, 40.0), (12.0, 58.0), (-12.0, 58.0), (-31.0, 40.0)], silver);
    p.poly(&[(-37.0, -4.0), (-22.0, 4.0), (-30.0, 36.0)], blue_dk);
    p.poly(&[(37.0, -4.0), (22.0, 4.0), (30.0, 36.0)], blue_dk);
    // Visor + glowing eyes
    p.rrect(-35.0, -16.0, 70.0, 15.0, 4.0, visor);
    let eh = (6.5 * a.open).max(1.2);
    let lx = a.look_x * 3.0;
    let eye = ca(80, 222, 255, glow);
    p.poly(&[(-30.0 + lx, -12.0), (-10.0 + lx, -10.0), (-10.0 + lx, -10.0 + eh), (-28.0 + lx, -12.0 + eh)], eye);
    p.poly(&[(30.0 + lx, -12.0), (10.0 + lx, -10.0), (10.0 + lx, -10.0 + eh), (28.0 + lx, -12.0 + eh)], eye);
    // Mouthplate with vents that light up while talking
    p.rrect(-21.0, 8.0, 42.0, 36.0, 7.0, silver_dk);
    for x in [-11.0, 0.0, 11.0] {
        p.line(x, 13.0, x, 39.0, 3.2, c(96, 104, 118));
        if a.talk > 0.05 {
            let lit = a.mouth * a.talk;
            p.line(x, 13.0, x, 39.0, 2.0, ca(90, 225, 255, lit));
        }
    }
    p.rrect(-14.0, 46.0, 28.0, 6.0, 2.0, silver_dk);
    // Glow halo + scan line on the fx layer
    let mut f = Pen { s: fx, cx, cy, k, mode: SS };
    for side in [-1.0, 1.0] {
        f.oval(side * 20.0 + lx, -8.5, 16.0, 7.0, ca(80, 222, 255, 0.28 * glow));
    }
    if a.talk > 0.1 {
        let t = (a.now / 700.0) % 1.0;
        let y = -15.0 + t * 13.0;
        f.line(-33.0, y, 33.0, y, 1.4, ca(170, 240, 255, 0.7 * a.talk));
    }
}

// ------------------------------------------------------------------ Modi (caricature)

fn modi(layer: &mut Pixmap, fx: &mut Pixmap, cx: f32, cy: f32, k: f32, a: &Anim) {
    let skin = c(214, 160, 120);
    let skin_dk = c(176, 124, 90);
    let white = c(240, 240, 238);
    let white_dk = c(206, 206, 204);
    let frame = c(255, 126, 20); // orange frames
    let ink = c(45, 32, 26);
    let lips = c(168, 92, 82);
    let saffron = c(255, 153, 51);
    // Namaste dip: a slow gentle nod when happy
    let dip = a.joy * 4.0 * (a.now / 900.0).sin().max(0.0);
    let cy = cy + dip * k;

    let mut p = Pen { s: layer, cx, cy, k, mode: SS };
    // Saffron jacket + white kurta collar
    p.rrect(-54.0, 54.0, 108.0, 20.0, 9.0, saffron);
    p.poly(&[(-14.0, 54.0), (0.0, 66.0), (14.0, 54.0)], white);
    // Hair behind (white, receding)
    p.oval(0.0, -30.0, 40.0, 22.0, white);
    p.oval(-36.0, -14.0, 10.0, 18.0, white);
    p.oval(36.0, -14.0, 10.0, 18.0, white);
    // Ears + head
    p.oval(-39.0, 2.0, 7.0, 11.0, skin_dk);
    p.oval(39.0, 2.0, 7.0, 11.0, skin_dk);
    p.oval(0.0, -2.0, 37.0, 45.0, skin);
    // Forehead lines
    p.line(-16.0, -34.0, 16.0, -34.0, 1.3, skin_dk);
    p.line(-12.0, -29.0, 12.0, -29.0, 1.3, skin_dk);
    // Full white beard from the sideburns round the chin
    p.poly(
        &[(-37.0, 0.0), (-35.0, 28.0), (-22.0, 48.0), (0.0, 56.0), (22.0, 48.0), (35.0, 28.0), (37.0, 0.0), (28.0, 16.0),
          (14.0, 24.0), (0.0, 26.0), (-14.0, 24.0), (-28.0, 16.0)],
        white,
    );
    p.line(-20.0, 36.0, -10.0, 44.0, 1.2, white_dk);
    p.line(20.0, 36.0, 10.0, 44.0, 1.2, white_dk);
    // Mouth (opens while talking), then moustache over it
    let open = a.mouth * 7.0;
    if open > 0.8 {
        p.oval(0.0, 30.0 + open / 2.0, 8.0, 1.5 + open / 2.0, c(70, 25, 25));
    } else {
        p.line(-7.0, 29.0, 0.0, 31.0 + a.joy * 1.5, 2.6, lips);
        p.line(0.0, 31.0 + a.joy * 1.5, 7.0, 29.0, 2.6, lips);
    }
    p.oval(-7.0, 24.0, 10.0, 4.5, white);
    p.oval(7.0, 24.0, 10.0, 4.5, white);
    // Nose
    p.line(0.0, -4.0, 2.5, 13.0, 2.0, skin_dk);
    p.oval(0.0, 15.0, 6.0, 2.6, skin_dk);
    // Brows (white-grey) + eyes behind glasses
    p.line(-25.0, -14.0, -7.0, -12.0, 4.0, white_dk);
    p.line(25.0, -14.0, 7.0, -12.0, 4.0, white_dk);
    let (lx, ly) = (a.look_x * 2.5, a.look_y * 1.5);
    let eh = (2.8 * a.open).max(0.5);
    p.oval(-15.0 + lx, -4.0 + ly, 4.2, eh, ink);
    p.oval(15.0 + lx, -4.0 + ly, 4.2, eh, ink);
    // Glasses: orange frame, faint lens
    for side in [-1.0f32, 1.0] {
        let x0 = if side < 0.0 { -28.0 } else { 5.0 };
        p.rrect(x0, -11.0, 23.0, 15.0, 5.0, ca(200, 225, 240, 0.22));
        p.line(x0 + 2.0, -11.0, x0 + 21.0, -11.0, 2.2, frame);
        p.line(x0 + 2.0, 4.0, x0 + 21.0, 4.0, 1.4, frame);
    }
    p.line(-5.0, -7.0, 5.0, -7.0, 1.4, frame);
    p.line(-28.0, -8.0, -37.0, -4.0, 1.4, frame);
    p.line(28.0, -8.0, 37.0, -4.0, 1.4, frame);
    // Saffron sparkle when excited
    if a.joy > 0.3 || a.sparkles > 0.1 {
        let amt = a.joy.max(a.sparkles);
        let mut f = Pen { s: fx, cx, cy, k, mode: SS };
        for (i, (x, y)) in [(-66.0, -40.0), (66.0, -34.0), (-60.0, 30.0), (62.0, 26.0)].iter().enumerate() {
            let tw = (a.now / 200.0 + i as f32 * 1.7).sin().abs();
            let sz = (2.0 + 5.0 * tw) * amt;
            f.line(x - sz, *y, x + sz, *y, 2.0, ca(255, 153, 51, amt));
            f.line(*x, y - sz, *x, y + sz, 2.0, ca(255, 153, 51, amt));
        }
    }
}

/// Modi's head offset (design units) and chin drop: the head lags the eyes (parallax),
/// drifts a little on its own, and the chin drops while he talks.
fn modi_head(a: &Anim) -> (f32, f32) {
    (-a.look_x * 13.0 + (a.now / 1900.0).sin() * 1.2, a.mouth * 7.0)
}

/// Modi's themed hair: (cap, sideburns + beard) outlines in design units around the eyes.
fn modi_hair(jaw: f32) -> (Vec<(f32, f32)>, Vec<(f32, f32)>) {
    let cap = mirrored(&[
        (0.0, -96.0), (52.0, -94.0), (94.0, -82.0), (120.0, -60.0), (128.0, -36.0), (116.0, -42.0), (92.0, -60.0),
        (50.0, -71.0), (0.0, -73.0),
    ]);
    let outer = [(130.0, -6.0), (127.0, 24.0), (114.0, 52.0), (88.0, 76.0), (48.0, 92.0 + jaw * 0.6)];
    let inner = [(118.0, -6.0), (117.0, 18.0), (107.0, 38.0), (86.0, 52.0), (50.0, 61.0)];
    let mut beard: Vec<(f32, f32)> = outer.to_vec();
    beard.push((0.0, 99.0 + jaw));
    beard.extend(outer.iter().rev().map(|&(x, y)| (-x, y)));
    beard.extend(inner.iter().map(|&(x, y)| (-x, y)));
    beard.push((0.0, 70.0 + jaw));
    beard.extend(inner.iter().rev().copied());
    (cap, beard)
}

// ------------------------------------------------------------------ Themed eyes
// The original (Taby) eyes stay; the character's features are built AROUND THE EYES'
// REAL POSITION each frame (EyeGeo), so helmet / hair / glasses move with the eyes.

/// Where the eyes are this frame (pixels). h = un-blinked height.
#[derive(Clone, Copy)]
pub struct EyeGeo {
    pub lx: f32,
    pub rx: f32,
    pub y: f32,
    pub lw: f32,
    pub lh: f32,
    pub rw: f32,
    pub rh: f32,
    /// face scale (same k the eyes use)
    pub k: f32,
}

impl EyeGeo {
    fn mid(&self) -> (f32, f32) {
        ((self.lx + self.rx) / 2.0, self.y)
    }
}

/// Eye colour for a themed face (None = keep the normal colour).
pub fn themed_tint(ch: Character) -> Option<[f32; 3]> {
    match ch {
        Character::Prime => Some([80.0, 222.0, 255.0]),
        Character::AllMight => Some([185.0, 228.0, 255.0]),
        Character::Modi => None,
    }
}

/// Eye size on a themed face (the face around them needs room).
pub fn themed_eye_scale(ch: Character) -> f32 {
    match ch {
        Character::AllMight => 0.72,
        Character::Modi => 0.88,
        Character::Prime => 0.92,
    }
}

/// Brow colour for a themed face (None = eye colour).
pub fn themed_brow(ch: Character) -> Option<[f32; 3]> {
    match ch {
        Character::Prime => None,
        Character::AllMight => Some([212.0, 146.0, 20.0]),
        Character::Modi => Some([214.0, 214.0, 212.0]),
    }
}

/// Points along a curve y = f(t), x from x0 to x1 (design units).
fn curve(x0: f32, x1: f32, n: usize, f: impl Fn(f32) -> f32) -> Vec<(f32, f32)> {
    (0..=n).map(|i| {
        let t = i as f32 / n as f32;
        let x = x0 + (x1 - x0) * t;
        (x, f(x))
    }).collect()
}

/// Stroked rounded rectangle in pixel coordinates.
fn rrect_stroke(s: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, col: Color) {
    if let Some(p) = crate::face::rrect_path(x, y, w, h, r) {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(col);
        paint.anti_alias = true;
        let st = tiny_skia::Stroke { width, ..Default::default() };
        s.stroke_path(&p, &paint, &st, tiny_skia::Transform::identity(), None);
    }
}

/// Behind the eyes. Call AFTER the eyes: DestinationOver paints only where nothing is yet,
/// so draw order here is FRONT-TO-BACK (first call ends up nearest the viewer).
pub fn themed_back(ch: Character, layer: &mut Pixmap, g: &EyeGeo, a: &Anim) {
    let (cx, cy) = g.mid();
    let k = g.k;
    let behind = BlendMode::DestinationOver;
    match ch {
        Character::Prime => {
            let (blue, blue_dk, silver, visor) = (c(42, 84, 205), c(24, 46, 132), c(204, 210, 218), c(12, 20, 44));
            let mut p = Pen { s: layer, cx, cy, k, mode: behind };
            p.rrect(-7.0, -48.0, 14.0, 62.0, 4.0, silver); // nose ridge between the eyes
            p.poly(&[(-10.0, -48.0), (0.0, -86.0), (10.0, -48.0)], silver); // crest
            // dark visor the eyes sit in, sized from the eyes themselves
            let vx0 = (g.lx - g.lw / 2.0 - cx) / k - 12.0;
            let vx1 = (g.rx + g.rw / 2.0 - cx) / k + 12.0;
            let vh = g.lh.max(g.rh) / k + 20.0;
            p.rrect(vx0, -vh / 2.0, vx1 - vx0, vh, 18.0, visor);
            p.poly(&[(-122.0, -46.0), (-104.0, -68.0), (104.0, -68.0), (122.0, -46.0)], blue); // brow plate
            p.rrect(-132.0, -42.0, 18.0, 80.0, 6.0, blue_dk); // ear panels
            p.rrect(114.0, -42.0, 18.0, 80.0, 6.0, blue_dk);
            p.rrect(-128.0, -96.0, 10.0, 10.0, 3.0, c(110, 150, 240));
            p.rrect(118.0, -96.0, 10.0, 10.0, 3.0, c(110, 150, 240));
            p.rrect(-128.0, -96.0, 10.0, 56.0, 3.0, blue); // antennae
            p.rrect(118.0, -96.0, 10.0, 56.0, 3.0, blue);
            p.rrect(-124.0, -66.0, 248.0, 112.0, 26.0, blue); // helmet shell behind everything
        }
        Character::AllMight => {
            let (gold, skin, sock) = (c(250, 200, 45), c(242, 198, 150), c(26, 24, 42));
            let wob = (a.now / 85.0).sin() * 4.0 * (a.talk * 0.7 + a.joy * 0.6).min(1.0);
            // Deep-set eyes: dark sockets hugging each eye
            {
                let mut px = Pen { s: layer, cx: 0.0, cy: 0.0, k: 1.0, mode: behind };
                for (ex, ew, eh) in [(g.lx, g.lw, g.lh), (g.rx, g.rw, g.rh)] {
                    let (w, h) = (ew + 22.0 * k, eh + 18.0 * k);
                    px.rrect(ex - w / 2.0, g.y - h / 2.0 - 4.0 * k, w, h, 26.0 * k, sock);
                }
            }
            let mut p = Pen { s: layer, cx, cy, k, mode: behind };
            p.poly(&[(-30.0, -56.0), (30.0, -56.0), (24.0, -38.0), (-24.0, -38.0)], sock); // brow shadow between
            // Hair: V spikes, spiky fringe, side bangs
            p.poly(&[(-4.0, -58.0), (-20.0, -62.0), (-46.0 + wob, -90.0), (-58.0 + wob, -102.0), (-36.0 + wob, -86.0), (-10.0, -68.0)], gold);
            p.poly(&[(4.0, -58.0), (20.0, -62.0), (46.0 - wob, -90.0), (58.0 - wob, -102.0), (36.0 - wob, -86.0), (10.0, -68.0)], gold);
            p.poly(
                &[(-118.0, -52.0), (-100.0, -42.0), (-80.0, -56.0), (-58.0, -46.0), (-36.0, -58.0), (-14.0, -48.0), (0.0, -58.0),
                  (14.0, -48.0), (36.0, -58.0), (58.0, -46.0), (80.0, -56.0), (100.0, -42.0), (118.0, -52.0), (104.0, -70.0), (-104.0, -70.0)],
                gold,
            );
            p.poly(&[(-108.0, -60.0), (-134.0, -12.0), (-120.0, 40.0), (-98.0, -6.0)], gold);
            p.poly(&[(108.0, -60.0), (134.0, -12.0), (120.0, 40.0), (98.0, -6.0)], gold);
            // Inverted-triangle face: wide brow, chin is a single point
            p.poly(&[(-114.0, -62.0), (114.0, -62.0), (108.0, 0.0), (60.0, 44.0), (0.0, 78.0), (-60.0, 44.0), (-108.0, 0.0)], skin);
        }
        Character::Modi => {
            // Swept-back hair cap, then sideburns flowing into a full beard; ears peek
            // out between them. The head lags the eyes (parallax), the chin drops as he talks.
            let (hx, jaw) = modi_head(a);
            let mut p = Pen { s: layer, cx: cx + hx * k, cy, k, mode: behind };
            let (cap, beard) = modi_hair(jaw);
            let (white, rim) = (c(244, 243, 240), c(140, 140, 138));
            p.blob(&[&cap], white);
            p.blob(&[&beard], white);
            let grow = |v: &[(f32, f32)]| -> Vec<(f32, f32)> { v.iter().map(|&(x, y)| (x * 1.03, y * 1.02 + 1.8)).collect() };
            p.blob(&[&grow(&cap)], rim);
            p.blob(&[&grow(&beard)], rim);
            for s in [-1.0f32, 1.0] {
                p.oval(s * 124.0, -19.0, 7.5, 12.0, c(196, 142, 104));
            }
        }
    }
}

/// In front of the eyes: faceplate / grin / glasses, moustache. Replaces the idle mouth.
pub fn themed_front(ch: Character, layer: &mut Pixmap, fx: &mut Pixmap, g: &EyeGeo, a: &Anim) {
    let (cx, cy) = g.mid();
    let k = g.k;
    match ch {
        Character::Prime => {
            let (silver, silver_dk) = (c(204, 210, 218), c(140, 148, 160));
            let mut p = Pen { s: layer, cx, cy, k, mode: SS };
            p.poly(&[(-74.0, 46.0), (74.0, 46.0), (60.0, 78.0), (-60.0, 78.0)], silver);
            p.poly(&[(-74.0, 46.0), (-60.0, 78.0), (-82.0, 60.0)], c(24, 46, 132));
            p.poly(&[(74.0, 46.0), (60.0, 78.0), (82.0, 60.0)], c(24, 46, 132));
            p.rrect(-36.0, 50.0, 72.0, 24.0, 6.0, silver_dk);
            for x in [-20.0, 0.0, 20.0] {
                p.line(x, 53.0, x, 71.0, 3.4, c(96, 104, 118));
                if a.talk > 0.05 {
                    p.line(x, 53.0, x, 71.0, 2.2, ca(90, 225, 255, (a.mouth * a.talk).max(0.3)));
                }
            }
            // visor scan: a sweep every 5 s (faster while talking)
            let period = if a.talk > 0.1 { 900.0 } else { 5000.0 };
            let t = (a.now % period) / 900.0;
            if t < 1.0 {
                let mut f = Pen { s: fx, cx, cy, k, mode: SS };
                let x = -110.0 + 220.0 * t;
                f.line(x, -40.0, x + 10.0, 40.0, 3.0, ca(170, 240, 255, 0.55 * (1.0 - (2.0 * t - 1.0).abs())));
            }
        }
        Character::AllMight => {
            let ink = c(30, 22, 20);
            let mut p = Pen { s: layer, cx, cy, k, mode: SS };
            // Cheek creases
            p.line(-50.0, 38.0, -42.0, 58.0, 2.4, c(198, 140, 96));
            p.line(50.0, 38.0, 42.0, 58.0, 2.4, c(198, 140, 96));
            // Crescent grin: corners up, curved bottom; jaw drops while talking
            let open = a.mouth * 8.0;
            let w = 36.0;
            let q = |x: f32| 1.0 - (x / w) * (x / w);
            let top = |x: f32| 46.0 + 3.0 * q(x);
            let bot = |x: f32| 47.0 + (13.0 + open) * q(x);
            let mut outline = curve(-w - 2.5, w + 2.5, 18, |x| top(x.clamp(-w, w)) - 2.5);
            outline.extend(curve(w + 2.5, -w - 2.5, 18, |x| bot(x.clamp(-w, w)) + 2.5));
            p.poly(&outline, ink);
            let mut teeth = curve(-w, w, 18, top);
            teeth.extend(curve(w, -w, 18, bot));
            p.poly(&teeth, c(250, 250, 250));
            if open > 1.0 {
                let mut gap = curve(-w + 6.0, w - 6.0, 14, |x| top(x) + 5.5 * q(x));
                gap.extend(curve(w - 6.0, -w + 6.0, 14, |x| top(x) + (5.5 + open) * q(x)));
                p.poly(&gap, c(90, 20, 30));
            } else {
                let mid = curve(-w + 2.0, w - 2.0, 14, |x| top(x) + 6.0 * q(x));
                for s in mid.windows(2) {
                    p.line(s[0].0, s[0].1, s[1].0, s[1].1, 1.3, ink);
                }
            }
            for i in 1..6 {
                let x = -w + i as f32 * 2.0 * w / 6.0;
                let m = top(x) + 6.0 * q(x);
                p.line(x, top(x) + 1.0, x, m - 0.5, 1.2, ink);
                p.line(x, m + open * q(x) + 0.5, x, bot(x) - 1.0, 1.2, ink);
            }
            // Tooth shine every ~4 s
            let t = (a.now % 4200.0) / 500.0;
            if t < 1.0 {
                let mut f = Pen { s: fx, cx, cy, k, mode: SS };
                let sz = 7.0 * (1.0 - (2.0 * t - 1.0).abs());
                f.line(22.0 - sz, 50.0, 22.0 + sz, 50.0, 2.0, ca(255, 255, 255, 0.95));
                f.line(22.0, 50.0 - sz, 22.0, 50.0 + sz, 2.0, ca(255, 255, 255, 0.95));
            }
        }
        Character::Modi => {
            let (hx, jaw) = modi_head(a);
            let hcx = cx + hx * k; // the head (hair, beard, mouth) lags the eyes a little
            let gold = c(255, 126, 20); // orange frames
            // Hair strands combed back + beard flow lines: direction and depth on the white
            {
                let mut h = Pen { s: layer, cx: hcx, cy, k, mode: SS };
                let strand = c(192, 192, 189);
                h.stroke(&[(-8.0, -80.0), (-50.0, -84.0), (-92.0, -72.0), (-117.0, -48.0)], 1.8, strand);
                h.stroke(&[(16.0, -81.0), (58.0, -86.0), (98.0, -73.0), (121.0, -48.0)], 1.8, strand);
                h.stroke(&[(-30.0, -89.0), (12.0, -91.0), (52.0, -89.0)], 1.4, strand);
                let b = c(204, 204, 201);
                for s in [-1.0f32, 1.0] {
                    h.stroke(&[(s * 121.0, 18.0), (s * 113.0, 44.0), (s * 93.0, 64.0)], 1.5, b);
                    h.stroke(&[(s * 76.0, 66.0), (s * 56.0, 78.0 + jaw * 0.4), (s * 34.0, 85.0 + jaw * 0.7)], 1.5, b);
                    h.stroke(&[(s * 20.0, 77.0 + jaw * 0.8), (s * 12.0, 88.0 + jaw)], 1.4, b);
                }
            }
            // Browline glasses hugging the real eyes: heavy orange top bar, fine lower rim, faint lens
            let by = g.y - g.lh.max(g.rh) * 0.14;
            for (ex, ew, eh) in [(g.lx, g.lw, g.lh), (g.rx, g.rw, g.rh)] {
                let (w, h) = (ew + 18.0 * k, eh * 0.8 + 12.0 * k);
                let (x0, y0) = (ex - w / 2.0, g.y - h / 2.0 + 4.0 * k);
                let r = 14.0 * k;
                rrect_stroke(layer, x0, y0, w, h, r, 2.0 * k, ca(255, 126, 20, 0.9));
                crate::face::line(layer, x0 + r * 0.45, y0 + 0.8 * k, x0 + w - r * 0.45, y0 + 0.8 * k, 3.6 * k, gold);
            }
            {
                let mut px = Pen { s: layer, cx: 0.0, cy: 0.0, k: 1.0, mode: SS };
                let (in_l, in_r) = (g.lx + g.lw / 2.0 + 9.0 * k, g.rx - g.rw / 2.0 - 9.0 * k);
                px.stroke(&[(in_l, by), ((in_l + in_r) / 2.0, by - 3.5 * k), (in_r, by)], 2.6 * k, gold);
                let (out_l, out_r) = (g.lx - g.lw / 2.0 - 9.0 * k, g.rx + g.rw / 2.0 + 9.0 * k);
                px.stroke(&[(out_l, by), (hcx - 120.0 * k, by + 4.0 * k)], 2.2 * k, gold);
                px.stroke(&[(out_r, by), (hcx + 120.0 * k, by + 4.0 * k)], 2.2 * k, gold);
            }
            // Soft glint sweeping the lenses every ~5 s
            let t = (a.now % 5200.0) / 800.0;
            if t < 1.0 {
                let fade = 1.0 - (2.0 * t - 1.0).abs();
                for (ex, ew) in [(g.lx, g.lw), (g.rx, g.rw)] {
                    let x = ex - ew / 2.0 + ew * t;
                    crate::face::line(fx, x, g.y - 18.0 * k, x + 9.0 * k, g.y + 8.0 * k, 5.0 * k, ca(255, 255, 255, 0.22 * fade));
                    crate::face::line(fx, x + 7.0 * k, g.y - 14.0 * k, x + 12.0 * k, g.y, 1.6 * k, ca(255, 255, 255, 0.5 * fade));
                }
            }
            let mut p = Pen { s: layer, cx: hcx, cy, k, mode: SS };
            // Mouth first, so the moustache overlaps it. Talking: it opens with the chin.
            let lips = c(170, 96, 86);
            let m = a.mouth;
            if m > 0.08 {
                let mouth = mirrored(&[(0.0, 60.0), (11.0, 61.0), (8.0, 63.0 + m * 7.0), (0.0, 64.5 + jaw)]);
                p.blob(&[&mouth], c(66, 22, 24));
                if m > 0.35 {
                    p.blob(&[&mirrored(&[(0.0, 60.5), (8.5, 61.2), (6.0, 63.2), (0.0, 63.4)])], c(236, 232, 226));
                }
                p.oval(0.0, 63.0 + jaw * 0.8, 5.0, 1.2 + m * 1.6, c(150, 64, 66));
            } else {
                let up = a.joy * 1.8;
                p.stroke(&[(-12.0, 60.5 - up), (0.0, 64.0 + a.joy * 1.2), (12.0, 60.5 - up)], 2.6, lips);
            }
            // Moustache: full in the middle, drooping tips that lift with a smile / speech
            let lift = a.joy * 4.0 + m * 1.5;
            let half = |gr: f32| -> Vec<(f32, f32)> {
                let pts = [(0.0, 47.5), (12.0, 45.5), (25.0, 48.5), (35.0, 55.0), (41.0, 65.0 - lift), (35.0, 63.0 - lift * 0.6),
                           (24.0, 59.0), (12.0, 57.5), (0.0, 58.5)];
                mirrored(&pts.iter().map(|&(x, y)| (x * gr, 54.0 + (y - 54.0) * gr)).collect::<Vec<_>>())
            };
            p.blob(&[&half(1.1)], c(160, 160, 157));
            p.blob(&[&half(1.0)], c(246, 246, 244));
            for s in [-1.0f32, 1.0] {
                p.stroke(&[(s * 6.0, 52.0), (s * 19.0, 52.5), (s * 31.0, 58.0 - lift * 0.4)], 1.1, c(206, 206, 203));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders every character (idle + talking) to .scratch/char_*.png for a visual check.
    #[test]
    #[ignore = "writes .scratch/*.png for eyeballing: cargo test render_previews -- --ignored"]
    fn render_previews() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.scratch");
        for (name, ch) in [("allmight", Character::AllMight), ("prime", Character::Prime), ("modi", Character::Modi)] {
            for (tag, talk, joy) in [("idle", 0.0, 0.0), ("talk", 1.0, 1.0)] {
                let mut layer = Pixmap::new(360, 220).unwrap();
                layer.fill(Color::from_rgba8(0, 0, 0, 255));
                let mut fx = Pixmap::new(360, 220).unwrap();
                let a = Anim { now: 1234.0, open: 1.0, look_x: 0.0, look_y: 0.0, mouth: talk * 0.8, talk, joy, sad: 0.0, sparkles: joy };
                draw(ch, &mut layer, &mut fx, 180.0, 116.0, 1.4, &a);
                layer.draw_pixmap(0, 0, fx.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
                layer.save_png(out.join(format!("char_{name}_{tag}.png"))).unwrap();
            }
            // Themed: the real Face (original eyes) with this character's features.
            let mut face = crate::face::Face::new();
            face.set_themed(Some(ch));
            for t in 0..200 {
                face.update(t as f32 * 16.0 + 3000.0);
            }
            let mut layer = Pixmap::new(360, 240).unwrap(); // transparent, like the overlay's layer
            let mut fx = Pixmap::new(360, 240).unwrap();
            face.draw(&mut layer, &mut fx, 180.0, 126.0, 0.9);
            let mut bg = Pixmap::new(360, 240).unwrap();
            bg.fill(Color::from_rgba8(0, 0, 0, 255));
            for l in [&layer, &fx] {
                bg.draw_pixmap(0, 0, l.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            }
            bg.save_png(out.join(format!("themed_{name}.png"))).unwrap();
            // Looking hard right while talking: features must stay on the eyes.
            face.set_gaze(Some((0.95, 0.3)));
            face.set_talking(true);
            for t in 200..320 {
                face.update(t as f32 * 16.0 + 3000.0);
            }
            let mut layer = Pixmap::new(360, 240).unwrap();
            let mut fx = Pixmap::new(360, 240).unwrap();
            face.draw(&mut layer, &mut fx, 180.0, 126.0, 0.9);
            let mut bg = Pixmap::new(360, 240).unwrap();
            bg.fill(Color::from_rgba8(0, 0, 0, 255));
            for l in [&layer, &fx] {
                bg.draw_pixmap(0, 0, l.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            }
            bg.save_png(out.join(format!("themed_{name}_look.png"))).unwrap();
        }
    }
}
