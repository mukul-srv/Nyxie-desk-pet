//! Sprite motion for the final Nyxie design. Source colors and alpha are retained.

use std::sync::OnceLock;

use tiny_skia::{FilterQuality, IntRect, Pixmap, PixmapPaint, Transform};
use crate::costume::Costume;
use crate::pet_life::{Life, Scene};

const SOURCE: &str = "Nyxie's embedded design art";
pub const CANONICAL_PNG: &[u8] = include_bytes!("../../design/canonical_pose.png");
pub const FIT: f32 = 176.0 * 0.95 * 0.95;
const REACTION_MS: f32 = 170.0;
const SETTLE_MS: f32 = 240.0;
const PEEK_MS: f32 = 1600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Curious,
    SlowBlink,
    Celebrate,
    Alert,
    Sleepy,
    Affection,
    Showtime,
}

impl Reaction {
    pub fn sound(self) -> crate::sound::Sound {
        use crate::sound::Sound;
        match self {
            Self::Curious => Sound::Mrrp,
            Self::SlowBlink => Sound::Purr,
            Self::Celebrate => Sound::Chirp,
            Self::Alert => Sound::Hiss,
            Self::Sleepy => Sound::Yawn,
            Self::Affection => Sound::Purr,
            Self::Showtime => Sound::Chirp,
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "curious" => Some(Self::Curious),
            "slow blink" => Some(Self::SlowBlink),
            "celebrate" => Some(Self::Celebrate),
            "alert" => Some(Self::Alert),
            "sleepy" | "yawn" => Some(Self::Sleepy),
            "head scritch" | "scritch" | "pet you" => Some(Self::Affection),
            "costume trick" | "show off" | "show off your costume" => Some(Self::Showtime),
            _ => None,
        }
    }

    fn duration(self) -> f32 {
        match self {
            Self::Curious => 750.0,
            Self::SlowBlink => 620.0,
            Self::Celebrate => 490.0,
            Self::Alert => 540.0,
            Self::Sleepy => 760.0,
            Self::Affection => 700.0,
            Self::Showtime => 950.0,
        }
    }
}

pub struct Attention {
    listening: bool,
    changed_at: f32,
    from: f32,
}

impl Default for Attention {
    fn default() -> Self {
        Self {
            listening: false,
            changed_at: -SETTLE_MS,
            from: 0.0,
        }
    }
}

impl Attention {
    pub fn set_listening(&mut self, listening: bool, now: f32) {
        if self.listening != listening {
            self.from = self.lift(now);
            self.listening = listening;
            self.changed_at = now;
        }
    }

    fn lift(&self, now: f32) -> f32 {
        let elapsed = now - self.changed_at;
        let ease_out = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
        if self.listening {
            if elapsed < REACTION_MS {
                self.from + (1.0 - self.from) * ease_out(elapsed / REACTION_MS)
            } else {
                1.0 - 0.28 * ease_out((elapsed - REACTION_MS) / SETTLE_MS)
            }
        } else {
            self.from * (1.0 - ease_out(elapsed / SETTLE_MS))
        }
    }

    pub fn active(&self, now: f32) -> bool {
        self.listening || (self.from > 0.0 && now - self.changed_at < SETTLE_MS)
    }
}

struct Rig {
    canonical: Pixmap,
    body: Pixmap,
    tail: Pixmap,
    eyes_open: EyeRig,
    eyes_closed: Pixmap,
    mouth: Pixmap,
}

/// The source has transparent pupil cutouts. Recover their alpha and fill only
/// those pixels from nearby orange artwork. The lid silhouette stays in place.
struct EyeRig {
    neutral: Pixmap,
    apertures: Pixmap,
    pupils: Vec<u8>,
}

impl EyeRig {
    // All parts are registered on the same 384 px square.
    const X: i32 = 122;
    const Y: i32 = 152;
    const W: usize = 134;
    const H: usize = 35;

