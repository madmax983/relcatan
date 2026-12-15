//! The island as a list of shapes to paint, in board pixels.
//!
//! Building the picture is pure: [`Scene::draw`] turns a [`Snapshot`] into
//! polygons, lines, circles and text, and the gpui canvas only paints them.
//! So what the board shows (6 and 8 in red, the storm, highlights only
//! where the player may click, pieces in their owners' colours) is tested
//! without a window.

use isles::board::pips;
use isles::{BuildingKind, PlayerId, Terrain, TileId};

use crate::geometry::{Layout, Pt, Spot};
use crate::palette;
use crate::table::Snapshot;

/// The smallest text drawn on the board, in pixels, however small the
/// window: below it labels cannot be read.
pub const MIN_TEXT: f32 = 8.0;

/// The smallest radius of a token's pip dot, in pixels, so that the dots
/// stay apart instead of merging into a bar.
pub const MIN_PIP: f32 = 1.2;

/// A colour with an opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    /// `0xRRGGBB`.
    pub rgb: u32,
    /// From 0 (invisible) to 1 (opaque).
    pub alpha: f32,
}

impl Paint {
    /// An opaque colour.
    #[must_use]
    pub const fn solid(rgb: u32) -> Self {
        Self { rgb, alpha: 1.0 }
    }

    /// A translucent colour.
    #[must_use]
    pub const fn faded(rgb: u32, alpha: f32) -> Self {
        Self { rgb, alpha }
    }

    /// As `0xRRGGBBAA`.
    #[must_use]
    pub fn rgba(self) -> u32 {
        (self.rgb << 8) | (self.alpha.clamp(0.0, 1.0) * 255.0).round() as u32
    }
}

/// What a shape stands for, so tests (and hover effects) can find it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Scenery: sea, terrain names, harbor piers.
    Scenery,
    /// A hex.
    Hex(TileId),
    /// A number token or its pips.
    Token(TileId),
    /// The storm.
    Storm(TileId),
    /// A harbor label.
    Harbor,
    /// A player's piece.
    Piece(PlayerId),
    /// A spot the player may click.
    Highlight(Spot),
}

/// One thing to paint.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A filled and/or outlined polygon.
    Polygon {
        /// Its corners.
        points: Vec<Pt>,
        /// Its fill.
        fill: Option<Paint>,
        /// Its outline and width.
        outline: Option<(Paint, f32)>,
        /// What it is.
        role: Role,
    },
    /// A straight line.
    Line {
        /// One end.
        from: Pt,
        /// The other end.
        to: Pt,
        /// Its width.
        width: f32,
        /// Its colour.
        paint: Paint,
        /// What it is.
        role: Role,
    },
    /// A circle.
    Circle {
        /// Its centre.
        centre: Pt,
        /// Its radius.
        radius: f32,
        /// Its fill.
        fill: Paint,
        /// Its outline and width.
        outline: Option<(Paint, f32)>,
        /// What it is.
        role: Role,
    },
    /// A line of text centred on a point.
    Text {
        /// Its centre.
        at: Pt,
        /// The text.
        text: String,
        /// Font size in pixels.
        size: f32,
        /// Its colour.
        paint: Paint,
        /// Bold or not.
        bold: bool,
        /// What it is.
        role: Role,
    },
}

impl Shape {
    /// What the shape stands for.
    #[must_use]
    pub const fn role(&self) -> Role {
        match self {
            Self::Polygon { role, .. }
            | Self::Line { role, .. }
            | Self::Circle { role, .. }
            | Self::Text { role, .. } => *role,
        }
    }
}

/// The board, ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// Where the lattice is drawn.
    pub layout: Layout,
    /// Shapes, back to front.
    pub shapes: Vec<Shape>,
}

/// A short label for a terrain.
#[must_use]
pub const fn terrain_label(t: Terrain) -> &'static str {
    match t {
        Terrain::Forest => "forest",
        Terrain::ClayPit => "clay pit",
        Terrain::Saltmarsh => "saltmarsh",
        Terrain::Fields => "fields",
        Terrain::CopperHills => "copper hills",
        Terrain::Dunes => "dunes",
    }
}

