//! Nyxie's short autonomous activities. Props and timing are rendered locally.

use std::sync::OnceLock;

use image::{imageops, RgbaImage};
use tiny_skia::{Color, FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

const ATLAS: &[u8] = include_bytes!("../../design/life/nyxie-activities.png");
const IDLE_BEFORE_FIRST_SCENE: f32 = 20_000.0;
/// Rest between things she does on her own: this plus up to `GAP_SPREAD`.
const GAP: f32 = 16_000.0;
const GAP_SPREAD: u64 = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Hunt,
    Bath,
    Box,
    Nap,
    Butterfly,
    Stretch,
    Loaf,
}

/// Something she decides to do on her own. Only scenes are drawn by `Life`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Scene(Scene),
    /// Peek up from the edge.
    Peek,
    Yawn,
    /// Walk along the edge and sit somewhere new.
    Stroll,
}

const ACTS: [Act; 10] = [
    Act::Scene(Scene::Butterfly), Act::Scene(Scene::Bath), Act::Scene(Scene::Hunt), Act::Scene(Scene::Nap),
    Act::Scene(Scene::Box), Act::Scene(Scene::Stretch), Act::Scene(Scene::Loaf), Act::Peek, Act::Yawn, Act::Stroll,
];

impl Scene {
    pub const CHOICES: [(&str, Self); 7] = [
        ("Toy hunt", Self::Hunt), ("Paw wash", Self::Bath), ("Box ambush", Self::Box),
        ("Catnap", Self::Nap), ("Watch a butterfly", Self::Butterfly),
        ("Big stretch", Self::Stretch), ("Loaf", Self::Loaf),
    ];

    pub fn named(value: &str) -> Option<Self> {
        match value {
            "toy hunt" | "hunt a toy" | "chase a toy" | "chase the toy" => Some(Self::Hunt),
            "paw wash" | "wash your paws" | "take a bath" => Some(Self::Bath),
            "box ambush" | "hide in a box" | "get in the box" => Some(Self::Box),
            "catnap" | "take a nap" | "have a nap" => Some(Self::Nap),
            "watch a butterfly" | "butterfly" | "watch the butterfly" => Some(Self::Butterfly),
            "big stretch" | "stretch" | "have a stretch" => Some(Self::Stretch),
            "loaf" | "loaf up" => Some(Self::Loaf),
            _ => None,
        }
    }

    fn duration(self) -> f32 {
        match self {
            Self::Hunt => 3400.0,
            Self::Bath => 3060.0,
            Self::Box => 3760.0,
            Self::Nap => 5600.0,
            Self::Butterfly => 3100.0,
            Self::Stretch => 2600.0,
            Self::Loaf => 9000.0,
        }
    }
}

pub struct Life {
    active: Option<(Scene, f32)>,
    pending: Option<Scene>,
    next_idle: f32,
    rng: u64,
    /// The last two things she did, which she will not pick again yet.
    recent: [Option<Act>; 2],
}

impl Default for Life {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        Self { active: None, pending: None, next_idle: IDLE_BEFORE_FIRST_SCENE, rng: seed | 1, recent: [None; 2] }
    }
}

impl Life {
    pub fn request(&mut self, scene: Scene) {
        self.pending = Some(scene);
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.active = None;
    }

    pub fn active(&self) -> bool {
        self.active.is_some()
    }

    pub fn idle_mix(&self, now: f32, reduced: bool) -> f32 {
        let Some((scene, start)) = self.active else { return 1.0 };
        if scene == Scene::Butterfly { return 1.0; }
        if reduced { return 0.0; }
        let t = now - start;
        (1.0 - ease(phase(t, 0.0, 170.0))).max(blend(phase(t, scene.duration() - 250.0, scene.duration())))
    }

    pub fn random(&mut self, n: u64) -> u64 {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n
    }