    fn new(sprite: &Pixmap) -> Self {
        let bounds = IntRect::from_xywh(Self::X, Self::Y, Self::W as u32, Self::H as u32).unwrap();
        let neutral = sprite.clone_rect(bounds).expect(SOURCE);
        let mut apertures = neutral.clone();
        let mut pupils = vec![0; Self::W * Self::H];
        for (left, right) in [(146, 173), (211, 236)] {
            let left = left - Self::X as usize;
            let right = right - Self::X as usize;
            for y in 0..Self::H {
                let row = y * Self::W;
                let a = &neutral.data()[(row + left) * 4..(row + left + 1) * 4];
                let b = &neutral.data()[(row + right) * 4..(row + right + 1) * 4];
                if a[3].min(b[3]) < 24 { continue; }
                for x in left + 1..right {
                    let fill = std::array::from_fn::<_, 4, _>(|channel| {
                        let t = (x - left) as f32 / (right - left) as f32;
                        (f32::from(a[channel]) * (1.0 - t) + f32::from(b[channel]) * t).round() as u8
                    });
                    let pixel = (row + x) * 4;
                    let original_alpha = neutral.data()[pixel + 3];
                    if original_alpha >= fill[3] { continue; }
                    let missing = u16::from(fill[3] - original_alpha);
                    pupils[row + x] = (missing * 255 / u16::from(fill[3])) as u8;
                    apertures.data_mut()[pixel..pixel + 4].copy_from_slice(&fill);
                }
            }
        }
        // The pupils continue behind the eyelid. Extend their top profile so a
        // downward look cannot reveal a detached black spot under the lid.
        let pupil_top = (160 - Self::Y) as usize;
        for y in 0..pupil_top {
            let (upper, profile) = pupils.split_at_mut(pupil_top * Self::W);
            upper[y * Self::W..(y + 1) * Self::W].copy_from_slice(&profile[..Self::W]);
        }
        Self { neutral, apertures, pupils }
    }

    fn draw(&self, layer: &mut Pixmap, paint: &PixmapPaint, pose: Transform, gaze: (f32, f32), tint: Option<[u8; 3]>) {
        let dx = (gaze.0.clamp(-1.0, 1.0) * 13.0).round() as i32;
        let dy = (gaze.1.clamp(-1.0, 1.0) * 4.0).round() as i32;
        let transform = Transform::from_translate(Self::X as f32, Self::Y as f32).post_concat(pose);
        if dx == 0 && dy == 0 && tint.is_none() {
            layer.draw_pixmap(0, 0, self.neutral.as_ref(), paint, transform, None);
            return;
        }
        let mut eyes = if dx == 0 && dy == 0 { self.neutral.clone() } else { self.apertures.clone() };
        for (i, pixel) in eyes.data_mut().chunks_exact_mut(4).enumerate() {
            let x = (i % Self::W) as i32 - dx;
            let y = ((i / Self::W) as i32 - dy).max(0);
            if pixel[3] == 0 { continue; }
            if (dx != 0 || dy != 0) && (0..Self::W as i32).contains(&x) && y < Self::H as i32 {
                let coverage = 255 - u16::from(self.pupils[y as usize * Self::W + x as usize]);
                for channel in pixel.iter_mut() { *channel = (u16::from(*channel) * coverage / 255) as u8; }
            }
            if let Some(tint) = tint {
                let brightness = u16::from(pixel[0].max(pixel[1]).max(pixel[2]));
                for (channel, value) in pixel[..3].iter_mut().zip(tint) { *channel = (u16::from(value) * brightness / 255) as u8; }
            }
        }
        layer.draw_pixmap(0, 0, eyes.as_ref(), paint, transform, None);
    }
}

fn sprite(bytes: &[u8]) -> Pixmap {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).expect(SOURCE);
    let image = image
        .resize(384, 384, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let (w, h) = image.dimensions();
    let mut pixmap = Pixmap::new(w, h).expect(SOURCE);
    for (dst, src) in pixmap.data_mut().chunks_exact_mut(4).zip(image.pixels()) {
        let alpha = u32::from(src[3]);
        for c in 0..3 {
            dst[c] = ((u32::from(src[c]) * alpha + 127) / 255) as u8;
        }
        dst[3] = src[3];
    }
    pixmap
}

fn rig() -> &'static Rig {
    static RIG: OnceLock<Rig> = OnceLock::new();
    RIG.get_or_init(|| Rig {
        canonical: sprite(CANONICAL_PNG),
        body: sprite(include_bytes!("../../design/parts/body.png")),
        tail: sprite(include_bytes!("../../design/parts/tail.png")),
        eyes_open: EyeRig::new(&sprite(include_bytes!("../../design/parts/eyes_open.png"))),
        eyes_closed: sprite(include_bytes!("../../design/parts/eyes_closed.png")),
        mouth: sprite(include_bytes!("../../design/parts/mouth.png")),
    })
}

#[derive(Clone, Copy)]
pub struct Appearance {
    /// Normalized pointer direction, smoothed by the overlay.
    pub gaze: (f32, f32),
    pub speaking: bool,
    pub reduced_motion: bool,
    pub costume: Costume,
}

