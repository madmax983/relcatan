//! Where the island's corners, sides and hexes are on screen, and which of
//! them a click lands on.
//!
//! Everything here is plain arithmetic over the lattice the `VERTEX` relvar
//! stores (see `isles::board`): a hex at axial `(q, r)` is centred at
//! lattice point `(2q + r, 3r)` and its corners are offset by `(0, ±2)` and
//! `(±1, ±1)`. One lattice step is half a hex width horizontally and half a
//! side vertically, so with sides of `s` pixels a lattice point `(x, y)` is
//! drawn at `(x · s·√3/2, y · s/2)`, and the hexes come out regular.

use std::collections::{BTreeMap, BTreeSet};

use isles::{EdgeId, TileId, VertexId};
use isles_cli::render::BoardView;

/// How far a harbor's label stands off the middle of its side, in sides.
///
/// Its corners are then sqrt(0.5^2 + 0.62^2) = 0.80 sides away: more than
/// the disc (0.3) plus a citadel's reach from its corner (0.42).
pub const HARBOR_REACH: f32 = 0.62;

/// Half a hex width, in sides: `√3 / 2`.
pub const HALF_WIDTH: f32 = 0.866_025_4;

/// Room left around the island for the harbors, in sides.
pub const MARGIN: f32 = 1.35;

/// How close to a corner a click must land, in sides.
pub const CORNER_REACH: f32 = 0.3;

/// How close to the middle part of a side a click must land, in sides.
pub const SIDE_REACH: f32 = 0.22;

/// The part of a side, from each end, that belongs to its corners rather
/// than to the side (as a fraction of the side).
pub const SIDE_END: f32 = 0.15;

/// A point on screen, in pixels, relative to the board's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pt {
    /// Pixels rightwards.
    pub x: f32,
    /// Pixels downwards.
    pub y: f32,
}

impl Pt {
    /// A point.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// The distance to `other`.
    #[must_use]
    pub fn distance(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    /// The point `t` of the way from `self` to `other`.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self::new(
            (other.x - self.x).mul_add(t, self.x),
            (other.y - self.y).mul_add(t, self.y),
        )
    }
}

/// A corner, side or hex: something a player can click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Spot {
    /// A corner, where outposts and citadels stand.
    Corner(VertexId),
    /// A side, where causeways run.
    Side(EdgeId),
    /// A hex, where the storm goes.
    Hex(TileId),
}

/// The spots that may be clicked now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clickable {
    /// Corners.
    pub corners: BTreeSet<VertexId>,
    /// Sides.
    pub sides: BTreeSet<EdgeId>,
    /// Hexes.
    pub hexes: BTreeSet<TileId>,
}

impl Clickable {
    /// Whether nothing may be clicked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.corners.is_empty() && self.sides.is_empty() && self.hexes.is_empty()
    }

    /// Whether `spot` may be clicked.
    #[must_use]
    pub fn contains(&self, spot: Spot) -> bool {
        match spot {
            Spot::Corner(v) => self.corners.contains(&v),
            Spot::Side(e) => self.sides.contains(&e),
            Spot::Hex(t) => self.hexes.contains(&t),
        }
    }

    /// How many spots may be clicked.
    #[must_use]
    pub fn len(&self) -> usize {
        self.corners.len() + self.sides.len() + self.hexes.len()
    }
}

/// The island's shape, read once from the relvars: corner positions, the
/// corners of each side, and each hex's centre and corners in drawing order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geometry {
    /// Corner lattice positions.
    pub corners: BTreeMap<VertexId, (i64, i64)>,
    /// The two corners of each side.
    pub sides: BTreeMap<EdgeId, (VertexId, VertexId)>,
    /// Each hex's centre (lattice) and its corners, clockwise from the top.
    pub hexes: BTreeMap<TileId, ((f32, f32), Vec<VertexId>)>,
}

