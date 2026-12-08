//! Small, bounded drawings for deliberate play and petting feedback.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::costume::Costume;

struct Ink<'a> {
    canvas: &'a mut Pixmap,
    paint: Paint<'static>,
    pose: Transform,
}

impl Ink<'_> {
    fn new(
        canvas: &mut Pixmap,
        (x, y): (f32, f32),
        size: f32,
        mut color: Color,
        opacity: f32,
    ) -> Ink<'_> {
        color.apply_opacity(opacity);
        let mut paint = Paint::default();
        paint.set_color(color);
        Ink {
            canvas,
            paint,
            pose: Transform::from_scale(size, size).post_translate(x, y),
        }
    }

    fn stroke(&mut self, points: &[(f32, f32)], width: f32, closed: bool) {
        let mut builder = PathBuilder::new();
        builder.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            builder.line_to(x, y);
        }
        if closed {
            builder.close();
        }
        if let Some(path) = builder.finish() {
            let stroke = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            self.canvas
                .stroke_path(&path, &self.paint, &stroke, self.pose, None);
        }
    }

    fn ring(&mut self, x: f32, y: f32, r: f32, width: f32) {
        if let Some(path) = PathBuilder::from_circle(x, y, r) {
            self.canvas.stroke_path(
                &path,
                &self.paint,
                &Stroke {
                    width,
                    ..Default::default()
                },
                self.pose,
                None,
            );
        }
    }

    fn star(&mut self, x: f32, y: f32, r: f32) {
        self.stroke(&[(x - r, y), (x + r, y)], r * 0.25, false);
        self.stroke(&[(x, y - r), (x, y + r)], r * 0.25, false);
    }
}

pub fn heart(canvas: &mut Pixmap, (x, y): (f32, f32), size: f32, p: f32, reduced: bool) {
    let travel = if reduced {
        0.0
    } else {
        1.0 - (1.0 - p).powi(3)
    };
    let alpha = (p * 8.0).min(1.0) * ((1.0 - p) * 3.0).min(1.0);
    let ink = Ink::new(
        canvas,
        (x - 0.39 * size, y - (0.23 + 0.18 * travel) * size),
        size * 0.14,
        Color::from_rgba8(255, 137, 176, 255),
        alpha,
    );
    let mut path = PathBuilder::new();
    path.move_to(0.0, 0.54);
    path.cubic_to(-1.12, -0.14, -0.5, -0.84, 0.0, -0.38);
    path.cubic_to(0.5, -0.84, 1.12, -0.14, 0.0, 0.54);
    path.close();
    if let Some(path) = path.finish() {
        ink.canvas
            .fill_path(&path, &ink.paint, FillRule::Winding, ink.pose, None);
    }
}

pub fn sleep_marks(
    canvas: &mut Pixmap,
    (x, y): (f32, f32),
    size: f32,
    elapsed: f32,
    reduced: bool,
) {
    let alpha = if reduced {
        0.85
    } else {
        ((elapsed - 350.0) / 450.0).clamp(0.0, 1.0) * ((5100.0 - elapsed) / 440.0).clamp(0.0, 1.0)
    };
    if alpha <= 0.01 {
        return;
    }
    let lift = if reduced {
        0.0
    } else {
        (elapsed / 1010.0).sin() * 0.02
    };
    let mut ink = Ink::new(
        canvas,
        (x + size * 0.32, y - size * (0.26 + lift)),
        size,
        Color::from_rgba8(193, 216, 250, 255),
        alpha,
    );
    ink.stroke(
        &[(0.0, 0.0), (0.078, 0.0), (0.0, 0.065), (0.078, 0.065)],
        0.014,
        false,
    );
    ink.stroke(
        &[
            (0.102, -0.13),
            (0.21, -0.13),
            (0.102, -0.049),
            (0.21, -0.049),
        ],
        0.017,
        false,
    );
}