    /// Yawns and naps come up more often at night; she only strolls when she can.
    fn pick(&mut self, night: bool, can_stroll: bool) -> Act {
        let mut pool: Vec<Act> = ACTS.to_vec();
        if night {
            pool.extend([Act::Yawn, Act::Yawn, Act::Yawn, Act::Scene(Scene::Nap)]);
        }
        pool.retain(|&act| (can_stroll || act != Act::Stroll) && !self.recent.contains(&Some(act)));
        let act = pool[self.random(pool.len() as u64) as usize];
        self.recent = [Some(act), self.recent[0]];
        act
    }

    /// Returns what she just chose to do when it is not a scene.
    pub fn update(&mut self, now: f32, interrupted: bool, ambient_allowed: bool, night: bool, can_stroll: bool) -> Option<Act> {
        if interrupted {
            if self.active.take().is_some() {
                self.next_idle = now + GAP;
            }
            return None;
        }
        if self.active.is_some_and(|(scene, start)| now - start >= scene.duration()) {
            self.active = None;
        }
        if let Some(scene) = self.pending.take() {
            self.active = Some((scene, now));
            self.next_idle = now + scene.duration() + GAP;
        } else if self.active.is_none() && ambient_allowed && now >= self.next_idle {
            let act = self.pick(night, can_stroll);
            self.next_idle = now + GAP + self.random(GAP_SPREAD) as f32;
            match act {
                Act::Scene(scene) => {
                    self.active = Some((scene, now));
                    self.next_idle += scene.duration();
                }
                other => return Some(other),
            }
        }
        None
    }

    /// A scene holding one unchanging drawing, which need not be redrawn.
    pub fn held(&self, now: f32) -> bool {
        self.active.is_some_and(|(scene, start)| match scene {
            Scene::Loaf => (300.0..scene.duration() - 300.0).contains(&(now - start)),
            Scene::Stretch => (500.0..2100.0).contains(&(now - start)),
            _ => false,
        })
    }

    pub fn butterfly_gaze(&self, now: f32) -> Option<(f32, f32)> {
        let (Scene::Butterfly, started) = self.active? else { return None };
        let (x, y) = butterfly_position(now - started, false);
        Some(((x * 3.0).clamp(-1.0, 1.0), (y * 2.0).clamp(-1.0, 1.0)))
    }

    pub fn draw(&self, dest: &mut Pixmap, center: (f32, f32), size: f32, now: f32, reduced: bool, costume: crate::costume::Costume) -> bool {
        let Some((scene, start)) = self.active else { return false };
        let t = (now - start).clamp(0.0, scene.duration());
        if scene == Scene::Butterfly {
            butterfly(dest, center, size, t, reduced);
            return true;
        }
        if scene == Scene::Nap {
            crate::pet_motion::draw_nap(dest, center, size, t, reduced, costume);
            return true;
        }
        if matches!(scene, Scene::Stretch | Scene::Loaf) {
            let fade = if reduced { 1.0 } else { phase(t, 0.0, 170.0) * (1.0 - phase(t, scene.duration() - 250.0, scene.duration())) };
            // The stretch starts and ends crouched.
            let stretched = scene == Scene::Stretch && (reduced || (420.0..2150.0).contains(&t));
            crate::pet_motion::draw_rest(dest, center, size, stretched, costume, fade);
            return true;
        }
        let foot = center.1 + size * 0.396;
        let art = art();
        if reduced {
            let (frame, baseline) = match scene {
                Scene::Hunt => (0, 0.82),
                Scene::Bath => (4, 0.865),
                Scene::Box => (5, 0.87),
                Scene::Nap | Scene::Butterfly | Scene::Stretch | Scene::Loaf => unreachable!(),
            };
            draw(dest, &art.frames[frame], center.0, foot, size, baseline, 1.0, None, (costume, frame));
            return true;
        }
        match scene {
            Scene::Hunt => hunt(dest, art, center.0, foot, size, t, costume),
            Scene::Bath => bath(dest, art, center.0, foot, size, t, costume),
            Scene::Box => cardboard(dest, art, center.0, foot, size, t, costume),
            Scene::Nap | Scene::Butterfly | Scene::Stretch | Scene::Loaf => unreachable!(),
        }
        true
    }
}