impl Scene {
    /// Draws `snapshot` on a board `width` × `height` pixels, with the spot
    /// under the mouse (`hover`) drawn brighter if it may be clicked.
    #[must_use]
    pub fn draw(snapshot: &Snapshot, width: f32, height: f32, hover: Option<Spot>) -> Self {
        let geometry = &snapshot.geometry;
        let layout = Layout::fit(geometry, width, height);
        let mut scene = Self {
            layout,
            shapes: Vec::new(),
        };
        let shapes = &mut scene.shapes;
        draw_shallows(snapshot, &layout, shapes);
        draw_harbors(snapshot, &layout, shapes);
        draw_hexes(snapshot, &layout, shapes);
        draw_storm_targets(snapshot, &layout, hover, shapes);
        draw_causeways(snapshot, &layout, hover, shapes);
        draw_buildings(snapshot, &layout, hover, shapes);
        scene
    }

    /// The shapes standing for `role`.
    pub fn with_role(&self, role: Role) -> impl Iterator<Item = &Shape> {
        self.shapes.iter().filter(move |s| s.role() == role)
    }
}

/// The shallows: every hex drawn larger, under the island.
fn draw_shallows(snapshot: &Snapshot, layout: &Layout, shapes: &mut Vec<Shape>) {
    let geometry = &snapshot.geometry;
    for &t in geometry.hexes.keys() {
        if let Some(c) = layout.hex_centre(geometry, t) {
            let points = layout
                .hex_outline(geometry, t)
                .into_iter()
                .map(|p| c.lerp(p, 1.28))
                .collect();
            shapes.push(Shape::Polygon {
                points,
                fill: Some(Paint::solid(palette::SHALLOWS)),
                outline: None,
                role: Role::Scenery,
            });
        }
    }
}

/// The hexes, their names and tokens, and the storm.
fn draw_hexes(snapshot: &Snapshot, layout: &Layout, shapes: &mut Vec<Shape>) {
    let geometry = &snapshot.geometry;
    let s = layout.side;
    for hex in &snapshot.board.hexes {
        let Some(c) = layout.hex_centre(geometry, hex.id) else {
            continue;
        };
        shapes.push(Shape::Polygon {
            points: layout.hex_outline(geometry, hex.id),
            fill: Some(Paint::solid(palette::terrain(hex.terrain))),
            outline: Some((Paint::solid(palette::OUTLINE), (s * 0.04).max(1.0))),
            role: Role::Hex(hex.id),
        });
        shapes.push(Shape::Text {
            at: Pt::new(c.x, s.mul_add(-0.62, c.y)),
            text: terrain_label(hex.terrain).to_string(),
            size: (s * 0.15).max(MIN_TEXT),
            paint: Paint::faded(palette::OUTLINE, 0.75),
            bold: false,
            role: Role::Scenery,
        });
        if let Some(token) = hex.token {
            draw_token(shapes, hex.id, c, s, token);
        }
        if snapshot.board.storm == Some(hex.id) {
            shapes.push(Shape::Polygon {
                points: layout.hex_outline(geometry, hex.id),
                fill: Some(Paint::faded(palette::STORM, 0.6)),
                outline: None,
                role: Role::Storm(hex.id),
            });
            shapes.push(Shape::Text {
                at: Pt::new(c.x, s.mul_add(0.55, c.y)),
                text: "STORM".to_string(),
                size: (s * 0.18).max(MIN_TEXT),
                paint: Paint::solid(palette::TEXT),
                bold: true,
                role: Role::Storm(hex.id),
            });
        }
    }
}

/// The hexes the storm may move to, and the one it waits on for a victim.
fn draw_storm_targets(
    snapshot: &Snapshot,
    layout: &Layout,
    hover: Option<Spot>,
    shapes: &mut Vec<Shape>,
) {
    let geometry = &snapshot.geometry;
    let s = layout.side;
    for &t in &snapshot.clickable.hexes {
        let hot = hover == Some(Spot::Hex(t));
        shapes.push(Shape::Polygon {
            points: shrink(
                &layout.hex_outline(geometry, t),
                layout.hex_centre(geometry, t),
                0.93,
            ),
            fill: hot.then_some(Paint::faded(palette::HIGHLIGHT, 0.25)),
            outline: Some((
                Paint::faded(palette::HIGHLIGHT, if hot { 1.0 } else { 0.8 }),
                s * if hot { 0.08 } else { 0.05 },
            )),
            role: Role::Highlight(Spot::Hex(t)),
        });
    }
    if let Some((t, _)) = &snapshot.picks.raid {
        shapes.push(Shape::Polygon {
            points: shrink(
                &layout.hex_outline(geometry, *t),
                layout.hex_centre(geometry, *t),
                0.93,
            ),
            fill: Some(Paint::faded(palette::ACCENT, 0.3)),
            outline: Some((Paint::solid(palette::ACCENT), s * 0.08)),
            role: Role::Scenery,
        });
    }
}