impl Geometry {
    /// The shape of the island in `view`.
    #[must_use]
    pub fn new(view: &BoardView) -> Self {
        let mut hexes = BTreeMap::new();
        for hex in &view.hexes {
            let points: Vec<(VertexId, (i64, i64))> = hex
                .corners
                .iter()
                .filter_map(|v| view.corners.get(v).map(|&p| (*v, p)))
                .collect();
            if points.is_empty() {
                continue;
            }
            let n = points.len() as f32;
            let cx = points.iter().map(|(_, p)| p.0 as f32).sum::<f32>() / n;
            let cy = points.iter().map(|(_, p)| p.1 as f32).sum::<f32>() / n;
            let mut ring = points;
            // Clockwise on screen (y grows downwards), starting at the top.
            ring.sort_by(|(_, a), (_, b)| {
                let angle = |p: &(i64, i64)| {
                    let a = (p.0 as f32 - cx).atan2(-(p.1 as f32 - cy));
                    if a < 0.0 {
                        a + std::f32::consts::TAU
                    } else {
                        a
                    }
                };
                angle(a).total_cmp(&angle(b))
            });
            hexes.insert(
                hex.id,
                ((cx, cy), ring.into_iter().map(|(v, _)| v).collect()),
            );
        }
        Self {
            corners: view.corners.clone(),
            sides: view.sides.clone(),
            hexes,
        }
    }

    /// The centre of the island, in lattice units.
    #[must_use]
    pub fn centre(&self) -> (f32, f32) {
        let (min, max) = self.extent();
        (f32::midpoint(min.0, max.0), f32::midpoint(min.1, max.1))
    }

    /// The smallest and largest corner coordinates, in lattice units.
    #[must_use]
    pub fn extent(&self) -> ((f32, f32), (f32, f32)) {
        let xs = self.corners.values().map(|p| p.0 as f32);
        let ys = self.corners.values().map(|p| p.1 as f32);
        let min_x = xs.clone().fold(f32::INFINITY, f32::min);
        let max_x = xs.fold(f32::NEG_INFINITY, f32::max);
        let min_y = ys.clone().fold(f32::INFINITY, f32::min);
        let max_y = ys.fold(f32::NEG_INFINITY, f32::max);
        if min_x > max_x || min_y > max_y {
            return ((0.0, 0.0), (0.0, 0.0));
        }
        ((min_x, min_y), (max_x, max_y))
    }
}

/// How the lattice maps onto a board of a given size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// The length of a hex side, in pixels.
    pub side: f32,
    /// Where lattice point `(0, 0)` is drawn.
    pub origin: Pt,
}

impl Layout {
    /// The largest layout that fits the island, with room for its harbors,
    /// into a board `width` × `height` pixels, centred.
    #[must_use]
    pub fn fit(geometry: &Geometry, width: f32, height: f32) -> Self {
        let ((min_x, min_y), (max_x, max_y)) = geometry.extent();
        let span_x = (max_x - min_x).mul_add(HALF_WIDTH, 2.0 * MARGIN);
        let span_y = (max_y - min_y).mul_add(0.5, 2.0 * MARGIN);
        let side = (width.max(1.0) / span_x).min(height.max(1.0) / span_y);
        let (cx, cy) = geometry.centre();
        let origin = Pt::new(
            (-cx * HALF_WIDTH).mul_add(side, width / 2.0),
            (-cy * 0.5).mul_add(side, height / 2.0),
        );
        Self { side, origin }
    }

    /// Where lattice point `(x, y)` is drawn.
    #[must_use]
    pub fn to_screen(&self, x: f32, y: f32) -> Pt {
        Pt::new(
            (x * HALF_WIDTH).mul_add(self.side, self.origin.x),
            (y * 0.5).mul_add(self.side, self.origin.y),
        )
    }

    /// The lattice point drawn at `p`.
    #[must_use]
    pub fn to_lattice(&self, p: Pt) -> (f32, f32) {
        (
            (p.x - self.origin.x) / (self.side * HALF_WIDTH),
            (p.y - self.origin.y) / (self.side * 0.5),
        )
    }