struct Art {
    frames: [Pixmap; 6],
    cardboard: Pixmap,
    box_cat: Pixmap,
}

fn art() -> &'static Art {
    static ART: OnceLock<Art> = OnceLock::new();
    ART.get_or_init(|| {
        let source = image::load_from_memory_with_format(ATLAS, image::ImageFormat::Png).unwrap().into_rgba8();
        let cell = |index: u32| imageops::crop_imm(&source, index % 3 * 512, index / 3 * 512, 512, 512).to_image();
        let raw_box = cell(5);
        let mut cardboard = raw_box.clone();
        let mut cat = raw_box.clone();
        for (x, y, pixel) in raw_box.enumerate_pixels() {
            let [r, g, b, _a] = pixel.0.map(i16::from);
            // Separate the warm cardboard from Nyxie's charcoal, lime and
            // orange areas. The lower area restriction excludes her face.
            let brown = y > 255 && r > 65 && (12..96).contains(&(r - g)) && (9..91).contains(&(g - b));
            if brown { cat.get_pixel_mut(x, y).0[3] = 0; }
            else { cardboard.get_pixel_mut(x, y).0[3] = 0; }
        }
        Art {
            frames: std::array::from_fn(|index| pixmap(cell(index as u32))),
            cardboard: pixmap(cardboard),
            box_cat: pixmap(cat),
        }
    })
}

fn pixmap(rgba: RgbaImage) -> Pixmap {
    let rgba = imageops::resize(&rgba, 256, 256, imageops::FilterType::Triangle);
    let mut out = Pixmap::new(256, 256).unwrap();
    for (dst, src) in out.data_mut().chunks_exact_mut(4).zip(rgba.pixels()) {
        let alpha = u16::from(src[3]);
        for channel in 0..3 {
            dst[channel] = ((u16::from(src[channel]) * alpha + 127) / 255) as u8;
        }
        dst[3] = src[3];
    }
    out
}

type Costume = crate::costume::Costume;

fn draw(dest: &mut Pixmap, pose: &Pixmap, x: f32, foot: f32, size: f32, ground: f32, opacity: f32, mask: Option<&Mask>, (costume, frame): (Costume, usize)) {
    let scale = size / 256.0;
    let paint = PixmapPaint { quality: FilterQuality::Bilinear, opacity, ..Default::default() };
    let transform = Transform::from_scale(scale, scale).post_translate(x - size * 0.5, foot - size * ground);
    dest.draw_pixmap(0, 0, pose.as_ref(), &paint, transform, mask);
    if costume != Costume::None {
        const HEADS: [(f32, f32, f32); 6] = [
            (0.70, 0.59, 0.72), (0.71, 0.40, 0.70), (0.61, 0.59, 0.78),
            (0.56, 0.36, 0.98), (0.53, 0.38, 0.98), (0.50, 0.45, 0.98),
        ];
        let normalized = Transform::from_scale(256.0, 256.0).post_concat(transform);
        // Torso centres: behind the head when crouched, under it when sitting.
        // The last drawing is the cat in the box, where only the head shows.
        const TORSOS: [(f32, f32); 5] = [(0.44, 0.76), (0.50, 0.58), (0.38, 0.76), (0.55, 0.71), (0.53, 0.73)];
        if let Some(&(tx, ty)) = TORSOS.get(frame) {
            costume.draw_torso(dest, normalized, (tx, ty, 0.25, 0.15), opacity, mask);
        }
        costume.draw_headwear(dest, normalized, HEADS[frame], opacity, mask);
    }
}

fn phase(t: f32, start: f32, end: f32) -> f32 {
    ((t - start) / (end - start)).clamp(0.0, 1.0)
}

fn ease(p: f32) -> f32 { 1.0 - (1.0 - p).powi(3) }
fn blend(p: f32) -> f32 { p * p * (3.0 - 2.0 * p) }