/// Causeways, then the sides that may take one.
fn draw_causeways(
    snapshot: &Snapshot,
    layout: &Layout,
    hover: Option<Spot>,
    shapes: &mut Vec<Shape>,
) {
    let geometry = &snapshot.geometry;
    let s = layout.side;
    for (&e, &owner) in &snapshot.board.causeways {
        if let Some((a, b)) = layout.side_ends(geometry, e) {
            let (from, to) = (a.lerp(b, 0.12), a.lerp(b, 0.88));
            shapes.push(Shape::Line {
                from,
                to,
                width: s * 0.17,
                paint: Paint::solid(palette::OUTLINE),
                role: Role::Piece(owner),
            });
            shapes.push(Shape::Line {
                from,
                to,
                width: s * 0.11,
                paint: Paint::solid(palette::player(owner)),
                role: Role::Piece(owner),
            });
        }
    }
    for &e in &snapshot.clickable.sides {
        if let Some((a, b)) = layout.side_ends(geometry, e) {
            let hot = hover == Some(Spot::Side(e));
            let (from, to) = (a.lerp(b, 0.2), a.lerp(b, 0.8));
            shapes.push(Shape::Line {
                from,
                to,
                width: s * if hot { 0.17 } else { 0.11 },
                paint: Paint::faded(palette::OUTLINE, 0.8),
                role: Role::Highlight(Spot::Side(e)),
            });
            shapes.push(Shape::Line {
                from,
                to,
                width: s * if hot { 0.12 } else { 0.065 },
                paint: Paint::solid(if hot {
                    palette::lighten(palette::HIGHLIGHT, 0.6)
                } else {
                    palette::HIGHLIGHT
                }),
                role: Role::Highlight(Spot::Side(e)),
            });
        }
    }
}

/// Buildings, then the corners that may take one.
fn draw_buildings(
    snapshot: &Snapshot,
    layout: &Layout,
    hover: Option<Spot>,
    shapes: &mut Vec<Shape>,
) {
    let geometry = &snapshot.geometry;
    let s = layout.side;
    for (&v, &(owner, kind)) in &snapshot.board.buildings {
        if let Some(p) = layout.corner(geometry, v) {
            shapes.push(Shape::Polygon {
                points: building(kind, p, s),
                fill: Some(Paint::solid(palette::player(owner))),
                outline: Some((Paint::solid(palette::OUTLINE), (s * 0.035).max(1.0))),
                role: Role::Piece(owner),
            });
        }
    }
    for &v in &snapshot.clickable.corners {
        if let Some(p) = layout.corner(geometry, v) {
            let hot = hover == Some(Spot::Corner(v));
            let upgrade = snapshot.board.buildings.contains_key(&v);
            let (radius, fill, outline) = match (upgrade, hot) {
                (true, false) => (
                    0.3,
                    Paint::faded(palette::HIGHLIGHT, 0.0),
                    (palette::HIGHLIGHT, 0.05),
                ),
                (true, true) => (
                    0.32,
                    Paint::faded(palette::HIGHLIGHT, 0.3),
                    (palette::HIGHLIGHT, 0.07),
                ),
                (false, false) => (
                    0.13,
                    Paint::solid(palette::HIGHLIGHT),
                    (palette::OUTLINE, 0.03),
                ),
                (false, true) => (
                    0.19,
                    Paint::solid(palette::lighten(palette::HIGHLIGHT, 0.6)),
                    (palette::OUTLINE, 0.04),
                ),
            };
            shapes.push(Shape::Circle {
                centre: p,
                radius: s * radius,
                fill,
                outline: Some((Paint::solid(outline.0), (s * outline.1).max(1.0))),
                role: Role::Highlight(Spot::Corner(v)),
            });
        }
    }
}

/// `points` moved towards `centre` by `factor`.
fn shrink(points: &[Pt], centre: Option<Pt>, factor: f32) -> Vec<Pt> {
    centre.map_or_else(
        || points.to_vec(),
        |c| points.iter().map(|&p| c.lerp(p, factor)).collect(),
    )
}

