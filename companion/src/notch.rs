//! Desktop frame silhouettes. Corner order is top-left, top-right, bottom-right, bottom-left.

use tiny_skia::{Color, Path, PathBuilder};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    Classic,
    Capsule,
    Pixel,
    Chisel,
}

impl Style {
    pub const CHOICES: [(Self, &'static str); 4] = [
        (Self::Classic, "Classic"),
        (Self::Capsule, "Capsule"),
        (Self::Pixel, "Pixel Arcade"),
        (Self::Chisel, "Chisel"),
    ];

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "classic" => Some(Self::Classic),
            "capsule" => Some(Self::Capsule),
            "pixel" => Some(Self::Pixel),
            "chisel" => Some(Self::Chisel),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Capsule => "capsule",
            Self::Pixel => "pixel",
            Self::Chisel => "chisel",
        }
    }

    pub fn geometry(self) -> (f32, f32, f32) {
        match self {
            Self::Classic => (190.0, 112.0, 30.0),
            Self::Capsule => (156.0, 108.0, 52.0),
            Self::Pixel => (172.0, 118.0, 18.0),
            Self::Chisel => (164.0, 108.0, 25.0),
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Classic => Color::BLACK,
            Self::Capsule => Color::from_rgba8(13, 12, 19, 255),
            Self::Pixel => Color::from_rgba8(12, 17, 10, 255),
            Self::Chisel => Color::from_rgba8(19, 23, 21, 255),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy)]
pub struct Dock {
    pub edge: Edge,
    touching: [bool; 4],
}

impl Dock {
    pub fn touches(self, edge: Edge) -> bool {
        self.touching[match edge {
            Edge::Top => 0,
            Edge::Right => 1,
            Edge::Bottom => 2,
            Edge::Left => 3,
        }]
    }

    pub fn from_gaps(gaps: [f32; 4], tolerance: f32) -> Self {
        let edges = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];
        let index = (0..4)
            .min_by(|a, b| gaps[*a].abs().total_cmp(&gaps[*b].abs()))
            .unwrap_or(0);
        let mut touching = gaps.map(|gap| gap.abs() <= tolerance);
        touching[index] = true;
        Self {
            edge: edges[index],
            touching,
        }
    }

    pub fn corners(self, radius: f32) -> [f32; 4] {
        let [top, right, bottom, left] = self.touching;
        if self.touching.iter().filter(|p| **p).count() > 1 {
            return [
                !(top || left),
                !(top || right),
                !(bottom || right),
                !(bottom || left),
            ]
            .map(|exposed| if exposed { radius } else { 0.0 });
        }
        match self.edge {
            Edge::Top => [0.0, 0.0, radius, radius],
            Edge::Right => [radius, 0.0, 0.0, radius],
            Edge::Bottom => [radius, radius, 0.0, 0.0],
            Edge::Left => [0.0, radius, radius, 0.0],
        }
    }
}

/// Draw either a smooth corner or explicit 3-step pixel cut. The points for all
/// four corners are transformed from the same local curve to keep them aligned.
pub fn outline((x, y, w, h): (f32, f32, f32, f32), radii: [f32; 4], style: Style) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radii.map(|r| r.min(w * 0.5).min(h * 0.5).max(0.0));
    const K: f32 = 0.552_284_8;
    let mut p = PathBuilder::new();
    p.move_to(x + r[0], y);
    let corners = [
        ((x + w, y), (0.0, 1.0), (-1.0, 0.0), r[1]),
        ((x + w, y + h), (-1.0, 0.0), (0.0, -1.0), r[2]),
        ((x, y + h), (0.0, -1.0), (1.0, 0.0), r[3]),
        ((x, y), (1.0, 0.0), (0.0, 1.0), r[0]),
    ];
    for ((cx, cy), (ox, oy), (ix, iy), radius) in corners {
        let point = |i: f32, o: f32| {
            (
                cx + radius * (ix * i + ox * o),
                cy + radius * (iy * i + oy * o),
            )
        };
        let (sx, sy) = point(1.0, 0.0);
        p.line_to(sx, sy);
        if radius == 0.0 {
            continue;
        }
        if style == Style::Chisel {
            let (px, py) = point(0.0, 1.0);
            p.line_to(px, py);
        } else if style == Style::Pixel {
            for (i, o) in [
                (0.66, 0.0),
                (0.66, 0.29),
                (0.29, 0.29),
                (0.29, 0.66),
                (0.0, 0.66),
                (0.0, 1.0),
            ] {
                let (px, py) = point(i, o);
                p.line_to(px, py);
            }
        } else {
            let (a, b) = point(1.0 - K, 0.0);
            let (c, d) = point(0.0, 1.0 - K);
            let (ex, ey) = point(0.0, 1.0);
            p.cubic_to(a, b, c, d, ex, ey);
        }
    }
    p.close();
    p.finish()
}