fn draw_idle(
    layer: &mut Pixmap,
    center: (f32, f32),
    size: f32,
    now: f32,
    attention: &Attention,
    appearance: Appearance,
    opacity: f32,
) {
    let art = rig();
    let scale = size / art.canonical.width() as f32;
    let base = Transform::from_scale(scale, scale)
        .post_translate(center.0 - size * 0.5, center.1 - size * 0.5);
    let mut paint = PixmapPaint::default();
    paint.quality = FilterQuality::Bilinear;
    paint.opacity = opacity;
    if appearance.reduced_motion {
        appearance.costume.draw_cape(layer, base, 0.0, opacity);
        if attention.listening || appearance.costume.lens_color().is_some() {
            for part in [&art.tail, &art.body, &art.mouth] {
                layer.draw_pixmap(0, 0, part.as_ref(), &paint, base, None);
            }
            art.eyes_open.draw(layer, &paint, base, (0.0, 0.0), appearance.costume.lens_color());
        } else {
            layer.draw_pixmap(0, 0, art.canonical.as_ref(), &paint, base, None);
        }
        appearance.costume.draw(layer, base, opacity);
        return;
    }

    let lift = attention.lift(now);
    let breath = (now / 670.0).sin() * (1.0 - lift) * 0.009;
    let feet = center.1 + size * 0.396;
    let stretch = 1.0 + breath + lift * 0.065;
    let pose = base
        .post_scale(1.0, stretch)
        .post_translate(0.0, feet * (1.0 - stretch));
    let tail_angle = (now / 300.0).sin() * (1.0 - lift) * 2.0 + lift * 9.0;
    let tail = pose.post_rotate_at(tail_angle, center.0 - size * 0.17, feet - size * 0.046);
    let blink = !attention.active(now) && (now + 3000.0).rem_euclid(4100.0) < 110.0;
    let eye_height = 1.0 + lift * 0.36;
    let eye_center = (center.1 - size * 0.053 - feet) * stretch + feet;
    let eye_pose = pose
        .post_scale(1.0, eye_height)
        .post_translate(0.0, eye_center * (1.0 - eye_height));
    let mouth_pose = if appearance.speaking && !attention.active(now) {
        let height = 1.0 + (0.5 + 0.5 * (now / 90.0).sin()) * 0.8;
        // Scale around the top of the small painted mouth to leave the eyes clear.
        let lip = (center.1 - size * 0.022 - feet) * stretch + feet;
        pose.post_scale(1.0, height)
            .post_translate(0.0, lip * (1.0 - height))
    } else {
        pose
    };
    let cape_sway = (now / 430.0).sin() * (1.25 + lift);
    appearance.costume.draw_cape(layer, pose, cape_sway, opacity);
    for (part, transform) in [
        (&art.tail, tail),
        (&art.body, pose),
        (&art.mouth, mouth_pose),
    ] {
        layer.draw_pixmap(0, 0, part.as_ref(), &paint, transform, None);
    }
    if blink {
        layer.draw_pixmap(0, 0, art.eyes_closed.as_ref(), &paint, eye_pose, None);
    } else {
        art.eyes_open.draw(layer, &paint, eye_pose, appearance.gaze, appearance.costume.lens_color());
    }
    appearance.costume.draw(layer, pose, opacity);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Idle,
    Sleeping,
    Waking,
    Walking,
    Stopping,
}

pub struct Motion {
    activity: Activity,
    changed_at: f32,
    left: bool,
    peek_at: Option<f32>,
    reaction: Option<(Reaction, f32)>,
    life: Life,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            activity: Activity::Idle,
            changed_at: 0.0,
            left: false,
            peek_at: None,
            reaction: None,
            life: Life::default(),
        }
    }
}

impl Motion {
    pub fn perform(&mut self, scene: Scene) {
        self.peek_at = None;
        self.reaction = None;
        self.life.request(scene);
    }

    pub fn scene_active(&self) -> bool {
        self.life.active()
    }

    pub fn update_life(&mut self, now: f32, interrupt: bool, ambient: bool) {
        let ambient = ambient && !self.is_peeking(now) && !self.reacting(now);
        self.life.update(now, interrupt, ambient);
    }

    pub fn cancel_play(&mut self) {
        self.life.cancel();
        self.peek_at = None;
        self.reaction = None;
    }

