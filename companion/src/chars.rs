//! Nyxie's exact character-sheet drawings, with a small raster rig for the
//! features that are separate shapes in the source art.

use std::sync::OnceLock;

use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

use crate::face::{Anim as Gesture, Mood};

const FIT: f32 = 176.0;
const LIME: [u8; 3] = [190, 255, 44];
const INK: [u8; 3] = [5, 7, 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Character {
    Nyxie,
}

/// Animation inputs computed by `Face` for the current frame.
pub struct Anim {
    pub now: f32,
    pub look_x: f32,
    pub look_y: f32,
    pub blink: f32,
    pub talk: f32,
    pub joy: f32,
    pub sparkles: f32,
    pub mood: Mood,
    pub gesture: Gesture,
    pub gesture_progress: f32,
}

#[derive(Clone, Copy)]
struct Region {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

struct Part {
    image: Pixmap,
    center: (f32, f32),
}

#[derive(Clone, Copy)]
enum MotionKind {
    Tail,
    Board,
    Cup,
}

struct MotionPart {
    image: Pixmap,
    pivot: (f32, f32),
    kind: MotionKind,
}

struct MotionMask {
    kind: MotionKind,
    polygon: &'static [(f32, f32)],
    pivot: (f32, f32),
}

struct Pose {
    body: Pixmap,
    eyes: Vec<Part>,
    mouth: Option<Part>,
    motion_parts: Vec<MotionPart>,
}

struct Sprites {
    idle: Pose,
    happy: Pose,
    surprised: Pose,
    grumpy: Pose,
    skate: Pose,
    sleep: Pose,
    angry: Pose,
    peek: Pose,
    tea: Pose,
    box_pose: Pose,
}

impl Pose {
    fn load(
        bytes: &'static [u8],
        eye_regions: &[Region],
        mouth_region: Option<Region>,
        lime_accents: &[Region],
        motion_masks: &[MotionMask],
    ) -> Self {
        let mut body =
            Pixmap::decode_png(bytes).expect("embedded Nyxie sprite must be a valid PNG");
        let mut eyes = Vec::new();
        for &region in eye_regions {
            if let Some(part) = extract_lime_part(&mut body, region) {
                eyes.push(part);
            }
        }
        let mut mouth = mouth_region.and_then(|region| extract_lime_part(&mut body, region));
        let mut motion_parts = Vec::new();
        for mask in motion_masks {
            if let Some(image) = extract_polygon_part(&mut body, mask.polygon) {
                motion_parts.push(MotionPart {
                    image,
                    pivot: mask.pivot,
                    kind: mask.kind,
                });
            }
        }
        grade(&mut body, lime_accents, false);
        for part in &mut eyes {
            grade(&mut part.image, &[], true);
        }
        if let Some(part) = mouth.as_mut() {
            grade(&mut part.image, &[], true);
        }
        for part in &mut motion_parts {
            grade(&mut part.image, &[], true);
        }
        Self {
            body,
            eyes,
            mouth,
            motion_parts,
        }
    }
}

impl Sprites {
    fn new() -> Self {
        let mut sprites = Self {
            idle: Pose::load(
                include_bytes!("../assets/nyxie/sprites/idle.png"),
                &[
                    Region {
                        x0: 142,
                        y0: 129,
                        x1: 222,
                        y1: 186,
                    },
                    Region {
                        x0: 242,
                        y0: 129,
                        x1: 322,
                        y1: 186,
                    },
                ],
                None,
                &[],
                &[MotionMask {
                    kind: MotionKind::Tail,
                    polygon: &[
                        (128.0, 267.0),
                        (107.0, 270.0),
                        (94.0, 253.0),
                        (77.0, 241.0),
                        (56.0, 237.0),
                        (39.0, 246.0),
                        (24.0, 262.0),
                        (19.0, 280.0),
                        (23.0, 296.0),
                        (38.0, 311.0),
                        (60.0, 320.0),
                        (85.0, 321.0),
                        (106.0, 312.0),
                        (124.0, 299.0),
                    ],
                    pivot: (120.0, 285.0),
                }],
            ),
            happy: Pose::load(
                include_bytes!("../assets/nyxie/sprites/happy.png"),
                &[
                    Region {
                        x0: 153,
                        y0: 99,
                        x1: 216,
                        y1: 157,
                    },
                    Region {
                        x0: 258,
                        y0: 104,
                        x1: 320,
                        y1: 169,
                    },
                ],
                Some(Region {
                    x0: 213,
                    y0: 165,
                    x1: 264,
                    y1: 232,
                }),
                &[],
                &[],
            ),
            surprised: Pose::load(
                include_bytes!("../assets/nyxie/sprites/surprised.png"),
                &[
                    Region {
                        x0: 164,
                        y0: 160,
                        x1: 248,
                        y1: 272,
                    },
                    Region {
                        x0: 259,
                        y0: 161,
                        x1: 339,
                        y1: 273,
                    },
                ],
                None,
                &[],
                &[],
            ),
            grumpy: Pose::load(
                include_bytes!("../assets/nyxie/sprites/grumpy.png"),
                &[
                    Region {
                        x0: 116,
                        y0: 194,
                        x1: 221,
                        y1: 266,
                    },
                    Region {
                        x0: 246,
                        y0: 232,
                        x1: 351,
                        y1: 286,
                    },
                ],
                None,
                &[Region {
                    x0: 202,
                    y0: 267,
                    x1: 250,
                    y1: 291,
                }],
                &[],
            ),
            skate: Pose::load(
                include_bytes!("../assets/nyxie/sprites/skate.png"),
                &[
                    Region {
                        x0: 126,
                        y0: 150,
                        x1: 226,
                        y1: 228,
                    },
                    Region {
                        x0: 243,
                        y0: 120,
                        x1: 315,
                        y1: 213,
                    },
                ],
                None,
                &[Region {
                    x0: 150,
                    y0: 225,
                    x1: 310,
                    y1: 292,
                }],
                &[MotionMask {
                    kind: MotionKind::Board,
                    polygon: &[
                        (98.0, 444.0),
                        (111.0, 424.0),
                        (155.0, 435.0),
                        (194.0, 410.0),
                        (236.0, 388.0),
                        (284.0, 363.0),
                        (331.0, 337.0),
                        (377.0, 310.0),
                        (397.0, 300.0),
                        (414.0, 310.0),
                        (418.0, 331.0),
                        (409.0, 355.0),
                        (391.0, 378.0),
                        (387.0, 395.0),
                        (374.0, 409.0),
                        (354.0, 407.0),
                        (339.0, 390.0),
                        (298.0, 415.0),
                        (259.0, 438.0),
                        (232.0, 456.0),
                        (245.0, 478.0),
                        (243.0, 500.0),
                        (230.0, 514.0),
                        (211.0, 511.0),
                        (201.0, 491.0),
                        (179.0, 480.0),
                        (145.0, 482.0),
                        (117.0, 472.0),
                        (103.0, 461.0),
                    ],
                    pivot: (263.0, 408.0),
                }],
            ),
            sleep: Pose::load(
                include_bytes!("../assets/nyxie/sprites/sleep.png"),
                &[
                    Region {
                        x0: 52,
                        y0: 108,
                        x1: 94,
                        y1: 126,
                    },
                    Region {
                        x0: 98,
                        y0: 96,
                        x1: 151,
                        y1: 122,
                    },
                ],
                None,
                &[],
                &[],
            ),
            angry: Pose::load(
                include_bytes!("../assets/nyxie/sprites/angry.png"),
                &[
                    Region {
                        x0: 71,
                        y0: 91,
                        x1: 137,
                        y1: 150,
                    },
                    Region {
                        x0: 146,
                        y0: 98,
                        x1: 197,
                        y1: 148,
                    },
                ],
                None,
                &[Region {
                    x0: 155,
                    y0: 158,
                    x1: 184,
                    y1: 184,
                }],
                &[],
            ),
            peek: Pose::load(
                include_bytes!("../assets/nyxie/sprites/peek.png"),
                &[
                    Region {
                        x0: 113,
                        y0: 79,
                        x1: 172,
                        y1: 124,
                    },
                    Region {
                        x0: 179,
                        y0: 67,
                        x1: 228,
                        y1: 119,
                    },
                ],
                None,
                &[],
                &[],
            ),
            tea: Pose::load(
                include_bytes!("../assets/nyxie/sprites/tea.png"),
                &[
                    Region {
                        x0: 42,
                        y0: 77,
                        x1: 82,
                        y1: 99,
                    },
                    Region {
                        x0: 95,
                        y0: 77,
                        x1: 138,
                        y1: 99,
                    },
                ],
                None,
                &[],
                &[MotionMask {
                    kind: MotionKind::Cup,
                    polygon: &[
                        (77.0, 90.0),
                        (94.0, 90.0),
                        (92.0, 126.0),
                        (114.0, 135.0),
                        (118.0, 148.0),
                        (114.0, 198.0),
                        (107.0, 208.0),
                        (68.0, 208.0),
                        (60.0, 199.0),
                        (58.0, 147.0),
                        (63.0, 137.0),
                        (80.0, 130.0),
                    ],
                    pivot: (89.0, 143.0),
                }],
            ),
            box_pose: Pose::load(
                include_bytes!("../assets/nyxie/sprites/box.png"),
                &[
                    Region {
                        x0: 71,
                        y0: 91,
                        x1: 119,
                        y1: 109,
                    },
                    Region {
                        x0: 129,
                        y0: 77,
                        x1: 173,
                        y1: 103,
                    },
                ],
                None,
                &[Region {
                    x0: 30,
                    y0: 96,
                    x1: 230,
                    y1: 215,
                }],
                &[],
            ),
        };
        // The source sheet crops include two detached neighboring doodles at
        // their edges; retain Nyxie's framing while trimming those artifacts.
        clear_region(
            &mut sprites.idle.body,
            Region {
                x0: 0,
                y0: 0,
                x1: 31,
                y1: 200,
            },
        );
        clear_region(
            &mut sprites.idle.body,
            Region {
                x0: 450,
                y0: 0,
                x1: 466,
                y1: 116,
            },
        );
        clear_region(
            &mut sprites.tea.body,
            Region {
                x0: 212,
                y0: 147,
                x1: 239,
                y1: 202,
            },
        );
        sprites
    }

    /// Assign the reference poses to their activity or emotional purpose.
    fn for_state(&self, mood: Mood, gesture: Gesture) -> &Pose {
        match gesture {
            Gesture::Peek | Gesture::Curious => return &self.peek,
            Gesture::Yawn => return &self.sleep,
            Gesture::Wiggle if mood == Mood::Idle => return &self.happy,
            _ => {}
        }
        match mood {
            Mood::Idle => &self.idle,
            Mood::Happy | Mood::Love => &self.happy,
            Mood::Excited => &self.skate,
            Mood::Focus => &self.box_pose,
            Mood::Music => &self.tea,
            Mood::Sleepy | Mood::Sad => &self.sleep,
            Mood::Sus => &self.grumpy,
            Mood::Angry => &self.angry,
            Mood::Surprised => &self.surprised,
        }
    }
}

fn sprites() -> &'static Sprites {
    static SPRITES: OnceLock<Sprites> = OnceLock::new();
    SPRITES.get_or_init(Sprites::new)
}

fn extract_lime_part(body: &mut Pixmap, region: Region) -> Option<Part> {
    let (width, height) = (body.width(), body.height());
    let x0 = region.x0.min(width);
    let y0 = region.y0.min(height);
    let x1 = region.x1.min(width);
    let y1 = region.y1.min(height);
    let mut part = Pixmap::new(width, height)?;
    let mut bounds = (width, height, 0, 0);
    let mut found = false;

    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * width + x) * 4) as usize;
            let pixel = [
                body.data()[i],
                body.data()[i + 1],
                body.data()[i + 2],
                body.data()[i + 3],
            ];
            if !is_lime(pixel) {
                continue;
            }
            part.data_mut()[i..i + 4].copy_from_slice(&pixel);
            let alpha = pixel[3];
            let ink = premultiply(INK, alpha);
            body.data_mut()[i..i + 4].copy_from_slice(&[ink[0], ink[1], ink[2], alpha]);
            bounds.0 = bounds.0.min(x);
            bounds.1 = bounds.1.min(y);
            bounds.2 = bounds.2.max(x);
            bounds.3 = bounds.3.max(y);
            found = true;
        }
    }
    found.then_some(Part {
        image: part,
        center: (
            (bounds.0 + bounds.2) as f32 * 0.5,
            (bounds.1 + bounds.3) as f32 * 0.5,
        ),
    })
}

