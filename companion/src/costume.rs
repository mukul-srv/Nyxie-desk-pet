//! Small hand-drawn accessories in the canonical sprite's coordinate space.

use std::sync::OnceLock;

use tiny_skia::{
    Color, FillRule, GradientStop, IntRect, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point, Rect, SpreadMode, Stroke, Transform,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Costume {
    #[default]
    None,
    StarRanger,
    ClockworkKnight,
    StormSailor,
    ForestTrickster,
    HoodedAlchemist,
    CrimsonMage,
    NightScholar,
    MoonProwler,
    RedWeaver,
}

impl Costume {
    pub const CHOICES: [(Self, &str, &str); 10] = [
        (Self::None, "none", "Classic Nyxie"),
        (Self::StarRanger, "star_ranger", "Star Ranger"),
        (Self::ClockworkKnight, "clockwork_knight", "Clockwork Knight"),
        (Self::StormSailor, "storm_sailor", "Storm Sailor"),
        (Self::ForestTrickster, "forest_trickster", "Forest Trickster"),
        (Self::HoodedAlchemist, "hooded_alchemist", "Hooded Alchemist"),
        (Self::CrimsonMage, "crimson_mage", "Crimson Mage"),
        (Self::NightScholar, "night_scholar", "Night Scholar"),
        (Self::MoonProwler, "moon_prowler", "Moon Prowler"),
        (Self::RedWeaver, "red_weaver", "Red Weaver"),
    ];

    pub fn named(key: &str) -> Option<Self> {
        Self::CHOICES
            .iter()
            .find(|choice| choice.1 == key)
            .map(|choice| choice.0)
    }

    pub fn label(self) -> &'static str {
        Self::CHOICES[self as usize].2
    }

    pub fn lens_color(self) -> Option<[u8; 3]> {
        match self {
            Self::ClockworkKnight => Some([185, 242, 255]),
            Self::MoonProwler => Some([222, 223, 251]),
            _ => None,
        }
    }

    fn sprite(self) -> &'static Pixmap {
        static WARDROBE: [OnceLock<Pixmap>; 9] = [const { OnceLock::new() }; 9];
        WARDROBE[self as usize - 1].get_or_init(|| self.paint())
    }

    pub fn draw_cape(self, target: &mut Pixmap, canonical: Transform, sway: f32, opacity: f32) {
        let (slot, light, shadow) = match self {
            Self::StormSailor => (0, 0xd44050, 0x641a36),
            Self::ForestTrickster => (1, 0x3d7b57, 0x203d33),
            Self::HoodedAlchemist => (2, 0x497655, 0x203b31),
            Self::CrimsonMage => (3, 0xd84466, 0x671c45),
            Self::NightScholar => (4, 0xd4494c, 0x70223d),
            _ => return,
        };
        static CAPES: [OnceLock<Pixmap>; 5] = [const { OnceLock::new() }; 5];
        let cape = CAPES[slot].get_or_init(|| {
            let mut sprite = Pixmap::new(192, 192).unwrap();
            let mut art = Garment(&mut sprite);
            art.metal(
                &[
                    (42., 58.),
                    (60., 58.),
                    (68., 67.),
                    (76., 79.),
                    (83., 84.),
                    (73., 85.),
                    (63., 81.),
                    (51., 85.),
                    (42., 82.),
                    (32., 86.),
                    (25., 85.),
                    (33., 74.),
                ],
                &[],
                light,
                shadow,
            );
            art.stroke(&[(65., 65.), (68., 74.), (76., 82.)], 1.4, shadow);
            art.stroke(&[(39., 66.), (35., 77.), (29., 84.)], 1.3, shadow);
            sprite
        });
        let paint = PixmapPaint {
            opacity,
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        let pose = Transform::from_rotate_at(sway, 96., 111.)
            .post_scale(2.0, 2.0)
            .post_concat(canonical);
        target.draw_pixmap(0, 0, cape.as_ref(), &paint, pose, None);
    }

    pub fn draw(self, target: &mut Pixmap, canonical: Transform, opacity: f32) {
        if self == Self::None {
            return;
        }
        let paint = PixmapPaint {
            opacity,
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        let transform = Transform::from_scale(2.0, 2.0).post_concat(canonical);
        target.draw_pixmap(0, 0, self.sprite().as_ref(), &paint, transform, None);
    }

    /// Attach just the headpiece to a separately drawn pose. The fit describes
    /// the midpoint above the eyes and the head scale in that pose's square.
    pub fn draw_headwear(
        self,
        target: &mut Pixmap,
        pose: Transform,
        (x, y, scale): (f32, f32, f32),
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        if self == Self::None {
            return;
        }
        static HEADWEAR: [OnceLock<Pixmap>; 9] = [const { OnceLock::new() }; 9];
        let piece = HEADWEAR[self as usize - 1].get_or_init(|| {
            self.sprite()
                .clone_rect(IntRect::from_xywh(0, 0, 192, 81).unwrap())
                .unwrap()
        });
        let transform = Transform::from_scale(scale / 192.0, scale / 192.0)
            .post_translate(x - scale * 0.52, y - scale * 0.42)
            .post_concat(pose);
        let paint = PixmapPaint {
            opacity,
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        target.draw_pixmap(0, 0, piece.as_ref(), &paint, transform, mask);
    }

    /// Cape and tunic for the side-on painted poses, where the sitting garment
    /// cannot fit. `pose` maps the pose square 0..1; the cat faces right.
    pub fn draw_torso(
        self,
        target: &mut Pixmap,
        pose: Transform,
        (x, y, w, h): (f32, f32, f32, f32),
        opacity: f32,
        mask: Option<&Mask>,
    ) {
        let (main, trim, cape) = match self {
            Self::None => return,
            Self::StarRanger => (0x2c56a0, 0xffffff, None),
            Self::ClockworkKnight => (0xb5262c, 0xf2c14e, None),
            Self::StormSailor => (0x34415c, 0xc2d1e2, Some(0xd44050)),
            Self::ForestTrickster => (0x2f6b48, 0xeed16a, Some(0x24493a)),
            Self::HoodedAlchemist => (0x6f7f8c, 0xc2d1e2, Some(0x3d6b4b)),
            Self::CrimsonMage => (0xa5274d, 0xff8aa6, Some(0xd84466)),
            Self::NightScholar => (0x2f4f8f, 0xffb368, Some(0xc23f45)),
            Self::MoonProwler => (0x2b2647, 0xc6a0ff, None),
            Self::RedWeaver => (0xc7274c, 0x2c56a0, None),
        };
        let shape = |points: &[(f32, f32)], rgb: u32, target: &mut Pixmap| {
            let mut builder = tiny_skia::PathBuilder::new();
            for (index, (px, py)) in points.iter().enumerate() {
                let (px, py) = (x + px * w, y + py * h);
                if index == 0 { builder.move_to(px, py) } else { builder.line_to(px, py) }
            }
            builder.close();
            if let Some(path) = builder.finish() {
                let mut paint = tiny_skia::Paint::default();
                let mut shade = color(rgb);
                shade.apply_opacity(opacity);
                paint.set_color(shade);
                paint.anti_alias = true;
                target.fill_path(&path, &paint, tiny_skia::FillRule::Winding, pose, mask);
            }
        };
        // A round detail; `r` is in torso heights so it stays circular.
        let disk = |cx: f32, cy: f32, r: f32, rgb: u32, target: &mut Pixmap| {
            if let Some(path) = tiny_skia::PathBuilder::from_circle(x + cx * w, y + cy * h, r * h) {
                let mut paint = tiny_skia::Paint::default();
                let mut shade = color(rgb);
                shade.apply_opacity(opacity);
                paint.set_color(shade);
                paint.anti_alias = true;
                target.fill_path(&path, &paint, tiny_skia::FillRule::Winding, pose, mask);
            }
        };
        // Points are relative to the torso centre, in torso widths and heights.
        // A dark edge first, so it reads as clothing and not a flat sticker.
        shape(&[(-0.42, -0.28), (0.39, -0.41), (0.56, 0.1), (0.33, 0.58), (-0.37, 0.54), (-0.56, 0.1)], 0x0d0b12, target);
        shape(&[(-0.38, -0.22), (0.36, -0.34), (0.5, 0.1), (0.3, 0.5), (-0.34, 0.46), (-0.5, 0.1)], main, target);
        shape(&[(-0.34, 0.3), (0.34, 0.32), (0.3, 0.5), (-0.34, 0.46)], trim, target);
        if let Some(cape) = cape {
            shape(&[(0.38, -0.42), (0.18, -0.08), (-0.3, 0.05), (-0.78, 0.36), (-0.7, -0.02), (-0.86, -0.12), (-0.3, -0.42)], cape, target);
            shape(&[(0.42, -0.46), (0.3, -0.2), (0.14, -0.3)], trim, target);
        }
        match self {
            Self::StarRanger => {
                shape(&[(0.12, -0.28), (0.18, -0.08), (0.34, -0.06), (0.21, 0.05), (0.26, 0.24), (0.12, 0.12), (-0.02, 0.24), (0.03, 0.05), (-0.1, -0.06), (0.06, -0.08)], trim, target);
                for (radius, rgb) in [(0.34, 0x0d0b12), (0.30, 0xe74452), (0.22, 0xf8e7dd), (0.15, 0xe74452), (0.09, 0x315c9b)] {
                    disk(-0.28, 0.08, radius, rgb, target);
                }
            }
            Self::ClockworkKnight => {
                shape(&[(-0.38, -0.2), (-0.14, -0.28), (-0.2, -0.06), (-0.46, 0.02)], trim, target);
                disk(0.12, -0.02, 0.2, trim, target);
                disk(0.12, -0.02, 0.13, 0x57e5ff, target);
                disk(0.12, -0.02, 0.06, 0xf4feff, target);
            }
            Self::StormSailor => {
                for cx in [-0.06, 0.12, 0.3] {
                    disk(cx, -0.05, 0.1, trim, target);
                }
                shape(&[(-0.52, 0.1), (-0.22, 0.04), (-0.18, 0.3), (-0.48, 0.36)], 0x8d99ab, target);
                shape(&[(-0.35, 0.32), (-0.29, 0.31), (-0.24, 0.56), (-0.3, 0.57)], 0x7a4a2a, target);
            }
            Self::ForestTrickster => {
                shape(&[(-0.1, -0.28), (0.12, 0.0), (0.34, -0.32), (0.28, -0.34), (0.12, -0.14), (-0.04, -0.29)], trim, target);
                shape(&[(-0.06, -0.02), (0.12, 0.2), (0.3, -0.04), (0.24, -0.06), (0.12, 0.06), (0.0, -0.03)], trim, target);
            }
            Self::HoodedAlchemist => {
                disk(0.34, -0.2, 0.12, 0xeed16a, target);
                disk(-0.1, -0.16, 0.12, 0xeed16a, target);
                shape(&[(-0.1, -0.18), (0.34, -0.23), (0.34, -0.17), (-0.1, -0.12)], 0xeed16a, target);
            }
            Self::CrimsonMage => shape(&[(-0.18, -0.26), (0.12, 0.24), (0.42, -0.34), (0.28, -0.3), (0.12, -0.02), (-0.04, -0.28)], trim, target),
            Self::NightScholar => {
                shape(&[(-0.3, 0.16), (0.42, 0.06), (0.42, 0.16), (-0.3, 0.27)], 0x8a5a2e, target);
                disk(0.12, -0.04, 0.17, 0xeed16a, target);
                disk(0.12, -0.04, 0.08, 0x4fe38a, target);
            }
            Self::MoonProwler => {
                shape(&[(-0.2, -0.24), (-0.04, 0.02), (0.1, -0.26), (0.22, 0.0), (0.36, -0.3), (0.34, -0.34), (-0.18, -0.26)], trim, target);
                disk(0.1, 0.12, 0.08, trim, target);
            }
            Self::RedWeaver => {
                for end in [(-0.34, -0.2), (-0.46, 0.1), (-0.3, 0.4), (0.12, 0.48), (0.46, 0.1), (0.34, -0.3)] {
                    shape(&[(0.12, 0.0), (end.0, end.1), (end.0 + 0.025, end.1 + 0.03)], 0x15121c, target);
                }
                shape(&[(0.12, -0.26), (0.17, -0.07), (0.32, -0.18), (0.2, 0.0), (0.34, 0.14), (0.15, 0.06), (0.12, 0.26), (0.09, 0.06), (-0.1, 0.14), (0.04, 0.0), (-0.08, -0.18), (0.07, -0.07)], 0x15121c, target);
            }
            Self::None => {}
        }
    }

    pub fn accent(self) -> Color {
        color(match self {
            Self::None => 0xb6fd35,
            Self::StarRanger => 0x96c8ff,
            Self::ClockworkKnight => 0x57e5ff,
            Self::StormSailor => 0x98cff7,
            Self::ForestTrickster => 0xeed16a,
            Self::HoodedAlchemist => 0x8ee899,
            Self::CrimsonMage => 0xff668c,
            Self::NightScholar => 0xffb368,
            Self::MoonProwler => 0xc6a0ff,
            Self::RedWeaver => 0xff6b73,
        })
    }

    fn paint(self) -> Pixmap {
        let mut canvas = Pixmap::new(192, 192).expect("costume canvas");
        let mut g = Garment(&mut canvas);
        let red = 0xc7274c;
        let gold = 0xffcf6e;
        let silver = 0xc2d1e2;
        match self {
            Self::None => {}
            Self::StarRanger => {
                g.panel(
                    &[
                        (31., 36.),
                        (35., 26.),
                        (51., 30.),
                        (67., 25.),
                        (70., 36.),
                        (63., 39.),
                        (39., 39.),
                    ],
                    0x244d8a,
                );
                g.stroke(&[(48., 36.), (51., 31.), (54., 36.)], 1.1, 0xf0f7ff);
                g.stroke(&[(49., 35.), (53., 35.)], 0.8, 0xf0f7ff);
                g.panel(
                    &[
                        (40., 59.),
                        (60., 59.),
                        (65., 76.),
                        (56., 81.),
                        (43., 78.),
                        (37., 72.),
                    ],
                    0x294c89,
                );
                for (r, c) in [
                    (10., 0x741939),
                    (9., 0xe74452),
                    (7., 0xf8e7dd),
                    (5.4, 0xe74452),
                    (3.9, 0x315c9b),
                ] {
                    g.disk(40., 73., r, c);
                }
                g.star(40., 73., 3., 0xf8f0dd);
            }
            Self::ClockworkKnight => {
                g.panel(
                    &[
                        (31., 37.),
                        (34., 25.),
                        (44., 28.),
                        (52., 33.),
                        (59., 28.),
                        (67., 25.),
                        (72., 37.),
                        (65., 40.),
                        (39., 40.),
                    ],
                    0xb12039,
                );
                g.panel(
                    &[
                        (40., 39.),
                        (44., 32.),
                        (59., 32.),
                        (64., 39.),
                        (55., 37.),
                        (49., 37.),
                    ],
                    gold,
                );
                g.panel(
                    &[
                        (36., 53.),
                        (42., 53.),
                        (48., 58.),
                        (55., 58.),
                        (63., 53.),
                        (69., 53.),
                        (63., 58.),
                        (60., 63.),
                        (42., 63.),
                    ],
                    0xc93b42,
                );
                g.panel(
                    &[
                        (40., 62.),
                        (62., 62.),
                        (66., 75.),
                        (58., 81.),
                        (45., 81.),
                        (37., 75.),
                    ],
                    0xa62336,
                );
                g.stroke(&[(41., 64.), (45., 69.), (59., 69.), (62., 64.)], 1.4, gold);
                g.disk(52., 73., 5.1, 0x42bbeb);
                g.disk(52., 73., 3.5, 0xcdf9ff);
            }
            Self::StormSailor => {
                g.panel(
                    &[
                        (37., 57.),
                        (65., 57.),
                        (76., 79.),
                        (69., 86.),
                        (59., 75.),
                        (42., 78.),
                        (31., 85.),
                    ],
                    0x992f4c,
                );
                g.panel(
                    &[
                        (41., 61.),
                        (59., 61.),
                        (64., 74.),
                        (57., 81.),
                        (44., 81.),
                        (38., 73.),
                    ],
                    0x35455e,
                );
                for x in [44., 56.] {
                    for y in [66., 72.] {
                        g.disk(x, y, 1.65, silver);
                    }
                }
                g.panel(
                    &[
                        (30., 37.),
                        (30., 24.),
                        (34., 29.),
                        (36., 20.),
                        (40., 33.),
                        (62., 33.),
                        (66., 20.),
                        (68., 29.),
                        (72., 24.),
                        (72., 37.),
                        (63., 39.),
                        (39., 39.),
                    ],
                    silver,
                );
                g.stroke(&[(45., 36.), (51., 32.), (57., 36.)], 1.3, 0xffffff);
                g.stroke(&[(67., 71.), (73., 81.)], 1.8, 0xa97353);
                g.panel(&[(63., 69.), (71., 64.), (74., 69.), (66., 74.)], 0x91a6c4);
            }
            Self::ForestTrickster => {
                g.panel(
                    &[
                        (37., 58.),
                        (64., 58.),
                        (72., 82.),
                        (63., 79.),
                        (50., 75.),
                        (35., 80.),
                        (31., 84.),
                    ],
                    0x184e3d,
                );
                g.stroke(&[(40., 59.), (52., 67.), (64., 59.)], 1.7, gold);
                g.panel(
                    &[
                        (33., 38.),
                        (29., 28.),
                        (31., 18.),
                        (39., 8.),
                        (36., 20.),
                        (37., 28.),
                        (43., 34.),
                        (59., 34.),
                        (65., 28.),
                        (66., 20.),
                        (63., 8.),
                        (71., 18.),
                        (73., 28.),
                        (69., 38.),
                        (59., 37.),
                        (51., 40.),
                        (43., 37.),
                    ],
                    gold,
                );
                g.panel(&[(48., 35.), (52., 32.), (56., 35.), (52., 39.)], 0x327962);
            }
            Self::HoodedAlchemist => {
                g.panel(
                    &[
                        (27., 38.),
                        (30., 27.),
                        (34., 14.),
                        (48., 20.),
                        (66., 20.),
                        (73., 14.),
                        (77., 38.),
                        (72., 43.),
                        (62., 37.),
                        (42., 37.),
                        (34., 43.),
                    ],
                    0x346b50,
                );
                g.stroke(
                    &[(34., 37.), (39., 26.), (67., 26.), (72., 36.)],
                    1.5,
                    0x77a879,
                );
                g.panel(
                    &[
                        (29., 43.),
                        (34., 44.),
                        (38., 51.),
                        (47., 55.),
                        (53., 56.),
                        (62., 54.),
                        (69., 50.),
                        (73., 43.),
                        (76., 46.),
                        (72., 55.),
                        (61., 60.),
                        (43., 60.),
                        (31., 55.),
                    ],
                    0x8c9aa9,
                );
                g.panel(
                    &[
                        (38., 60.),
                        (64., 60.),
                        (76., 81.),
                        (62., 79.),
                        (51., 74.),
                        (38., 81.),
                        (27., 82.),
                    ],
                    0x28583f,
                );
                for x in [43., 61.] {
                    g.disk(x, 63., 2.3, gold);
                }
                g.stroke(&[(43., 63.), (52., 66.), (61., 63.)], 0.9, gold);
            }
            Self::CrimsonMage => {
                g.panel(
                    &[
                        (34., 59.),
                        (68., 59.),
                        (73., 81.),
                        (65., 84.),
                        (55., 73.),
                        (48., 79.),
                        (38., 85.),
                        (31., 81.),
                    ],
                    0x892544,
                );
                g.panel(
                    &[
                        (33., 39.),
                        (30., 25.),
                        (34., 21.),
                        (40., 34.),
                        (46., 36.),
                        (51., 29.),
                        (57., 36.),
                        (64., 34.),
                        (71., 21.),
                        (74., 25.),
                        (70., 39.),
                        (62., 42.),
                        (52., 36.),
                        (43., 42.),
                    ],
                    0xe74470,
                );
                g.stroke(
                    &[(35., 57.), (44., 61.), (52., 66.), (61., 61.), (68., 57.)],
                    2.0,
                    0xff789a,
                );
                g.panel(&[(52., 66.), (56., 70.), (52., 75.), (48., 70.)], 0xffaec5);
            }
            Self::NightScholar => {
                g.panel(
                    &[
                        (29., 50.),
                        (36., 52.),
                        (44., 59.),
                        (59., 59.),
                        (68., 52.),
                        (74., 50.),
                        (71., 68.),
                        (77., 81.),
                        (69., 87.),
                        (57., 79.),
                        (45., 79.),
                        (33., 87.),
                        (26., 81.),
                        (32., 68.),
                    ],
                    0xa62245,
                );
                g.panel(
                    &[(42., 60.), (61., 60.), (64., 75.), (51., 82.), (38., 75.)],
                    0x344d79,
                );
                g.stroke(
                    &[
                        (30., 53.),
                        (37., 60.),
                        (43., 63.),
                        (51., 67.),
                        (59., 63.),
                        (66., 60.),
                        (73., 53.),
                    ],
                    1.8,
                    0xf06466,
                );
                g.disk(51., 68., 3.5, gold);
                g.disk(51., 68., 1.9, 0x53e2a5);
                g.stroke(&[(34., 38.), (35., 31.), (39., 28.)], 1.7, 0xc9c7ca);
                g.stroke(&[(69., 38.), (68., 31.), (64., 28.)], 1.7, 0xc9c7ca);
            }
            Self::MoonProwler => {
                g.stroke(
                    &[(34., 38.), (34., 27.), (36., 19.), (44., 29.)],
                    1.7,
                    0xa987e8,
                );
                g.stroke(
                    &[(58., 29.), (68., 19.), (70., 27.), (72., 38.)],
                    1.7,
                    0xa987e8,
                );
                g.stroke(&[(38., 51.), (43., 54.), (48., 55.)], 1.3, silver);
                g.stroke(&[(57., 55.), (63., 54.), (69., 51.)], 1.3, silver);
                g.stroke(
                    &[(36., 58.), (44., 63.), (52., 66.), (60., 63.), (68., 58.)],
                    2.4,
                    0x8264c5,
                );
                for (x, y) in [(41., 61.), (46., 64.), (52., 66.), (58., 64.), (63., 61.)] {
                    g.panel(&[(x - 2., y), (x + 2., y), (x, y + 6.)], silver);
                }
            }
            Self::RedWeaver => {
                g.panel(
                    &[
                        (31., 39.),
                        (35., 22.),
                        (46., 32.),
                        (52., 29.),
                        (58., 32.),
                        (68., 22.),
                        (71., 39.),
                        (65., 40.),
                        (38., 40.),
                    ],
                    red,
                );
                g.stroke(&[(35., 29.), (51., 39.), (67., 29.)], 0.8, 0x461b32);
                g.stroke(&[(43., 35.), (52., 39.), (60., 35.)], 0.8, 0x461b32);
                g.stroke(&[(51., 30.), (52., 39.)], 0.8, 0x461b32);
                g.panel(
                    &[
                        (39., 59.),
                        (63., 59.),
                        (67., 76.),
                        (59., 80.),
                        (45., 80.),
                        (35., 75.),
                    ],
                    0x2f508c,
                );
                g.panel(&[(43., 59.), (60., 59.), (56., 80.), (47., 80.)], red);
                g.disk(52., 68., 2.1, 0x301426);
                for y in [65., 67., 69., 71.] {
                    g.stroke(
                        &[(48., y - 1.), (49., y), (55., y), (56., y - 1.)],
                        0.8,
                        0x301426,
                    );
                }
                g.stroke(&[(34., 45.), (36., 51.), (43., 54.)], 1.0, 0xff7180);
                g.stroke(&[(70., 45.), (68., 51.), (61., 54.)], 1.0, 0xff7180);
            }
        }
        self.finish_details(&mut g);
        canvas
    }

    fn finish_details(self, g: &mut Garment<'_>) {
        match self {
            Self::None => {}
            Self::StarRanger => {
                g.metal(
                    &[
                        (30., 39.),
                        (31., 31.),
                        (35., 19.),
                        (39., 20.),
                        (47., 29.),
                        (51., 28.),
                        (58., 30.),
                        (66., 19.),
                        (69., 23.),
                        (72., 38.),
                        (66., 41.),
                        (60., 39.),
                        (42., 39.),
                        (36., 42.),
                    ],
                    &[],
                    0x4c77b4,
                    0x172a50,
                );
                g.stroke(&[(47.5, 36.), (51., 30.5), (54.5, 36.)], 1.3, 0xecf3ff);
                g.stroke(&[(49., 34.4), (53., 34.4)], 0.9, 0xecf3ff);
                g.stroke(&[(32., 33.), (37., 34.), (34., 31.)], 1.2, 0xd4e5fb);
                g.stroke(&[(69., 32.), (65., 34.), (67., 31.)], 1.2, 0xd4e5fb);
                g.star(55., 65.5, 4., 0xf8f1df);
                for x in [49., 54., 59.] {
                    g.stroke(&[(x, 73.), (x + 0.6, 80.)], 2.8, 0xf2e5d1);
                }
                g.stroke(&[(52., 73.), (52.6, 80.)], 2.5, 0xbf2945);
                g.stroke(&[(57., 73.), (57.6, 80.)], 2.5, 0xbf2945);
                g.stroke(&[(34., 67.), (37., 65.), (42., 64.)], 0.8, 0xffbfc4);
            }
            Self::ClockworkKnight => {
                g.metal(
                    &[
                        (29., 43.),
                        (32., 32.),
                        (38., 24.),
                        (46., 29.),
                        (58., 29.),
                        (66., 24.),
                        (72., 31.),
                        (76., 44.),
                        (70., 52.),
                        (63., 57.),
                        (58., 60.),
                        (43., 60.),
                        (36., 55.),
                    ],
                    &[],
                    0xf1424f,
                    0x781d2c,
                );
                g.metal(
                    &[
                        (38., 32.),
                        (45., 35.),
                        (58., 35.),
                        (65., 32.),
                        (70., 40.),
                        (67., 51.),
                        (61., 57.),
                        (44., 57.),
                        (37., 49.),
                        (34., 41.),
                    ],
                    &[
                        &[(35., 40.), (49., 41.), (47., 45.), (37., 44.)],
                        &[(53., 41.), (68., 40.), (66., 44.), (55., 45.)],
                    ],
                    0xffe392,
                    0xb66d28,
                );
                g.stroke(&[(36., 41.), (47.5, 42.2)], 1.5, 0xc5f7ff);
                g.stroke(&[(55., 42.2), (67., 41.)], 1.5, 0xc5f7ff);
                g.stroke(&[(45., 52.), (59., 52.)], 1.6, 0x664021);
                g.stroke(&[(39., 46.), (42., 51.), (43., 55.)], 1.0, 0xffd879);
                g.stroke(&[(64., 47.), (61., 51.), (60., 55.)], 1.0, 0xffd879);
                g.metal(
                    &[
                        (40., 63.),
                        (48., 68.),
                        (56., 68.),
                        (63., 63.),
                        (66., 72.),
                        (61., 77.),
                        (43., 77.),
                        (37., 72.),
                    ],
                    &[],
                    0xd83b46,
                    0x711a2f,
                );
                g.disk(52., 72., 4.3, 0x124966);
                g.disk(52., 72., 3.3, 0x69dfff);
                g.disk(52., 72., 1.8, 0xeafcff);
                g.stroke(&[(40., 82.), (45., 83.)], 2.5, 0xe3a24b);
                g.stroke(&[(58., 83.), (64., 82.)], 2.5, 0xe3a24b);
            }
            Self::StormSailor => {
                g.metal(
                    &[
                        (29., 38.),
                        (28., 24.),
                        (34., 29.),
                        (35., 19.),
                        (41., 31.),
                        (48., 30.),
                        (52., 26.),
                        (56., 30.),
                        (64., 31.),
                        (70., 19.),
                        (70., 29.),
                        (76., 23.),
                        (74., 38.),
                        (66., 40.),
                        (57., 38.),
                        (47., 38.),
                        (37., 40.),
                    ],
                    &[],
                    0xe8f3fa,
                    0x627999,
                );
                g.stroke(&[(47., 37.), (52., 29.), (57., 37.)], 0.9, 0xe0eefe);
                g.stroke(&[(29., 39.), (36., 37.), (45., 37.)], 0.9, 0xa8bfdb);
                for x in [44., 60.] {
                    for y in [64., 70., 76.] {
                        g.disk(x, y, 2.0, 0x8298b2);
                        g.disk(x - 0.3, y - 0.3, 1.2, 0xddeaf3);
                    }
                }
                g.metal(
                    &[(61., 68.), (70., 62.), (76., 68.), (67., 75.)],
                    &[],
                    0xd8e4ef,
                    0x526b88,
                );
                g.stroke(&[(69., 73.), (73., 82.)], 2.2, 0x98614b);
                g.stroke(
                    &[(70., 75.), (72., 76.), (71., 77.), (73., 79.)],
                    0.7,
                    0xd5a884,
                );
            }
            Self::ForestTrickster => {
                g.metal(
                    &[
                        (33., 37.),
                        (29., 27.),
                        (32., 15.),
                        (41., 6.),
                        (36., 18.),
                        (37., 27.),
                        (43., 34.),
                        (48., 33.),
                        (52., 29.),
                        (57., 33.),
                        (61., 34.),
                        (67., 27.),
                        (68., 18.),
                        (63., 6.),
                        (72., 15.),
                        (75., 27.),
                        (71., 37.),
                        (63., 40.),
                        (58., 37.),
                        (52., 40.),
                        (46., 37.),
                        (41., 40.),
                    ],
                    &[],
                    0xffe297,
                    0xa2682a,
                );
                g.stroke(&[(34., 31.), (34., 23.), (36., 15.)], 0.9, 0xffedac);
                g.stroke(&[(70., 31.), (70., 23.), (68., 15.)], 0.9, 0xffedac);
                g.metal(
                    &[
                        (38., 60.),
                        (51., 66.),
                        (65., 60.),
                        (63., 75.),
                        (53., 80.),
                        (42., 75.),
                    ],
                    &[],
                    0x326851,
                    0x173b32,
                );
                g.stroke(&[(40., 60.), (52., 67.), (64., 60.)], 1.2, 0xd4a74d);
                g.stroke(&[(41., 70.), (52., 76.), (63., 70.)], 1.1, 0xc08b41);
                g.panel(&[(52., 68.), (55., 71.), (52., 74.), (49., 71.)], 0xd5ad55);
            }
            Self::HoodedAlchemist => {
                g.metal(
                    &[
                        (28., 43.),
                        (27., 32.),
                        (34., 17.),
                        (39., 21.),
                        (52., 19.),
                        (65., 21.),
                        (71., 17.),
                        (77., 32.),
                        (75., 44.),
                        (70., 51.),
                        (67., 38.),
                        (61., 30.),
                        (42., 30.),
                        (35., 38.),
                        (33., 51.),
                    ],
                    &[],
                    0x54875e,
                    0x234039,
                );
                g.metal(
                    &[
                        (35., 37.),
                        (43., 32.),
                        (61., 32.),
                        (69., 38.),
                        (71., 47.),
                        (64., 56.),
                        (58., 59.),
                        (45., 59.),
                        (38., 54.),
                        (33., 46.),
                    ],
                    &[
                        &[(33., 39.), (49., 41.), (49., 46.), (43., 49.), (35., 46.)],
                        &[(53., 41.), (69., 39.), (68., 46.), (60., 49.), (53., 46.)],
                    ],
                    0xdce2e1,
                    0x626d79,
                );
                g.stroke(&[(42., 52.), (61., 52.)], 1.9, 0x303b43);
                for x in [45., 49., 53., 57.] {
                    g.stroke(&[(x, 52.), (x, 55.)], 1.1, 0x46515d);
                }
                for x in [40., 64.] {
                    g.disk(x, 64., 2.0, 0xf2d084);
                }
                g.stroke(&[(39., 65.), (52., 69.), (65., 65.)], 1.0, 0xd2ac63);
                g.panel(&[(40., 74.), (64., 74.), (64., 77.), (40., 77.)], 0x222e2d);
                g.panel(&[(49., 74.), (55., 74.), (55., 77.), (49., 77.)], 0xc9a465);
            }
            Self::CrimsonMage => {
                g.metal(
                    &[
                        (31., 40.),
                        (29., 24.),
                        (35., 18.),
                        (39., 30.),
                        (46., 35.),
                        (51., 29.),
                        (57., 35.),
                        (64., 30.),
                        (69., 18.),
                        (75., 24.),
                        (73., 40.),
                        (65., 44.),
                        (59., 41.),
                        (52., 37.),
                        (44., 42.),
                        (38., 44.),
                    ],
                    &[],
                    0xf96983,
                    0x9b244d,
                );
                g.stroke(
                    &[
                        (33., 24.),
                        (38., 35.),
                        (43., 38.),
                        (51., 32.),
                        (60., 38.),
                        (66., 35.),
                        (71., 24.),
                    ],
                    0.75,
                    0xffa3a9,
                );
                g.metal(
                    &[
                        (37., 61.),
                        (46., 63.),
                        (52., 68.),
                        (58., 63.),
                        (67., 61.),
                        (62., 79.),
                        (52., 83.),
                        (42., 79.),
                    ],
                    &[],
                    0xc43858,
                    0x5d1b37,
                );
                g.stroke(&[(45., 65.), (52., 72.), (59., 65.)], 1.3, 0xe77080);
                g.stroke(&[(47., 76.), (52., 79.), (57., 76.)], 0.9, 0xe77080);
            }
            Self::NightScholar => {
                g.metal(
                    &[
                        (25., 55.),
                        (28., 46.),
                        (36., 53.),
                        (45., 62.),
                        (52., 64.),
                        (61., 61.),
                        (69., 53.),
                        (76., 46.),
                        (79., 55.),
                        (73., 70.),
                        (64., 67.),
                        (56., 73.),
                        (48., 73.),
                        (38., 67.),
                        (30., 70.),
                    ],
                    &[],
                    0xde4a4d,
                    0x75233c,
                );
                g.stroke(&[(27., 53.), (36., 59.), (43., 64.)], 0.9, 0xf6a35b);
                g.stroke(&[(76., 53.), (67., 59.), (61., 64.)], 0.9, 0xf6a35b);
                g.stroke(&[(44., 73.), (52., 76.), (60., 73.)], 2.0, 0x976146);
                g.panel(&[(47., 68.), (52., 65.), (57., 68.), (52., 71.)], 0xffc774);
                g.disk(52., 68., 1.5, 0x72f2a4);
                g.stroke(&[(35., 35.), (36., 27.), (41., 25.)], 2.1, 0xede1dc);
                g.stroke(&[(69., 35.), (68., 27.), (63., 25.)], 2.1, 0xede1dc);
            }
            Self::MoonProwler => {
                g.metal(
                    &[
                        (28., 40.),
                        (34., 19.),
                        (41., 27.),
                        (49., 28.),
                        (52., 25.),
                        (56., 28.),
                        (64., 27.),
                        (69., 19.),
                        (74., 40.),
                        (80., 43.),
                        (72., 51.),
                        (62., 58.),
                        (52., 59.),
                        (41., 57.),
                        (31., 51.),
                        (24., 43.),
                    ],
                    &[
                        &[(31., 39.), (48., 41.), (45., 48.), (37., 48.)],
                        &[(54., 41.), (72., 39.), (66., 48.), (58., 48.)],
                    ],
                    0x40435f,
                    0x171924,
                );
                g.stroke(&[(31., 39.), (41., 40.), (48., 41.)], 1.1, 0xb0b8d6);
                g.stroke(&[(55., 41.), (63., 40.), (72., 39.)], 1.1, 0xb0b8d6);
                g.stroke(
                    &[
                        (40., 51.),
                        (49., 55.),
                        (51., 52.),
                        (54., 52.),
                        (56., 55.),
                        (64., 51.),
                    ],
                    0.8,
                    0x8274a9,
                );
                g.stroke(
                    &[(35., 58.), (44., 64.), (52., 67.), (60., 64.), (69., 58.)],
                    2.0,
                    0x8d84b4,
                );
                for (x, y) in [(40., 61.), (46., 64.), (52., 67.), (58., 64.), (64., 61.)] {
                    g.panel(&[(x - 1.8, y), (x + 1.9, y), (x, y + 6.)], 0xd4d9eb);
                }
                g.stroke(&[(37., 76.), (44., 78.)], 1.2, 0x785ca0);
                g.stroke(&[(59., 78.), (66., 76.)], 1.2, 0x785ca0);
            }
            Self::RedWeaver => {
                g.metal(
                    &[
                        (23., 41.),
                        (31., 35.),
                        (35., 16.),
                        (43., 26.),
                        (49., 29.),
                        (52., 26.),
                        (55., 29.),
                        (63., 26.),
                        (69., 16.),
                        (73., 35.),
                        (81., 41.),
                        (76., 47.),
                        (69., 53.),
                        (60., 57.),
                        (50., 58.),
                        (39., 55.),
                        (29., 50.),
                    ],
                    &[],
                    0xf04d57,
                    0x9a253b,
                );
                for chain in [
                    &[(34., 26.), (42., 34.), (52., 48.), (60., 54.)][..],
                    &[(69., 25.), (62., 34.), (52., 48.), (45., 55.)],
                    &[(51., 28.), (52., 48.), (52., 57.)],
                    &[(26., 42.), (37., 44.), (52., 48.), (69., 44.), (78., 42.)],
                    &[(34., 34.), (42., 36.), (51., 37.), (61., 36.), (71., 34.)],
                    &[
                        (34., 50.),
                        (42., 50.),
                        (47., 53.),
                        (52., 54.),
                        (57., 53.),
                        (63., 50.),
                        (70., 50.),
                    ],
                ] {
                    g.stroke(chain, 0.75, 0x652031);
                }
                for lens in [
                    &[
                        (29.5, 38.),
                        (37., 39.),
                        (49.3, 44.),
                        (46.5, 49.),
                        (41., 51.),
                        (35., 49.),
                        (31.5, 44.),
                    ][..],
                    &[
                        (73.5, 38.),
                        (66., 39.),
                        (53.7, 44.),
                        (56.5, 49.),
                        (62., 51.),
                        (68., 49.),
                        (71.5, 44.),
                    ],
                ] {
                    g.panel(lens, 0x251c2a);
                }
                g.metal(
                    &[
                        (32., 40.),
                        (38., 41.),
                        (46.8, 44.7),
                        (44.5, 48.),
                        (40.5, 49.),
                        (36., 47.),
                        (33.5, 44.),
                    ],
                    &[],
                    0xf3fafc,
                    0xa5bbc9,
                );
                g.metal(
                    &[
                        (71., 40.),
                        (65., 41.),
                        (56.2, 44.7),
                        (58.5, 48.),
                        (62.5, 49.),
                        (67., 47.),
                        (69.5, 44.),
                    ],
                    &[],
                    0xf3fafc,
                    0xa5bbc9,
                );
                for y in [60., 74., 78.] {
                    g.stroke(&[(45., y), (51., y + 1.), (57., y)], 0.7, 0x692235);
                }
                g.stroke(&[(49., 67.), (52., 69.), (55., 67.)], 0.8, 0x281829);
            }
        }
    }
}

fn color(rgb: u32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}

struct Garment<'a>(&'a mut Pixmap);

impl Garment<'_> {
    fn scale() -> Transform {
        Transform::from_scale(1.92, 1.92)
    }

    fn path(points: &[(f32, f32)], close: bool) -> Path {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            path.line_to(x, y);
        }
        if close {
            path.close();
        }
        path.finish().expect("costume path")
    }

    fn paint(rgb: u32) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(color(rgb));
        paint.anti_alias = true;
        paint
    }

    fn metal(&mut self, outline: &[(f32, f32)], cutouts: &[&[(f32, f32)]], top: u32, bottom: u32) {
        let mut builder = PathBuilder::new();
        for points in std::iter::once(outline).chain(cutouts.iter().copied()) {
            builder.move_to(points[0].0, points[0].1);
            for &(x, y) in &points[1..] {
                builder.line_to(x, y);
            }
            builder.close();
        }
        let path = builder.finish().expect("garment outlines");
        let bounds = path.bounds();
        let mut paint = Self::paint(top);
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(bounds.left(), bounds.top()),
            Point::from_xy(bounds.right(), bounds.bottom()),
            vec![
                GradientStop::new(0.0, color(top)),
                GradientStop::new(1.0, color(bottom)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
        }
        self.0
            .fill_path(&path, &paint, FillRule::EvenOdd, Self::scale(), None);
    }

    fn panel(&mut self, points: &[(f32, f32)], rgb: u32) {
        self.0.fill_path(
            &Self::path(points, true),
            &Self::paint(rgb),
            FillRule::Winding,
            Self::scale(),
            None,
        );
    }

    fn stroke(&mut self, points: &[(f32, f32)], width: f32, rgb: u32) {
        let stroke = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        self.0.stroke_path(
            &Self::path(points, false),
            &Self::paint(rgb),
            &stroke,
            Self::scale(),
            None,
        );
    }

    fn disk(&mut self, x: f32, y: f32, r: f32, rgb: u32) {
        let path =
            PathBuilder::from_oval(Rect::from_xywh(x - r, y - r, 2. * r, 2. * r).unwrap()).unwrap();
        self.0.fill_path(
            &path,
            &Self::paint(rgb),
            FillRule::Winding,
            Self::scale(),
            None,
        );
    }

    fn star(&mut self, x: f32, y: f32, r: f32, rgb: u32) {
        let points = std::array::from_fn::<_, 10, _>(|index| {
            let a = (index as f32 / 5.0 - 0.5) * std::f32::consts::PI;
            let radius = r * if index % 2 == 0 { 1.0 } else { 0.43 };
            (x + a.cos() * radius, y + a.sin() * radius)
        });
        self.panel(&points, rgb);
    }
}
