//! Sprite motion for the final Nyxie design. Source colors and alpha are retained.

use std::sync::OnceLock;

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use crate::costume::Costume;
use crate::pet_life::{Act, Life, Scene};
use crate::pet_rig::{Face, Pose as Sitting};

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
    Duck,
    Perk,
    Startle,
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
            Self::Duck | Self::Perk | Self::Startle => Sound::Mrrp,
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
            "duck" => Some(Self::Duck),
            "perk up" => Some(Self::Perk),
            "startle" => Some(Self::Startle),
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
            Self::Duck => 900.0,
            Self::Perk => 900.0,
            Self::Startle => 800.0,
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

#[derive(Clone, Copy)]
pub struct Appearance {
    /// Normalized pointer direction, smoothed by the overlay.
    pub gaze: (f32, f32),
    pub speaking: bool,
    pub reduced_motion: bool,
    pub costume: Costume,
    pub face: Face,
}

/// Maps the rig's 384 px square onto the notch.
fn on_screen(center: (f32, f32), size: f32) -> Transform {
    let scale = size / crate::pet_rig::CANVAS;
    Transform::from_scale(scale, scale).post_translate(center.0 - size * 0.5, center.1 - size * 0.5)
}

fn sitting(now: f32, attention: &Attention, appearance: Appearance) -> Sitting {
    if appearance.reduced_motion {
        return Sitting { face: appearance.face, ..Default::default() };
    }
    let mut pose = crate::pet_rig::idle(now, attention.lift(now));
    pose.face = appearance.face;
    if appearance.speaking && !attention.active(now) {
        pose.talk = ((0.5 + 0.5 * (now / 90.0).sin()) * 4.0).round() as u8;
    }
    pose.gaze = [appearance.gaze.0, appearance.gaze.1].map(|look| (look.clamp(-1.0, 1.0) * 4.0).round() as i8);
    pose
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
    let pose = sitting(now, attention, appearance);
    // Breathing and listening stretch her up from the ground.
    let lift = f32::from(pose.lift) / 16.0;
    let stretch = 1.0 + f32::from(pose.breath) * 0.005 + lift * 0.065;
    let body = Transform::from_row(1.0, 0.0, 0.0, stretch, 0.0, crate::pet_rig::ground() * (1.0 - stretch))
        .post_concat(on_screen(center, size));
    let cape_sway = f32::from(pose.breath) * 0.7 + f32::from(pose.tail) * 0.1;
    appearance.costume.draw_cape(layer, body, cape_sway, opacity);
    crate::pet_rig::draw(layer, body, pose, appearance.costume.lens_color(), opacity);
    let (hx, hy) = crate::pet_rig::head_shift(pose.gaze);
    appearance.costume.draw(layer, body.pre_translate(hx, hy), opacity);
}

/// A frame that stays the same until something happens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frame {
    Sitting(Sitting),
    Asleep,
    /// Loaf or full stretch.
    Resting,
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
    /// When her current stroll ends, and which way round the edge it goes.
    stroll: (f32, f32),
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
            stroll: (0.0, 1.0),
        }
    }
}

impl Motion {
    pub fn perform(&mut self, scene: Scene) {
        self.peek_at = None;
        self.reaction = None;
        self.stroll.0 = 0.0;
        self.life.request(scene);
    }

    pub fn scene_active(&self) -> bool {
        self.life.active()
    }

    pub fn update_life(&mut self, now: f32, interrupt: bool, ambient: bool, night: bool, can_stroll: bool) {
        if interrupt {
            self.stroll.0 = 0.0;
        }
        let ambient = ambient && !self.is_peeking(now) && !self.reacting(now) && !self.strolling(now);
        match self.life.update(now, interrupt, ambient, night, can_stroll) {
            Some(Act::Peek) => self.peek_at = Some(now),
            Some(Act::Yawn) => self.reaction = Some((Reaction::Sleepy, now)),
            Some(Act::Stroll) => {
                let way = if self.life.random(2) == 0 { -1.0 } else { 1.0 };
                self.stroll = (now + 3000.0 + self.life.random(5000) as f32, way);
            }
            _ => {}
        }
    }

    pub fn strolling(&self, now: f32) -> bool {
        now < self.stroll.0
    }

    /// 1 or -1 around the screen edge.
    pub fn heading(&self, now: f32) -> f32 {
        if self.strolling(now) { self.stroll.1 } else { 1.0 }
    }