pub fn costume_trick(
    canvas: &mut Pixmap,
    (x, y): (f32, f32),
    size: f32,
    p: f32,
    reduced: bool,
    costume: Costume,
) {
    let opacity = (p / 0.17).min(1.0) * ((1.0 - p) / 0.38).min(1.0);
    if opacity <= 0.01 {
        return;
    }
    let drift = if reduced {
        0.0
    } else {
        0.10 * (1.0 - (1.0 - p).powi(3))
    };
    let mut ink = Ink::new(
        canvas,
        (x, y - drift * size),
        size,
        costume.accent(),
        opacity,
    );
    match costume {
        Costume::None | Costume::StarRanger => {
            ink.star(-0.46, 0.11, 0.075);
            ink.star(0.5, -0.22, 0.045);
        }
        Costume::ClockworkKnight => {
            for x in [-0.18, 0.18] {
                ink.stroke(
                    &[(x - 0.025, 0.25), (x, 0.41), (x + 0.025, 0.25)],
                    0.025,
                    false,
                );
            }
            ink.ring(0.0, 0.17, 0.08, 0.014);
        }
        Costume::StormSailor => {
            ink.stroke(
                &[(0.50, -0.34), (0.41, -0.18), (0.53, -0.21), (0.46, -0.04)],
                0.025,
                false,
            );
            ink.star(-0.48, -0.14, 0.038);
        }
        Costume::ForestTrickster => {
            ink.stroke(
                &[
                    (-0.48, -0.26),
                    (-0.40, -0.14),
                    (-0.48, 0.02),
                    (-0.56, -0.14),
                ],
                0.017,
                true,
            );
            ink.star(0.5, -0.23, 0.068);
        }
        Costume::HoodedAlchemist | Costume::NightScholar => {
            let x = 0.49;
            ink.ring(x, -0.18, 0.10, 0.021);
            ink.ring(x, -0.18, 0.065, 0.009);
            ink.star(-0.49, -0.09, 0.035);
        }
        Costume::CrimsonMage => {
            for x in [-0.47, 0.47] {
                let y = -0.05;
                ink.stroke(
                    &[
                        (x - 0.10, y),
                        (x - 0.055, y - 0.08),
                        (x + 0.055, y - 0.08),
                        (x + 0.10, y),
                        (x + 0.055, y + 0.08),
                        (x - 0.055, y + 0.08),
                    ],
                    0.022,
                    true,
                );
            }
        }
        Costume::MoonProwler => {
            for offset in [0.0, 0.07, 0.14] {
                ink.stroke(
                    &[(0.39 + offset, 0.06), (0.464 + offset, -0.12)],
                    0.016,
                    false,
                );
            }
        }
        Costume::RedWeaver => {
            ink.stroke(&[(0.35, 0.20), (0.65, -0.28)], 0.014, false);
            ink.stroke(&[(0.58, -0.21), (0.68, -0.16), (0.69, -0.30)], 0.012, false);
            ink.stroke(&[(0.51, -0.06), (0.68, -0.02), (0.72, -0.31)], 0.009, false);
        }
    }
}

/// Neon-lime edge and fixed grain so the black cat reads on a black notch.
/// `layer` must hold only the mascot and its props, premultiplied RGBA.
pub fn finish_mascot(layer: &mut Pixmap, scale: f32) {
    let (w, h) = (layer.width() as i32, layer.height() as i32);
    let source = layer.data().to_vec();
    let alpha = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= w || y >= h { 0 } else { source[((y * w + x) * 4 + 3) as usize] }
    };
    let near = (1.3 * scale).round().max(1.0) as i32;
    for (index, pixel) in layer.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as i32 % w, index as i32 / w);
        let own = pixel[3];
        if own > 200 && pixel[0].max(pixel[1]).max(pixel[2]) < 60 {
            // Print wear from the reference sheets: soft mottling plus sparse pale flecks.
            let noise = |x: i32, y: i32| {
                let mixed = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
                (mixed ^ (mixed >> 13)).wrapping_mul(0xC2B2_AE35) >> 16
            };
            let (mottle, fleck) = ((noise(x / 3, y / 3) % 15) as i16 - 5, noise(x, y));
            let grain = mottle + if fleck % 23 == 0 { 28 + (fleck % 61) as i16 } else { 0 };
            for channel in &mut pixel[..3] {
                *channel = (i16::from(*channel) + grain).clamp(0, i16::from(own)) as u8;
            }
        }
        if own == 255 { continue; }
        let ring = |r: i32| {
            let d = (r * 7 + 5) / 10;
            [(r, 0), (-r, 0), (0, r), (0, -r), (d, d), (-d, d), (d, -d), (-d, -d)]
                .into_iter().map(|(dx, dy)| alpha(x + dx, y + dy)).max().unwrap_or(0)
        };
        let glow = (u32::from(ring(near)) * 210 / 255).max(u32::from(ring(near * 2 + 1)) * 70 / 255);
        let under = glow * u32::from(255 - own) / 255;
        if under == 0 { continue; }
        for (channel, lime) in pixel.iter_mut().zip([190, 255, 44, 255]) {
            *channel = (u32::from(*channel) + lime * under / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
#[test]
fn rim_surrounds_the_silhouette_only() {
    let mut layer = Pixmap::new(32, 32).unwrap();
    for y in 10..20 {
        for x in 10..20 {
            layer.data_mut()[(y * 32 + x) * 4 + 3] = 255;
        }
    }
    finish_mascot(&mut layer, 1.0);
    let at = |x: usize, y: usize| &layer.data()[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
    assert!(at(9, 15)[1] > 150, "lime edge");
    assert_eq!(at(1, 1), [0, 0, 0, 0]);
    assert_eq!(at(15, 15)[3], 255);
}