    pub fn update(&mut self, now: f32, sleepy: bool, walking: bool, voice_active: bool) {
        use Activity::*;
        if voice_active { self.reaction = None; }
        if voice_active || !self.is_peeking(now) {
            self.peek_at = None;
        }
        let elapsed = now - self.changed_at;
        let next = match self.activity {
            _ if voice_active => Idle,
            _ if sleepy => Sleeping,
            Sleeping if elapsed < 320.0 => Idle,
            Sleeping => Waking,
            Waking if elapsed < 420.0 => Waking,
            _ if walking => Walking,
            Walking => Stopping,
            Stopping if elapsed < 220.0 => Stopping,
            _ => Idle,
        };
        if next != self.activity {
            self.activity = next;
            self.changed_at = now;
        }
    }

    pub fn start_peek(&mut self, now: f32) {
        self.life.cancel();
        self.reaction = None;
        self.peek_at = Some(now);
    }

    pub fn react(&mut self, reaction: Reaction, now: f32) {
        self.life.cancel();
        self.peek_at = None;
        self.reaction = Some((reaction, now));
    }

    pub fn reacting(&self, now: f32) -> bool {
        self.reaction.is_some_and(|(kind, at)| now - at < kind.duration())
    }

    pub fn is_peeking(&self, now: f32) -> bool {
        self.peek_at.is_some_and(|start| now - start < PEEK_MS)
    }

    pub fn advancing(&self, now: f32) -> bool {
        self.activity == Activity::Walking && now - self.changed_at >= 220.0
    }

    pub fn face_travel(&mut self, dx: f32) {
        if dx.abs() > 0.01 {
            self.left = dx < 0.0;
        }
    }

    pub fn draw(
        &self,
        layer: &mut Pixmap,
        center: (f32, f32),
        size: f32,
        now: f32,
        attention: &Attention,
        mut appearance: Appearance,
    ) {
        if self.life.active() && !attention.active(now) && !appearance.speaking {
            if let Some(gaze) = self.life.butterfly_gaze(now) { appearance.gaze = gaze; }
            let outgoing = self.life.idle_mix(now, appearance.reduced_motion);
            if outgoing > 0.01 {
                draw_idle(layer, center, size, now, attention, appearance, outgoing);
            }
            self.life.draw(layer, center, size, now, appearance.reduced_motion, appearance.costume);
            return;
        }
        if let Some((kind, start)) = self.reaction.filter(|_| self.reacting(now)) {
            if !attention.active(now) {
                self.draw_reaction(layer, center, size, kind, (now - start) / kind.duration(), appearance);
                return;
            }
        }
        if attention.active(now)
            || appearance.speaking
            || !self.draw_activity(layer, center, size, now, appearance.reduced_motion, appearance.costume)
        {
            draw_idle(layer, center, size, now, attention, appearance, 1.0);
        }
    }

    fn draw_reaction(
        &self,
        layer: &mut Pixmap,
        center: (f32, f32),
        size: f32,
        kind: Reaction,
        progress: f32,
        appearance: Appearance,
    ) {
        let reduced = appearance.reduced_motion;
        let progress = progress.clamp(0.0, 1.0);
        let rise = 1.0 - (1.0 - (progress / 0.27).min(1.0)).powi(3);
        let settle = 1.0 - ((progress - 0.46) / 0.54).clamp(0.0, 1.0).powi(2);
        let amount = rise * settle;
        let art = rig();
        let scale = size / art.canonical.width() as f32;
        let base = Transform::from_scale(scale, scale)
            .post_translate(center.0 - size * 0.5, center.1 - size * 0.5);
        let mut paint = PixmapPaint::default();
        paint.quality = FilterQuality::Bilinear;
        let blink = (matches!(kind, Reaction::SlowBlink | Reaction::Sleepy) && (0.21..0.67).contains(&progress))
            || (kind == Reaction::Affection && (0.12..0.62).contains(&progress));
        let (body, tail, glance) = if reduced {
            (base, base, 0.0)
        } else {
            let feet = center.1 + size * 0.396;
            let (tilt, hop, flick, gaze) = match kind {
                Reaction::Curious => (-5.0, 0.0, 5.0, 2.0),
                Reaction::SlowBlink => (0.0, 0.0, -2.5, 0.0),
                Reaction::Celebrate => (1.8, -6.0, 16.0, 0.0),
                Reaction::Alert => (2.0, 0.0, -11.0, -2.0),
                Reaction::Sleepy => (-1.3, 0.8, -2.0, 0.0),
                Reaction::Affection => (-2.4, -1.4, 7.0, 0.0),
                Reaction::Showtime => (4.0, -7.0, 11.0, -1.0),
            };
            let body = base.post_rotate_at(tilt * amount, center.0, feet)
                .post_translate(0.0, hop * amount * size / FIT);
            let tail = body.post_rotate_at(flick * amount, center.0 - size * 0.17, feet - size * 0.046);
            (body, tail, gaze * amount * 0.28)
        };
        let mouth = if kind == Reaction::Sleepy && !reduced {
            let lip = center.1 - size * 0.022;
            body.post_scale(1.0, 1.0 + amount * 1.6).post_translate(0.0, -lip * amount * 1.6)
        } else {
            body
        };
        appearance.costume.draw_cape(layer, body, if reduced { 0.0 } else { -6.0 * amount }, 1.0);
        for (part, transform) in [(&art.tail, tail), (&art.body, body), (&art.mouth, mouth)] {
            layer.draw_pixmap(0, 0, part.as_ref(), &paint, transform, None);
        }
        if blink {
            layer.draw_pixmap(0, 0, art.eyes_closed.as_ref(), &paint, body, None);
        } else {
            let gaze = if reduced { (0.0, 0.0) } else { (appearance.gaze.0 + glance, appearance.gaze.1) };
            art.eyes_open.draw(layer, &paint, body, gaze, appearance.costume.lens_color());
        }
        appearance.costume.draw(layer, body, 1.0);
        match kind {
            Reaction::Affection => crate::pet_fx::heart(layer, center, size, progress, reduced),
            Reaction::Showtime => crate::pet_fx::costume_trick(layer, center, size, progress, reduced, appearance.costume),
            _ => {}
        }
    }

