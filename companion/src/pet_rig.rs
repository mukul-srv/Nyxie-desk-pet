//! The sitting cat as layered parts (assets/nyxie/parts), each moving on its own.
//! A `Pose` is whole numbers only: equal poses draw identical pixels, so the
//! overlay can skip a frame in which nothing moved.

use std::sync::OnceLock;

use tiny_skia::{FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

const SOURCE: &str = "Nyxie's embedded rig art";
/// The 384 px design square the costumes are registered on.
pub const CANVAS: f32 = 384.0;
/// Rig canvas px to 1254 px design art, matched on the eyes.
const FIT_SCALE: f32 = 0.76;
const FIT_ORIGIN: (f32, f32) = (181.0, 173.0);
const TO_CANVAS: f32 = CANVAS / 1254.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Face {
    #[default]
    Neutral,
    Happy,
    Surprised,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pose {
    /// -2..=2
    pub breath: i8,
    /// Listening lift, in sixteenths.
    pub lift: u8,
    /// Degrees.
    pub tail: i8,
    pub ears: [i8; 2],
    /// Rig px the front paws are raised.
    pub paws: [u8; 2],
    pub blink: bool,
    pub face: Face,
    /// Mouth opening while speaking, 0..=4.
    pub talk: u8,
    /// Pointer direction, in quarters.
    pub gaze: [i8; 2],
}

/// The idle motions at `now` ms: tail swish, ear twitch, paw lift, blink, breath.
pub fn idle(now: f32, lift: f32) -> Pose {
    // Every change is a redraw: 12 steps a second is smooth enough at rest.
    let now = if lift == 0.0 { (now / 80.0).floor() * 80.0 } else { now };
    let mut pose = Pose {
        breath: ((now / 640.0).sin() * (1.0 - lift) * 2.0).round() as i8,
        lift: (lift * 16.0).round() as u8,
        blink: lift == 0.0 && (now + 3000.0).rem_euclid(4100.0) < 110.0,
        ..Default::default()
    };
    let swish = (now + 5000.0).rem_euclid(7000.0);
    let wave = if swish < 1600.0 { (swish / 1600.0 * std::f32::consts::TAU).sin() * 7.0 } else { 0.0 };
    pose.tail = (wave * (1.0 - lift) + lift * 9.0).round() as i8;
    // Left and right take turns.
    let ears = now + 900.0;
    if ears.rem_euclid(6800.0) < 200.0 {
        let right = (ears / 6800.0) as i64 % 2 == 1;
        pose.ears[usize::from(right)] = if right { 9 } else { -9 };
    }
    let paws = now + 4000.0;
    let raised = paws.rem_euclid(11_000.0);
    if raised < 800.0 && lift == 0.0 {
        let height = (raised / 800.0 * std::f32::consts::PI).sin() * 26.0;
        pose.paws[(paws / 11_000.0) as usize % 2] = (height / 2.0).round() as u8 * 2;
    }
    pose
}

struct Part {
    image: Pixmap,
    /// Top left on the 384 px square.
    x: f32,
    y: f32,
}

struct Art {
    tail: Part,
    body: Part,
    paws: [Part; 2],
    ears: [Part; 2],
    head: Part,
    half: [Part; 2],
    closed: [Part; 2],
    wide: [Part; 2],
    grin: Part,
}

fn point(x: f32, y: f32) -> (f32, f32) {
    ((FIT_ORIGIN.0 + x * FIT_SCALE) * TO_CANVAS, (FIT_ORIGIN.1 + y * FIT_SCALE) * TO_CANVAS)
}

/// Decode and scale the parts before the first frame needs them.
pub fn warm() {
    art();
}

/// Where the paws meet the ground, for breathing.
pub fn ground() -> f32 {
    point(0.0, 1300.0).1
}

/// How far the head leans toward the pointer, in canvas px. Costumes follow it.
pub fn head_shift(gaze: [i8; 2]) -> (f32, f32) {
    (f32::from(gaze[0]) * 1.5, f32::from(gaze[1]) * 0.75)
}

/// Scale a part to its final size once.
fn part(png: &[u8], (left, top, scale): (f32, f32, f32)) -> Part {
    let source = image::load_from_memory_with_format(png, image::ImageFormat::Png).expect(SOURCE);
    let factor = scale * FIT_SCALE * TO_CANVAS;
    let (w, h) = (
        (source.width() as f32 * factor).round().max(1.0) as u32,
        (source.height() as f32 * factor).round().max(1.0) as u32,
    );
    let small = source.resize_exact(w, h, image::imageops::FilterType::Lanczos3).into_rgba8();
    let mut image = Pixmap::new(w, h).expect(SOURCE);
    for (dst, src) in image.data_mut().chunks_exact_mut(4).zip(small.pixels()) {
        let alpha = u32::from(src[3]);
        for c in 0..3 {
            dst[c] = ((u32::from(src[c]) * alpha + 127) / 255) as u8;
        }
        dst[3] = src[3];
    }
    let (x, y) = point(left, top);
    Part { image, x, y }
}

fn art() -> &'static Art {
    static ART: OnceLock<Art> = OnceLock::new();
    ART.get_or_init(|| {
        let rig: serde_json::Value =
            serde_json::from_str(include_str!("../assets/nyxie/parts/rig.json")).expect(SOURCE);
        let place = |value: &serde_json::Value| {
            let number = |i: usize| value[i].as_f64().expect(SOURCE) as f32;
            (number(0), number(1), number(2))
        };
        macro_rules! png {
            ($name:literal) => {
                include_bytes!(concat!("../assets/nyxie/parts/", $name, ".png"))
            };
        }
        let body = |name: &str, bytes: &[u8]| part(bytes, place(&rig["parts"][name]));
        let eye = |face: &str, name: &str, bytes: &[u8]| part(bytes, place(&rig["faces"][face][name]));
        Art {
            tail: body("tail", png!("tail")),
            body: body("body", png!("body")),
            paws: [body("front_left", png!("front_left")), body("front_right", png!("front_right"))],
            ears: [body("ear_left", png!("ear_left")), body("ear_right", png!("ear_right"))],
            head: body("head", png!("head")),
            half: [
                eye("half", "eye_half_left", png!("eye_half_left")),
                eye("half", "eye_half_right", png!("eye_half_right")),
            ],
            closed: [
                eye("closed", "eye_closed_left", png!("eye_closed_left")),
                eye("closed", "eye_closed_right", png!("eye_closed_right")),
            ],
            wide: [
                eye("wide", "eye_wide_left", png!("eye_wide_left")),
                eye("wide", "eye_wide_right", png!("eye_wide_right")),
            ],
            // Not in the rig file: centred under the eyes.
            grin: part(png!("mouth_grin"), (479.0, 588.0, 1.2)),
        }
    })
}

/// Recolour the orange of an eye for costume lenses, keeping the pupils.
fn tinted(image: &Pixmap, tint: [u8; 3]) -> Pixmap {
    let mut eye = image.clone();
    for pixel in eye.data_mut().chunks_exact_mut(4) {
        let brightness = u16::from(pixel[0].max(pixel[1]).max(pixel[2]));
        for (channel, value) in pixel[..3].iter_mut().zip(tint) {
            *channel = (u16::from(value) * brightness / 255) as u8;
        }
    }
    eye
}

/// `base` maps the 384 px square to the target.
pub fn draw(target: &mut Pixmap, base: Transform, pose: Pose, lens: Option<[u8; 3]>, opacity: f32) {
    let art = art();
    let paint = PixmapPaint { opacity, quality: FilterQuality::Bilinear, ..Default::default() };
    let mut put = |part: &Part, image: &Pixmap, local: Transform| {
        let transform = Transform::from_translate(part.x, part.y).post_concat(local).post_concat(base);
        target.draw_pixmap(0, 0, image.as_ref(), &paint, transform, None);
    };
    let still = Transform::identity();
    let turn = |degrees: i8, (x, y): (f32, f32)| {
        let (x, y) = point(x, y);
        Transform::from_rotate_at(f32::from(degrees), x, y)
    };
    put(&art.tail, &art.tail.image, turn(pose.tail, (300.0, 1180.0)));
    put(&art.body, &art.body.image, still);
    for (paw, raised) in art.paws.iter().zip(pose.paws) {
        put(paw, &paw.image, Transform::from_translate(0.0, -f32::from(raised) * FIT_SCALE * TO_CANVAS));
    }
    let (hx, hy) = head_shift(pose.gaze);
    let head = Transform::from_translate(hx, hy);
    for ((ear, degrees), root) in art.ears.iter().zip(pose.ears).zip([(420.0, 330.0), (840.0, 330.0)]) {
        put(ear, &ear.image, turn(degrees, root).post_concat(head));
    }
    put(&art.head, &art.head.image, head);

    // The eyes travel a little further than the head carrying them.
    let look = Transform::from_translate(
        f32::from(pose.gaze[0]) * 3.0 * TO_CANVAS * 1.5 + hx,
        f32::from(pose.gaze[1]) * 1.5 * TO_CANVAS * 1.5 + hy,
    );
    let eyes = if pose.face == Face::Surprised {
        &art.wide
    } else if pose.blink {
        &art.closed
    } else {
        &art.half
    };
    // Listening opens the eyes a little taller.
    let stretch = 1.0 + f32::from(pose.lift) / 16.0 * 0.36;
    let eye_line = point(0.0, 517.0).1;
    let opened = Transform::from_row(1.0, 0.0, 0.0, stretch, 0.0, eye_line * (1.0 - stretch)).post_concat(look);
    for eye in eyes {
        match lens.filter(|_| !pose.blink) {
            Some(tint) => put(eye, &tinted(&eye.image, tint), opened),
            None => put(eye, &eye.image, opened),
        }
    }

    let talk = 1.0 + f32::from(pose.talk) * 0.2;
    if pose.face == Face::Happy {
        let top = art.grin.y;
        let open = Transform::from_row(1.0, 0.0, 0.0, 1.0 + (talk - 1.0) * 0.5, 0.0, -top * (talk - 1.0) * 0.5);
        put(&art.grin, &art.grin.image, open.post_concat(look));
    } else {
        // The small lime "^" nose, which the parts sheet does not have.
        let mut path = PathBuilder::new();
        let (left, bottom) = point(592.0, 598.0);
        let (middle, top) = point(630.0, 570.0);
        let (right, _) = point(668.0, 598.0);
        path.move_to(left, top + (bottom - top) * talk);
        path.line_to(middle, top);
        path.line_to(right, top + (bottom - top) * talk);
        if let Some(path) = path.finish() {
            let mut ink = Paint { anti_alias: true, ..Default::default() };
            ink.set_color_rgba8(190, 255, 20, (opacity * 255.0).round() as u8);
            let stroke = Stroke {
                width: 14.0 * FIT_SCALE * TO_CANVAS,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            target.stroke_path(&path, &ink, &stroke, look.post_concat(base), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(pose: Pose) -> Pixmap {
        let mut canvas = Pixmap::new(384, 384).unwrap();
        draw(&mut canvas, Transform::identity(), pose, None, 1.0);
        canvas
    }

    #[test]
    fn parts_load_and_each_motion_changes_the_picture() {
        let rest = picture(Pose::default());
        assert!(rest.data().iter().any(|&value| value != 0));
        for pose in [
            Pose { tail: 7, ..Default::default() },
            Pose { ears: [-9, 0], ..Default::default() },
            Pose { paws: [0, 26], ..Default::default() },
            Pose { blink: true, ..Default::default() },
            Pose { face: Face::Surprised, ..Default::default() },
            Pose { face: Face::Happy, ..Default::default() },
        ] {
            assert!(picture(pose).data() != rest.data(), "{pose:?}");
        }
    }

    #[test]
    fn idle_cat_rests_between_motions() {
        let poses: Vec<Pose> = (0..600).map(|frame| idle(frame as f32 * 40.0, 0.0)).collect();
        assert!(poses.iter().any(|pose| pose.tail != 0));
        assert!(poses.iter().any(|pose| pose.ears[0] != 0) && poses.iter().any(|pose| pose.ears[1] != 0));
        assert!(poses.iter().any(|pose| pose.paws[0] > 0) && poses.iter().any(|pose| pose.paws[1] > 0));
        assert!(poses.iter().any(|pose| pose.blink));
        let changes = poses.windows(2).filter(|pair| pair[0] != pair[1]).count();
        // 600 frames are 24 s: no more than about six redraws a second.
        assert!(changes <= 24 * 6, "redraws {changes} in 24 s");
    }
}