fn butterfly_position(t: f32, reduced: bool) -> (f32, f32) {
    if reduced { return (0.42, -0.26); }
    let across = blend(phase(t, 130.0, 2480.0));
    (-0.76 + 1.52 * across, -0.29 + (t / 195.0).sin() * 0.063)
}

fn butterfly(dest: &mut Pixmap, (cx, cy): (f32, f32), size: f32, t: f32, reduced: bool) {
    let (x, y) = butterfly_position(t, reduced);
    let opacity = if reduced { 1.0 } else { ease(phase(t, 0.0, 170.0)) * (1.0 - phase(t, 2520.0, 3050.0)) };
    let wing = if reduced { 0.9 } else { 0.45 + 0.55 * (t / 102.0).cos().abs() };
    let r = 0.052 * size;
    let (x, y) = (cx + size * x, cy + size * y);
    let mut paint = Paint::default();
    paint.anti_alias = true;
    for sign in [-1.0, 1.0] {
        let mut petal = PathBuilder::new();
        petal.move_to(x, y + r * 0.36);
        petal.cubic_to(x + sign * r * wing * 1.9, y + r * 1.2, x + sign * r * wing * 1.4, y - r * 1.5, x, y - r * 0.2);
        petal.close();
        paint.set_color(Color::from_rgba8(208, 157, 250, (255.0 * opacity) as u8));
        if let Some(path) = petal.finish() { dest.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None); }
    }
    paint.set_color(Color::from_rgba8(234, 255, 183, (255.0 * opacity) as u8));
    if let Some(path) = PathBuilder::from_circle(x, y, r * 0.2) { dest.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None); }
}

fn hunt(dest: &mut Pixmap, art: &Art, x: f32, foot: f32, s: f32, t: f32, costume: Costume) {
    // Toy rolls in, pauses just out of reach, then bounces away after the swat.
    let ball = if t < 1300.0 {
        0.52 - 0.27 * ease(phase(t, 20.0, 570.0)) + 0.034 * blend(phase(t, 800.0, 1300.0))
    } else {
        0.284 + 0.40 * ease(phase(t, 1390.0, 2180.0))
    };
    let bounce = if (1390.0..2100.0).contains(&t) {
        let p = phase(t, 1390.0, 2100.0);
        (p * std::f32::consts::TAU).sin().abs() * (1.0 - p) * s * 0.13
    } else { 0.0 };
    yarn(dest, x + ball * s, foot - s * 0.06 - bounce, s * 0.049, t,
        ease(phase(t, 20.0, 145.0)) * (1.0 - phase(t, 1870.0, 2190.0)));

    let (frame, ground, side, jump) = if t < 1100.0 {
        (0, 0.82, -0.16 + blend(phase(t, 310.0, 1050.0)) * 0.085, 0.0)
    } else if t < 1385.0 {
        let p = phase(t, 1100.0, 1385.0);
        (1, 0.76, -0.075 + p * 0.233, (p * std::f32::consts::PI).sin() * 0.18)
    } else if t < 1640.0 {
        (2, 0.825, 0.158, 0.0)
    } else {
        (0, 0.82, 0.158 * (1.0 - blend(phase(t, 2420.0, 3140.0))), 0.0)
    };
    draw(dest, &art.frames[frame], x + s * side, foot - s * jump, s, ground,
        ease(phase(t, 0.0, 180.0)) * (1.0 - blend(phase(t, 3140.0, 3400.0))), None, (costume, frame));
}

fn bath(dest: &mut Pixmap, art: &Art, x: f32, foot: f32, s: f32, t: f32, costume: Costume) {
    // Wet the paw, then lift it over an ear. The rests make the two passes read as grooming.
    let wiping = (610.0..1120.0).contains(&t) || (1750.0..2290.0).contains(&t);
    let frame = if wiping { 4 } else { 3 };
    let shift = if wiping { 0.023 * s } else { -0.011 * s };
    let lean = (t / 145.0).sin() * s * 0.007;
    let opacity = ease(phase(t, 0.0, 160.0)) * (1.0 - blend(phase(t, 2800.0, 3060.0)));
    draw(dest, &art.frames[frame], x + shift + lean, foot, s, 0.865, opacity, None, (costume, frame));
}