    fn draw_activity(
        &self,
        layer: &mut Pixmap,
        center: (f32, f32),
        size: f32,
        now: f32,
        reduced_motion: bool,
        costume: Costume,
    ) -> bool {
        use Activity::*;
        let elapsed = now - self.changed_at;
        let (pose, left) = if let Some(start) = self.peek_at.filter(|_| self.is_peeking(now)) {
            let progress = (now - start) / PEEK_MS;
            let pose = if reduced_motion {
                &poses().peek[2]
            } else {
                // Crouch, emerge, hold, then duck back down.
                &poses().peek[match progress {
                    p if p < 0.12 || p >= 0.93 => 0,
                    p if p < 0.27 || p >= 0.81 => 1,
                    _ => 2,
                }]
            };
            (pose, false)
        } else {
            match self.activity {
                Idle => return false,
                Sleeping => {
                    let i = if reduced_motion || elapsed >= 470.0 {
                        2
                    } else if elapsed >= 210.0 {
                        1
                    } else {
                        0
                    };
                    (&poses().sleep[i], false)
                }
                Waking if reduced_motion => return false,
                Waking => {
                    let pose = if elapsed < 260.0 {
                        &poses().stretch
                    } else {
                        &poses().sleep[0]
                    };
                    (pose, false)
                }
                Walking => {
                    let art = poses();
                    let pose = if reduced_motion {
                        &art.stand[1]
                    } else if elapsed < 110.0 {
                        &art.stand[0]
                    } else if elapsed < 220.0 {
                        &art.stand[1]
                    } else {
                        &art.walk[((elapsed - 220.0) / 135.0) as usize % 4]
                    };
                    (pose, self.left)
                }
                Stopping if reduced_motion => return false,
                Stopping => (&poses().stand[usize::from(elapsed < 110.0)], self.left),
            }
        };

        draw_pose(layer, pose, center, size, left, costume, 1.0);
        true
    }
}

fn draw_pose(layer: &mut Pixmap, pose: &Pose, center: (f32, f32), size: f32, left: bool, costume: Costume, opacity: f32) {
    // Register the painted pose to the same ground line as the rig.
    let scale = size / pose.image.width() as f32;
    let x = center.0 + if left { size * 0.5 } else { -size * 0.5 };
    let foot = center.1 + size * 0.396;
    let transform = Transform::from_scale(if left { -scale } else { scale }, scale)
        .post_translate(x, foot - size * pose.ground);
    let paint = PixmapPaint { opacity, quality: FilterQuality::Bilinear, ..Default::default() };
    layer.draw_pixmap(0, 0, pose.image.as_ref(), &paint, transform, None);
    let normalized = Transform::from_scale(pose.image.width() as f32, pose.image.height() as f32).post_concat(transform);
    costume.draw_torso(layer, normalized, pose.torso, opacity, None);
    costume.draw_headwear(layer, normalized, pose.head, opacity, None);
}