    /// Where corner `v` is drawn.
    #[must_use]
    pub fn corner(&self, geometry: &Geometry, v: VertexId) -> Option<Pt> {
        geometry
            .corners
            .get(&v)
            .map(|&(x, y)| self.to_screen(x as f32, y as f32))
    }

    /// Where side `e`'s two ends are drawn.
    #[must_use]
    pub fn side_ends(&self, geometry: &Geometry, e: EdgeId) -> Option<(Pt, Pt)> {
        let &(a, b) = geometry.sides.get(&e)?;
        Some((self.corner(geometry, a)?, self.corner(geometry, b)?))
    }

    /// Where hex `t`'s centre is drawn.
    #[must_use]
    pub fn hex_centre(&self, geometry: &Geometry, t: TileId) -> Option<Pt> {
        geometry
            .hexes
            .get(&t)
            .map(|&((x, y), _)| self.to_screen(x, y))
    }

    /// Hex `t`'s outline, clockwise from the top.
    #[must_use]
    pub fn hex_outline(&self, geometry: &Geometry, t: TileId) -> Vec<Pt> {
        geometry.hexes.get(&t).map_or_else(Vec::new, |(_, ring)| {
            ring.iter()
                .filter_map(|v| self.corner(geometry, *v))
                .collect()
        })
    }

    /// Where a harbor on side `e` is labelled: off the coast, straight out
    /// from the side (along its normal, away from the middle of the
    /// island), far enough that a building on either end of the side
    /// clears the harbor's disc.
    #[must_use]
    pub fn harbor_anchor(&self, geometry: &Geometry, e: EdgeId) -> Option<Pt> {
        let (a, b) = self.side_ends(geometry, e)?;
        let mid = a.lerp(b, 0.5);
        let (sx, sy) = (b.x - a.x, b.y - a.y);
        let len = sx.hypot(sy);
        if len <= f32::EPSILON {
            return Some(mid);
        }
        let (mut nx, mut ny) = (-sy / len, sx / len);
        let (cx, cy) = geometry.centre();
        let centre = self.to_screen(cx, cy);
        if nx.mul_add(mid.x - centre.x, ny * (mid.y - centre.y)) < 0.0 {
            (nx, ny) = (-nx, -ny);
        }
        let reach = HARBOR_REACH * self.side;
        Some(Pt::new(nx.mul_add(reach, mid.x), ny.mul_add(reach, mid.y)))
    }

    /// The spot under `p` among the `clickable` ones: the nearest corner
    /// within reach, else the nearest side within reach of its middle part,
    /// else the hex containing `p`.
    #[must_use]
    pub fn hit(&self, geometry: &Geometry, p: Pt, clickable: &Clickable) -> Option<Spot> {
        let nearest_corner = clickable
            .corners
            .iter()
            .filter_map(|&v| Some((v, self.corner(geometry, v)?.distance(p))))
            .filter(|&(_, d)| d <= CORNER_REACH * self.side)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((v, _)) = nearest_corner {
            return Some(Spot::Corner(v));
        }
        let nearest_side = clickable
            .sides
            .iter()
            .filter_map(|&e| {
                let (a, b) = self.side_ends(geometry, e)?;
                Some((e, side_distance(a, b, p)?))
            })
            .filter(|&(_, d)| d <= SIDE_REACH * self.side)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((e, _)) = nearest_side {
            return Some(Spot::Side(e));
        }
        clickable
            .hexes
            .iter()
            .find(|&&t| self.inside_hex(geometry, t, p))
            .map(|&t| Spot::Hex(t))
    }

    /// Whether `p` lies inside hex `t` (a regular pointy-top hexagon).
    #[must_use]
    pub fn inside_hex(&self, geometry: &Geometry, t: TileId, p: Pt) -> bool {
        let Some(c) = self.hex_centre(geometry, t) else {
            return false;
        };
        let dx = (p.x - c.x).abs() / self.side;
        let dy = (p.y - c.y).abs() / self.side;
        dx <= HALF_WIDTH && dy <= 1.0 - dx / 3.0_f32.sqrt()
    }
}