fn extract_polygon_part(body: &mut Pixmap, polygon: &[(f32, f32)]) -> Option<Pixmap> {
    if polygon.len() < 3 {
        return None;
    }
    let width = body.width();
    let height = body.height();
    let mut part = Pixmap::new(width, height)?;
    let min_x = polygon
        .iter()
        .map(|p| p.0)
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as u32;
    let min_y = polygon
        .iter()
        .map(|p| p.1)
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as u32;
    let max_x = polygon
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(width as f32) as u32;
    let max_y = polygon
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(height as f32) as u32;
    let mut found = false;
    for y in min_y..max_y {
        for x in min_x..max_x {
            if !inside_polygon(x as f32 + 0.5, y as f32 + 0.5, polygon) {
                continue;
            }
            let i = ((y * width + x) * 4) as usize;
            if body.data()[i + 3] == 0 {
                continue;
            }
            part.data_mut()[i..i + 4].copy_from_slice(&body.data()[i..i + 4]);
            body.data_mut()[i..i + 4].fill(0);
            found = true;
        }
    }
    found.then_some(part)
}

fn clear_region(image: &mut Pixmap, region: Region) {
    let x1 = region.x1.min(image.width());
    let y1 = region.y1.min(image.height());
    for y in region.y0.min(y1)..y1 {
        for x in region.x0.min(x1)..x1 {
            let i = ((y * image.width() + x) * 4) as usize;
            image.data_mut()[i..i + 4].fill(0);
        }
    }
}