fn cardboard(dest: &mut Pixmap, art: &Art, x: f32, foot: f32, s: f32, t: f32, costume: Costume) {
    let opacity = ease(phase(t, 0.0, 180.0)) * (1.0 - phase(t, 3500.0, 3760.0));
    let lift = if t < 1760.0 {
        0.455 * ease(phase(t, 425.0, 880.0)) - 0.035 * blend(phase(t, 900.0, 1180.0))
    } else if t < 2460.0 {
        0.42 * (1.0 - ease(phase(t, 1760.0, 2070.0))) + 0.32 * ease(phase(t, 2230.0, 2450.0))
    } else {
        0.32 * (1.0 - ease(phase(t, 2880.0, 3270.0)))
    };
    if lift >= 0.418 && t < 1760.0 {
        draw(dest, &art.frames[5], x, foot, s, 0.87, opacity, None, (costume, 5));
        return;
    }
    draw(dest, &art.cardboard, x, foot, s, 0.87, opacity, None, (Costume::None, 5));
    if lift > 0.006 {
        let cut = foot - s * 0.31;
        let clip = Rect::from_ltrb(x - s * 0.47, (foot - s * 1.06).max(0.0), x + s * 0.47, cut);
        if let Some((mut mask, rect)) = Mask::new(dest.width(), dest.height()).zip(clip) {
            mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, Transform::identity());
            draw(dest, &art.box_cat, x, foot + (0.42 - lift).max(0.0) * s, s, 0.87, opacity, Some(&mask), (costume, 5));
        }
    }
}

fn yarn(dest: &mut Pixmap, x: f32, y: f32, r: f32, t: f32, opacity: f32) {
    if opacity <= 0.01 { return; }
    let a = (opacity * 255.0) as u8;
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(181, 255, 42, a));
    paint.anti_alias = true;
    if let Some(ball) = PathBuilder::from_circle(x, y, r) {
        dest.fill_path(&ball, &paint, FillRule::Winding, Transform::identity(), None);
    }
    paint.set_color(Color::from_rgba8(53, 74, 24, a));
    let mut thread = PathBuilder::new();
    thread.move_to(x - r * 0.69, y - r * 0.54);
    thread.quad_to(x + r * 0.38, y - r * 0.04, x + r * 0.64, y + r * 0.58);
    thread.move_to(x - r * 0.88, y - r * 0.08);
    thread.quad_to(x + r * 0.04, y + r * 0.19, x + r * 0.27, y + r * 0.83);
    if let Some(path) = thread.finish() {
        let stroke = Stroke { width: r * 0.22, ..Default::default() };
        dest.stroke_path(&path, &paint, &stroke, Transform::from_rotate_at(t * 0.34, x, y), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn she_keeps_busy_without_repeating_herself() {
        let mut life = Life::default();
        let (mut done, mut times) = (Vec::new(), Vec::new());
        let mut was_active = false;
        for step in 0..36_000 {
            let now = step as f32 * 100.0;
            let act = life.update(now, false, true, false, true)
                .or_else(|| life.active.filter(|_| !was_active).map(|(scene, _)| Act::Scene(scene)));
            was_active = life.active();
            if let Some(act) = act {
                done.push(act);
                times.push(now);
            }
        }
        assert!(done.windows(3).all(|w| w[0] != w[1] && w[0] != w[2] && w[1] != w[2]), "{done:?}");
        assert!(ACTS.iter().all(|act| done.contains(act)), "{done:?}");
        let longest = times.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max);
        assert!(longest <= GAP + GAP_SPREAD as f32 + 9100.0, "{longest}");
    }

    #[test]
    fn no_stroll_when_she_cannot_and_nothing_when_not_allowed() {
        let mut life = Life::default();
        assert!((0..500).all(|_| life.pick(true, false) != Act::Stroll));
        let mut life = Life::default();
        assert_eq!(life.update(60_000.0, false, false, false, true), None);
        assert!(!life.active());
    }
}