/// The distance from `p` to the middle part of side `a`–`b` (leaving out
/// [`SIDE_END`] at each end), or `None` if `p` is beside one of its ends.
fn side_distance(a: Pt, b: Pt, p: Pt) -> Option<f32> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx.mul_add(dx, dy * dy);
    if len2 <= f32::EPSILON {
        return None;
    }
    let t = (p.x - a.x).mul_add(dx, (p.y - a.y) * dy) / len2;
    if !(SIDE_END..=1.0 - SIDE_END).contains(&t) {
        return None;
    }
    Some(a.lerp(b, t).distance(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use isles::Game;
    use proptest::prelude::*;

    fn geometry() -> Geometry {
        let config = isles::Config {
            seed: 5,
            seats: vec![isles::Seat::human("You"), isles::Seat::bot("Rook")],
        };
        let game = Game::new_in_memory(&config).unwrap();
        Geometry::new(&BoardView::read(&game).unwrap())
    }

    fn all(geometry: &Geometry) -> Clickable {
        Clickable {
            corners: geometry.corners.keys().copied().collect(),
            sides: geometry.sides.keys().copied().collect(),
            hexes: geometry.hexes.keys().copied().collect(),
        }
    }

    #[test]
    fn the_island_has_19_hexes_with_six_corners_each() {
        let g = geometry();
        assert_eq!(g.hexes.len(), 19);
        assert_eq!(g.corners.len(), 54);
        assert_eq!(g.sides.len(), 72);
        assert!(g.hexes.values().all(|(_, ring)| ring.len() == 6));
        assert_eq!(g.extent(), ((-5.0, -8.0), (5.0, 8.0)));
        assert_eq!(g.centre(), (0.0, 0.0));
    }

    #[test]
    fn hexes_are_regular_and_ordered_clockwise_from_the_top() {
        let g = geometry();
        let layout = Layout::fit(&g, 900.0, 800.0);
        for &t in g.hexes.keys() {
            let outline = layout.hex_outline(&g, t);
            let centre = layout.hex_centre(&g, t).unwrap();
            assert_eq!(outline.len(), 6);
            for (i, p) in outline.iter().enumerate() {
                assert!((p.distance(centre) - layout.side).abs() < 0.01);
                let next = outline[(i + 1) % 6];
                assert!((p.distance(next) - layout.side).abs() < 0.01);
            }
            assert!(
                outline[0].y < layout.side.mul_add(-0.99, centre.y),
                "starts at the top"
            );
            assert!(outline[1].x > centre.x, "then goes right (clockwise)");
        }
    }

    #[test]
    fn the_layout_fits_the_board_and_centres_the_island() {
        let g = geometry();
        for (w, h) in [(900.0, 800.0), (400.0, 1200.0), (1600.0, 500.0)] {
            let layout = Layout::fit(&g, w, h);
            for &v in g.corners.keys() {
                let p = layout.corner(&g, v).unwrap();
                assert!(p.x > 0.0 && p.x < w && p.y > 0.0 && p.y < h);
            }
            for harbor in g.sides.keys() {
                let p = layout.harbor_anchor(&g, *harbor).unwrap();
                assert!(p.x > 0.0 && p.x < w && p.y > 0.0 && p.y < h);
            }
            assert!((layout.origin.x - w / 2.0).abs() < 0.01);
            assert!((layout.origin.y - h / 2.0).abs() < 0.01);
        }
    }

    #[test]
    fn harbors_sit_outside_the_coast() {
        let g = geometry();
        let layout = Layout::fit(&g, 900.0, 800.0);
        let centre = layout.to_screen(0.0, 0.0);
        for &e in g.sides.keys() {
            let (a, b) = layout.side_ends(&g, e).unwrap();
            let anchor = layout.harbor_anchor(&g, e).unwrap();
            assert!(anchor.distance(centre) > a.lerp(b, 0.5).distance(centre));
        }
    }

    /// Regression: anchors pushed out radially from the island's middle sat
    /// 0.41 sides from a corner on slanted coasts, so a building there
    /// covered the harbor's disc.
    #[test]
    fn harbor_labels_clear_buildings_on_their_corners() {
        let g = geometry();
        let layout = Layout::fit(&g, 1080.0, 960.0);
        for &e in g.sides.keys() {
            let (a, b) = layout.side_ends(&g, e).unwrap();
            let anchor = layout.harbor_anchor(&g, e).unwrap();
            for end in <[Pt; 2]>::from((a, b)) {
                assert!(
                    anchor.distance(end) >= 0.75 * layout.side,
                    "side {e:?}: {} sides",
                    anchor.distance(end) / layout.side
                );
            }
        }
    }

    #[test]
    fn nothing_is_hit_when_nothing_is_clickable_or_the_click_is_at_sea() {
        let g = geometry();
        let layout = Layout::fit(&g, 900.0, 800.0);
        let centre = layout.hex_centre(&g, TileId(9)).unwrap();
        assert_eq!(layout.hit(&g, centre, &Clickable::default()), None);
        assert_eq!(layout.hit(&g, Pt::new(1.0, 1.0), &all(&g)), None);
        assert!(Clickable::default().is_empty());
        assert_eq!(all(&g).len(), 54 + 72 + 19);
    }

    #[test]
    fn corners_win_over_sides_and_sides_over_hexes() {
        let g = geometry();
        let layout = Layout::fit(&g, 900.0, 800.0);
        let clickable = all(&g);
        let (&e, &(a, _)) = g.sides.iter().next().unwrap();
        let corner = layout.corner(&g, a).unwrap();
        assert_eq!(layout.hit(&g, corner, &clickable), Some(Spot::Corner(a)));
        let (pa, pb) = layout.side_ends(&g, e).unwrap();
        assert_eq!(
            layout.hit(&g, pa.lerp(pb, 0.5), &clickable),
            Some(Spot::Side(e))
        );
        assert!(clickable.contains(Spot::Side(e)));
        assert!(!Clickable::default().contains(Spot::Hex(TileId(0))));
    }

    #[test]
    fn a_side_is_not_hit_beside_its_ends() {
        let a = Pt::new(0.0, 0.0);
        let b = Pt::new(10.0, 0.0);
        assert_eq!(side_distance(a, b, Pt::new(-1.0, 0.0)), None);
        assert_eq!(side_distance(a, b, Pt::new(11.0, 0.0)), None);
        assert_eq!(side_distance(a, a, Pt::new(0.0, 0.0)), None);
        assert_eq!(side_distance(a, b, Pt::new(5.0, 2.0)), Some(2.0));
    }

    #[test]
    fn an_empty_geometry_has_an_empty_extent() {
        let g = Geometry::default();
        assert_eq!(g.extent(), ((0.0, 0.0), (0.0, 0.0)));
        let layout = Layout::fit(&g, 100.0, 100.0);
        assert!(layout.side > 0.0);
        assert_eq!(layout.hex_outline(&g, TileId(0)), Vec::new());
        assert_eq!(layout.harbor_anchor(&g, EdgeId(0)), None);
        assert!(!layout.inside_hex(&g, TileId(0), Pt::new(50.0, 50.0)));
    }

    fn offset(angle: f32, fraction: f32, reach: f32) -> (f32, f32) {
        (
            angle.cos() * fraction * reach,
            angle.sin() * fraction * reach,
        )
    }

    proptest! {
        #[test]
        fn screen_and_lattice_round_trip(
            w in 200.0f32..3000.0, h in 200.0f32..3000.0,
            x in -6.0f32..6.0, y in -9.0f32..9.0,
        ) {
            let g = geometry();
            let layout = Layout::fit(&g, w, h);
            let (lx, ly) = layout.to_lattice(layout.to_screen(x, y));
            prop_assert!((lx - x).abs() < 1e-3 && (ly - y).abs() < 1e-3);
        }

        #[test]
        fn a_click_near_a_corner_hits_it(
            w in 300.0f32..2500.0, h in 300.0f32..2500.0,
            index in 0usize..54, angle in 0.0f32..6.3, fraction in 0.0f32..0.95,
        ) {
            let g = geometry();
            let layout = Layout::fit(&g, w, h);
            let v = *g.corners.keys().nth(index).unwrap();
            let (dx, dy) = offset(angle, fraction, CORNER_REACH * layout.side);
            let c = layout.corner(&g, v).unwrap();
            let p = Pt::new(c.x + dx, c.y + dy);
            prop_assert_eq!(layout.hit(&g, p, &all(&g)), Some(Spot::Corner(v)));
        }

        #[test]
        fn a_click_near_the_middle_of_a_side_hits_it(
            w in 300.0f32..2500.0, h in 300.0f32..2500.0,
            index in 0usize..72, along in 0.3f32..0.7, across in -0.95f32..0.95,
        ) {
            let g = geometry();
            let layout = Layout::fit(&g, w, h);
            let e = *g.sides.keys().nth(index).unwrap();
            let (a, b) = layout.side_ends(&g, e).unwrap();
            let on = a.lerp(b, along);
            let (dx, dy) = ((b.x - a.x) / layout.side, (b.y - a.y) / layout.side);
            let reach = across * SIDE_REACH * layout.side;
            let p = Pt::new(dy.mul_add(-reach, on.x), dx.mul_add(reach, on.y));
            let clickable = Clickable { sides: g.sides.keys().copied().collect(), ..Clickable::default() };
            prop_assert_eq!(layout.hit(&g, p, &clickable), Some(Spot::Side(e)));
        }

        #[test]
        fn a_click_inside_a_hex_hits_it(
            w in 300.0f32..2500.0, h in 300.0f32..2500.0,
            index in 0usize..19, angle in 0.0f32..6.3, fraction in 0.0f32..0.98,
        ) {
            let g = geometry();
            let layout = Layout::fit(&g, w, h);
            let t = *g.hexes.keys().nth(index).unwrap();
            let c = layout.hex_centre(&g, t).unwrap();
            let (dx, dy) = offset(angle, fraction, HALF_WIDTH * layout.side);
            let p = Pt::new(c.x + dx, c.y + dy);
            let clickable = Clickable { hexes: g.hexes.keys().copied().collect(), ..Clickable::default() };
            prop_assert_eq!(layout.hit(&g, p, &clickable), Some(Spot::Hex(t)));
        }

        #[test]
        fn every_hit_is_clickable_and_near_what_it_names(
            w in 300.0f32..2000.0, h in 300.0f32..2000.0,
            px in 0.0f32..1.0, py in 0.0f32..1.0, mask in 0u64..u64::MAX,
        ) {
            let g = geometry();
            let layout = Layout::fit(&g, w, h);
            let pick = |i: usize| mask >> (i % 64) & 1 == 1;
            let clickable = Clickable {
                corners: g.corners.keys().enumerate().filter(|(i, _)| pick(*i)).map(|(_, v)| *v).collect(),
                sides: g.sides.keys().enumerate().filter(|(i, _)| pick(i + 7)).map(|(_, e)| *e).collect(),
                hexes: g.hexes.keys().enumerate().filter(|(i, _)| pick(i + 13)).map(|(_, t)| *t).collect(),
            };
            let p = Pt::new(px * w, py * h);
            match layout.hit(&g, p, &clickable) {
                None => {}
                Some(spot) => {
                    prop_assert!(clickable.contains(spot));
                    match spot {
                        Spot::Corner(v) => prop_assert!(
                            layout.corner(&g, v).unwrap().distance(p) <= CORNER_REACH.mul_add(layout.side, 1e-3)
                        ),
                        Spot::Side(e) => {
                            let (a, b) = layout.side_ends(&g, e).unwrap();
                            prop_assert!(a.lerp(b, 0.5).distance(p) <= layout.side);
                        }
                        Spot::Hex(t) => prop_assert!(layout.inside_hex(&g, t, p)),
                    }
                }
            }
        }
    }
}