/// A number token: a disc, the number (red when it is a 6 or an 8) and one
/// dot per pip.
fn draw_token(shapes: &mut Vec<Shape>, t: TileId, c: Pt, s: f32, token: u32) {
    let hot = token == 6 || token == 8;
    let ink = if hot {
        palette::HOT
    } else {
        palette::TOKEN_TEXT
    };
    shapes.push(Shape::Circle {
        centre: c,
        radius: s * 0.3,
        fill: Paint::solid(palette::TOKEN),
        outline: Some((Paint::solid(palette::OUTLINE), (s * 0.025).max(1.0))),
        role: Role::Token(t),
    });
    shapes.push(Shape::Text {
        at: Pt::new(c.x, s.mul_add(-0.04, c.y)),
        text: token.to_string(),
        size: (s * if hot { 0.3 } else { 0.25 }).max(MIN_TEXT),
        paint: Paint::solid(ink),
        bold: hot,
        role: Role::Token(t),
    });
    let n = pips(token);
    let gap = (s * 0.06).max(MIN_PIP * 2.5);
    let start = c.x - gap * (n as f32 - 1.0) / 2.0;
    for i in 0..n {
        shapes.push(Shape::Circle {
            centre: Pt::new(gap.mul_add(i as f32, start), s.mul_add(0.17, c.y)),
            radius: (s * 0.022).max(MIN_PIP),
            fill: Paint::solid(ink),
            outline: None,
            role: Role::Token(t),
        });
    }
}

/// Harbor piers and labels ("3:1", or "2:1" and the resource).
fn draw_harbors(snapshot: &Snapshot, layout: &Layout, shapes: &mut Vec<Shape>) {
    let geometry = &snapshot.geometry;
    let s = layout.side;
    for harbor in &snapshot.board.harbors {
        let (Some((a, b)), Some(anchor)) = (
            layout.side_ends(geometry, harbor.side),
            layout.harbor_anchor(geometry, harbor.side),
        ) else {
            continue;
        };
        for end in <[Pt; 2]>::from((a, b)) {
            shapes.push(Shape::Line {
                from: end.lerp(anchor, 0.15),
                to: anchor,
                width: s * 0.06,
                paint: Paint::solid(0x8b_6a_45),
                role: Role::Scenery,
            });
        }
        let (fill, ink, rate, word) =
            harbor
                .resource
                .map_or((palette::HARBOR, palette::TOKEN_TEXT, "3:1", "any"), |r| {
                    (
                        palette::resource(r),
                        palette::on_resource(r),
                        "2:1",
                        r.name(),
                    )
                });
        shapes.push(Shape::Circle {
            centre: anchor,
            radius: s * 0.3,
            fill: Paint::solid(fill),
            outline: Some((Paint::solid(palette::OUTLINE), (s * 0.03).max(1.0))),
            role: Role::Harbor,
        });
        shapes.push(Shape::Text {
            at: Pt::new(anchor.x, s.mul_add(-0.07, anchor.y)),
            text: rate.to_string(),
            size: (s * 0.19).max(MIN_TEXT),
            paint: Paint::solid(ink),
            bold: true,
            role: Role::Harbor,
        });
        shapes.push(Shape::Text {
            at: Pt::new(anchor.x, s.mul_add(0.12, anchor.y)),
            text: word.to_string(),
            size: (s * 0.13).max(MIN_TEXT),
            paint: Paint::solid(ink),
            bold: false,
            role: Role::Harbor,
        });
    }
}

/// The outline of a building at `p`: an outpost is a small house, a
/// citadel a larger keep with two towers.
fn building(kind: BuildingKind, p: Pt, s: f32) -> Vec<Pt> {
    let s = s * 1.25;
    let at = |dx: f32, dy: f32| Pt::new(dx.mul_add(s, p.x), dy.mul_add(s, p.y));
    match kind {
        BuildingKind::Outpost => vec![
            at(0.0, -0.2),
            at(0.15, -0.06),
            at(0.15, 0.14),
            at(-0.15, 0.14),
            at(-0.15, -0.06),
        ],
        BuildingKind::Citadel => vec![
            at(-0.25, 0.17),
            at(-0.25, -0.22),
            at(-0.12, -0.22),
            at(-0.12, -0.08),
            at(0.0, -0.2),
            at(0.12, -0.08),
            at(0.12, -0.22),
            at(0.25, -0.22),
            at(0.25, 0.17),
        ],
    }
}