fn inside_polygon(x: f32, y: f32, polygon: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let (xi, yi) = polygon[current];
        let (xj, yj) = polygon[previous];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn is_lime(pixel: [u8; 4]) -> bool {
    let [r, g, b, a] = pixel;
    a > 18 && g > 20 && (g as f32) > (r as f32) * 1.16 && (g as f32) > (b as f32) * 1.42
}

fn premultiply(rgb: [u8; 3], alpha: u8) -> [u8; 3] {
    rgb.map(|c| ((c as u16 * alpha as u16 + 127) / 255) as u8)
}

/// Grade the charcoal ink into a bold, green-black range without bleaching the
/// source's distressed texture. Keep intentional lime marks at full brand color.
fn grade(image: &mut Pixmap, lime_regions: &[Region], preserve_all_lime: bool) {
    let width = image.width() as usize;
    for (pixel_index, px) in image.data_mut().chunks_exact_mut(4).enumerate() {
        let alpha = px[3];
        if alpha == 0 {
            px[..3].fill(0);
            continue;
        }
        let unpremul = |v: u8| ((v as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8;
        let source = [unpremul(px[0]), unpremul(px[1]), unpremul(px[2]), alpha];
        let x = (pixel_index % width) as u32;
        let y = (pixel_index / width) as u32;
        let keep_lime = preserve_all_lime
            || lime_regions
                .iter()
                .any(|r| x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1);
        let rgb = if is_lime(source) && keep_lime {
            LIME
        } else if is_lime(source) {
            INK
        } else {
            let luminance =
                (source[0] as u32 * 54 + source[1] as u32 * 183 + source[2] as u32 * 19 + 128) >> 8;
            let value = (29.0 + luminance as f32 * 0.27).clamp(29.0, 98.0) as u8;
            [
                ((value as f32) * 0.84) as u8,
                value,
                ((value as f32) * 0.72) as u8,
            ]
        };
        let premul = premultiply(rgb, alpha);
        px[..3].copy_from_slice(&premul);
    }
}

pub fn draw(
    ch: Character,
    layer: &mut Pixmap,
    fx: &mut Pixmap,
    cx: f32,
    cy: f32,
    k: f32,
    a: &Anim,
) {
    match ch {
        Character::Nyxie => draw_nyxie(layer, fx, cx, cy, k, a),
    }
}

fn draw_nyxie(layer: &mut Pixmap, fx: &mut Pixmap, cx: f32, cy: f32, k: f32, a: &Anim) {
    let pose = sprites().for_state(a.mood, a.gesture);
    let (source_w, source_h) = (pose.body.width() as f32, pose.body.height() as f32);
    let fit = FIT / source_w.max(source_h).max(1.0) * k * 0.95;
    let joy = a.joy.clamp(0.0, 1.0);
    let t = a.now;
    let slow_breath = (t / if matches!(a.mood, Mood::Sleepy | Mood::Sad) {
        2100.0
    } else {
        1550.0
    })
    .sin();

    // Each drawing keeps its original shape and aspect ratio. Only its whole
    // canvas moves, except for source-painted eyes and the laughing mouth below.
    let (mut sx, mut sy) = (
        fit * (1.0 + slow_breath * 0.004),
        fit * (1.0 + slow_breath * 0.012),
    );
    let (mut dx, mut dy, mut tilt) = (0.0f32, 0.0f32, 0.0f32);
    match a.mood {
        Mood::Idle => dy -= (t / 820.0).sin() * 0.9 * k,
        Mood::Happy | Mood::Love => {
            let hop = (t / 250.0).sin().max(0.0) * (1.5 + joy * 1.3) * k;
            dy -= hop;
            sy *= 1.0 + hop / (FIT * k.max(0.2)) * 0.08;
        }
        Mood::Excited => {
            dy -= (t / 180.0).sin().abs() * 1.4 * k;
            dx += (t / 430.0).sin() * 1.1 * k;
            tilt += (t / 340.0).sin() * 2.0;
        }
        Mood::Focus => dy -= (t / 1220.0).sin() * 0.55 * k,
        Mood::Music => {
            dy -= (t / 650.0).sin() * 0.9 * k;
            tilt += (t / 520.0).sin() * 0.75;
        }
        Mood::Sleepy | Mood::Sad => dy -= (t / 2100.0).sin() * 0.55 * k,
        Mood::Sus => tilt += a.look_x.clamp(-1.0, 1.0) * 0.7,
        Mood::Angry => {
            dx += (t / 82.0).sin() * 0.65 * k;
            tilt += (t / 105.0).sin() * 0.55;
        }
        Mood::Surprised => {
            dy -= (t / 280.0).sin().abs() * 1.2 * k;
            sx *= 1.0 + (t / 280.0).sin().abs() * 0.006;
        }
    }

    let gesture = a.gesture_progress.clamp(0.0, 1.0);
    let gesture_arc = (gesture * std::f32::consts::PI).sin().max(0.0);
    match a.gesture {
        Gesture::LookAround => tilt += a.look_x.clamp(-1.0, 1.0) * 1.1,
        Gesture::Curious => {
            tilt += (1.0 - 2.0 * gesture) * 2.2;
            dy -= gesture_arc * 1.2 * k;
        }
        Gesture::Wiggle => {
            dx += (t / 52.0).sin() * 1.6 * k;
            tilt += (t / 61.0).sin() * 2.1;
        }
        Gesture::Yawn => sy *= 1.0 + gesture_arc * 0.025,
        Gesture::Peek => dy -= (1.0 - gesture) * 7.0 * k + gesture_arc * 2.0 * k,
        Gesture::None => {}
    }

    let width = source_w * sx;
    let height = source_h * sy;
    let center = (cx + dx, cy + dy);
    let origin = (center.0 - width * 0.5, center.1 - height * 0.5);
    let transform = Transform::from_scale(sx, sy)
        .post_translate(origin.0, origin.1)
        .post_rotate_at(tilt, center.0, center.1);
    let mut paint = PixmapPaint::default();
    paint.quality = tiny_skia::FilterQuality::Bilinear;
    layer.draw_pixmap(0, 0, pose.body.as_ref(), &paint, transform, None);

    // These source-painted pieces keep their original pixels, but get their own
    // pivots so the tail, board, and drink can move with the activity.
    for part in &pose.motion_parts {
        let (angle, slide_x, slide_y) = match part.kind {
            MotionKind::Tail => (
                (t / 390.0).sin() * (2.4 + joy * 1.2),
                (t / 260.0).sin() * 0.35 * k,
                0.0,
            ),
            MotionKind::Board => (
                (t / 360.0).sin() * 1.25,
                (t / 310.0).sin() * 0.55 * k,
                (t / 310.0).cos() * 0.35 * k,
            ),
            MotionKind::Cup => ((t / 520.0).sin() * 1.1, 0.0, (t / 520.0).sin() * 0.2 * k),
        };
        let unrotated_pivot = (origin.0 + part.pivot.0 * sx, origin.1 + part.pivot.1 * sy);
        let radians = tilt.to_radians();
        let (pivot_dx, pivot_dy) = (unrotated_pivot.0 - center.0, unrotated_pivot.1 - center.1);
        let pivot = (
            center.0 + pivot_dx * radians.cos() - pivot_dy * radians.sin(),
            center.1 + pivot_dx * radians.sin() + pivot_dy * radians.cos(),
        );
        let part_transform = transform
            .post_rotate_at(angle, pivot.0, pivot.1)
            .post_translate(slide_x, slide_y);
        layer.draw_pixmap(0, 0, part.image.as_ref(), &paint, part_transform, None);
    }

    let eye_open = if matches!(a.mood, Mood::Happy | Mood::Love) {
        1.0
    } else {
        a.blink.clamp(0.035, 1.0)
    };
    let gaze_x = a.look_x.clamp(-1.0, 1.0) * 2.1 * k;
    let gaze_y = a.look_y.clamp(-1.0, 1.0) * 1.35 * k;
    for eye in &pose.eyes {
        let eye_transform = Transform::from_scale(sx, sy * eye_open)
            .post_translate(
                origin.0 + gaze_x,
                origin.1 + sy * eye.center.1 * (1.0 - eye_open) + gaze_y,
            )
            .post_rotate_at(tilt, center.0, center.1);
        layer.draw_pixmap(0, 0, eye.image.as_ref(), &paint, eye_transform, None);
    }

    if let Some(mouth) = &pose.mouth {
        let mouth_open = if a.talk > 0.04 {
            let flap = (0.5 + 0.5 * (t / 92.0).sin()).clamp(0.0, 1.0);
            0.45 + 0.55 * flap
        } else {
            1.0
        };
        let mouth_transform = Transform::from_scale(sx, sy * mouth_open)
            .post_translate(
                origin.0,
                origin.1 + sy * mouth.center.1 * (1.0 - mouth_open),
            )
            .post_rotate_at(tilt, center.0, center.1);
        layer.draw_pixmap(0, 0, mouth.image.as_ref(), &paint, mouth_transform, None);
    }

    if a.sparkles > 0.1 || a.mood == Mood::Excited {
        let pulse = 1.0 + (t / 180.0).sin().abs() * 0.25;
        let size = 3.0 * k * pulse;
        let amount = if a.mood == Mood::Excited {
            a.sparkles.max(0.42)
        } else {
            a.sparkles
        };
        let color = Color::from_rgba8(
            LIME[0],
            LIME[1],
            LIME[2],
            (220.0 * amount.clamp(0.0, 1.0)) as u8,
        );
        for side in [-1.0f32, 1.0] {
            let x = center.0 + side * (width * 0.59);
            let y = center.1 - height * 0.30;
            crate::face::line(fx, x - size, y, x + size, y, 1.6 * k, color);
            crate::face::line(fx, x, y - size, x, y + size, 1.6 * k, color);
        }
    }
}