    pub fn cancel_play(&mut self) {
        self.life.cancel();
        self.peek_at = None;
        self.reaction = None;
        self.stroll.0 = 0.0;
    }

    pub fn update(&mut self, now: f32, sleepy: bool, walking: bool, voice_active: bool) {
        use Activity::*;
        // A notification startle outlives the bubble that announces it.
        if voice_active && !matches!(self.reaction, Some((Reaction::Startle, _))) { self.reaction = None; }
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
        self.stroll.0 = 0.0;
        self.peek_at = Some(now);
    }

    pub fn react(&mut self, reaction: Reaction, now: f32) {
        self.life.cancel();
        self.peek_at = None;
        self.stroll.0 = 0.0;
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

    /// What is on screen when it can be told apart cheaply, so an unchanged frame can be skipped.
    pub fn still(&self, now: f32, attention: &Attention, appearance: Appearance) -> Option<Frame> {
        if self.reacting(now) || self.is_peeking(now) || attention.active(now) || appearance.speaking {
            return None;
        }
        match self.activity {
            _ if self.life.held(now) => Some(Frame::Resting),
            _ if self.life.active() => None,
            Activity::Idle => Some(Frame::Sitting(sitting(now, attention, appearance))),
            Activity::Sleeping if now - self.changed_at >= 480.0 => Some(Frame::Asleep),
            _ => None,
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
        let base = on_screen(center, size);
        let blink = (matches!(kind, Reaction::SlowBlink | Reaction::Sleepy) && (0.21..0.67).contains(&progress))
            || (kind == Reaction::Affection && (0.12..0.62).contains(&progress));
        let (body, flick, glance) = if reduced {
            (base, 0.0, 0.0)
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
                Reaction::Duck => (0.0, 0.0, -12.0, 0.0),
                Reaction::Perk => (0.0, 0.0, 9.0, 0.0),
                Reaction::Startle => (-2.0, -9.0, 15.0, 0.0),
            };
            let body = base.post_rotate_at(tilt * amount, center.0, feet)
                .post_translate(0.0, hop * amount * size / FIT);
            // Ducking flattens her toward the ground; perking up stretches her.
            let height = 1.0 + amount * match kind {
                Reaction::Duck => -0.16,
                Reaction::Perk => 0.05,
                _ => 0.0,
            };
            let ground = crate::pet_rig::ground();
            let body = body.pre_concat(Transform::from_row(1.0, 0.0, 0.0, height, 0.0, ground * (1.0 - height)));
            (body, flick * amount, gaze * amount * 0.28)
        };
        let face = match kind {
            Reaction::Alert | Reaction::Duck | Reaction::Perk | Reaction::Startle => Face::Surprised,
            Reaction::Celebrate | Reaction::Affection | Reaction::Showtime => Face::Happy,
            _ => Face::Neutral,
        };
        let gaze = if reduced { [0.0, 0.0] } else { [appearance.gaze.0 + glance, appearance.gaze.1] };
        // Degrees the ears fold out (positive) or prick in.
        let fold = match kind {
            Reaction::Duck => 16.0,
            Reaction::Startle => 7.0,
            Reaction::Perk => -7.0,
            _ => 0.0,
        };
        let fold = if reduced { 0 } else { (fold * amount) as i8 };
        let pose = Sitting {
            ears: [-fold, fold],
            tail: flick.round() as i8,
            blink,
            face,
            // A yawn opens the mouth.
            talk: if kind == Reaction::Sleepy && !reduced { (amount * 8.0).round() as u8 } else { 0 },
            gaze: gaze.map(|look| (look.clamp(-1.0, 1.0) * 4.0).round() as i8),
            ..Default::default()
        };
        appearance.costume.draw_cape(layer, body, if reduced { 0.0 } else { -6.0 * amount }, 1.0);
        crate::pet_rig::draw(layer, body, pose, appearance.costume.lens_color(), 1.0);
        let (hx, hy) = crate::pet_rig::head_shift(pose.gaze);
        appearance.costume.draw(layer, body.pre_translate(hx, hy), 1.0);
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

/// Crouched like a loaf, or in a full stretch.
pub(crate) fn draw_rest(layer: &mut Pixmap, center: (f32, f32), size: f32, stretched: bool, costume: Costume, opacity: f32) {
    let pose = if stretched { &poses().stretch } else { &poses().sleep[0] };
    draw_pose(layer, pose, center, size, false, costume, opacity);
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