/// Every painted pose in one costume, for checking outfit registration.
pub(crate) fn pose_sheet(costume: Costume) -> Pixmap {
    let art = poses();
    let all = art.sleep.iter().chain([&art.stretch]).chain(&art.stand).chain(&art.walk).chain(&art.peek);
    let mut sheet = Pixmap::new(7 * 160, 2 * 160).expect(SOURCE);
    for (index, pose) in all.enumerate() {
        let center = ((index % 7) as f32 * 160.0 + 80.0, (index / 7) as f32 * 160.0 + 76.0);
        draw_pose(&mut sheet, pose, center, 154.0, false, costume, 1.0);
    }
    sheet
}

pub(crate) fn draw_nap(layer: &mut Pixmap, center: (f32, f32), size: f32, elapsed: f32, reduced: bool, costume: Costume) {
    let (image, alpha) = if reduced {
        (&poses().sleep[2], 1.0)
    } else {
        let pose = match elapsed {
            t if t < 210.0 => &poses().sleep[0],
            t if t < 460.0 => &poses().sleep[1],
            t if t < 5070.0 => &poses().sleep[2],
            _ => &poses().stretch,
        };
        let alpha = (elapsed / 170.0).clamp(0.0, 1.0) * ((5600.0 - elapsed) / 250.0).clamp(0.0, 1.0);
        (pose, alpha)
    };
    draw_pose(layer, image, center, size, false, costume, alpha);
    crate::pet_fx::sleep_marks(layer, center, size, elapsed, reduced);
}

struct Pose {
    image: Pixmap,
    ground: f32,
    head: (f32, f32, f32),
    torso: (f32, f32, f32, f32),
}

struct Poses {
    sleep: [Pose; 3],
    stretch: Pose,
    stand: [Pose; 2],
    walk: [Pose; 4],
    peek: [Pose; 3],
}

fn poses() -> &'static Poses {
    static POSES: OnceLock<Poses> = OnceLock::new();
    macro_rules! pose {
        ($file:literal, $ground:expr, $head:expr, $torso:expr) => {
            Pose {
                image: sprite(include_bytes!(concat!(
                    "../../design/color-matched/",
                    $file,
                    ".png"
                ))),
                ground: $ground,
                head: $head,
                torso: $torso,
            }
        };
    }
    POSES.get_or_init(|| Poses {
        sleep: [
            pose!("batch1/sleep_01_lower", 0.8945, (0.63, 0.53, 0.90), (0.60, 0.74, 0.28, 0.17)),
            pose!("batch1/sleep_02_tuck", 0.8945, (0.62, 0.66, 0.86), (0.58, 0.79, 0.26, 0.13)),
            pose!("batch1/sleep_03_curled", 0.8965, (0.57, 0.72, 0.80), (0.30, 0.74, 0.26, 0.18)),
        ],
        stretch: pose!("batch1/wake_01_stretch", 0.8926, (0.58, 0.65, 0.70), (0.30, 0.64, 0.24, 0.22)),
        stand: [
            pose!("batch2/stand_01_rise", 0.7153, (0.67, 0.39, 0.59), (0.50, 0.58, 0.26, 0.17)),
            pose!("batch2/stand_02_ready", 0.7552, (0.68, 0.37, 0.60), (0.45, 0.55, 0.30, 0.18)),
        ],
        walk: [
            pose!("batch2/walk_01_contact", 0.7472, (0.68, 0.43, 0.63), (0.45, 0.55, 0.32, 0.17)),
            pose!("batch2/walk_02_weight", 0.7560, (0.66, 0.42, 0.62), (0.47, 0.55, 0.28, 0.17)),
            pose!("batch2/walk_03_passing", 0.8038, (0.68, 0.40, 0.65), (0.43, 0.57, 0.32, 0.18)),
            pose!("batch2/walk_04_reach", 0.7512, (0.69, 0.43, 0.61), (0.45, 0.55, 0.32, 0.17)),
        ],
        peek: [
            pose!("batch3/peek_01_crouch", 0.8945, (0.69, 0.66, 0.74), (0.39, 0.74, 0.28, 0.18)),
            pose!("batch3/peek_02_emerge", 0.8945, (0.73, 0.53, 0.75), (0.41, 0.69, 0.32, 0.18)),
            pose!("batch3/peek_03_hold", 0.8945, (0.65, 0.64, 0.77), (0.33, 0.74, 0.26, 0.18)),
        ],
    })
}
