//! Island geometry and layout.
//!
//! The island is a hexagon of 19 pointy-top hexes (axial radius 2). Every
//! corner and side gets a stable id from its position alone, so ids mean the
//! same place on every island; only the terrain, number tokens and harbor
//! goods are shuffled by the seed.
//!
//! Corners live on an integer lattice. A hex at axial `(q, r)` is centred at
//! `(2q + r, 3r)` and its corners are offset by `(0,±2)` and `(±1,±1)`: in
//! units of half a hex width horizontally and half a side vertically, so
//! neighbouring hexes share corners exactly.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::{EdgeId, Resource, Terrain, TileId, VertexId};
use crate::rng::Rng;

/// Axial radius of the island.
pub const RADIUS: i64 = 2;

/// Corner offsets from a hex centre, clockwise from the top.
pub const CORNERS: [(i64, i64); 6] = [(0, -2), (1, -1), (1, 1), (0, 2), (-1, 1), (-1, -1)];

/// Terrain of the 19 hexes before shuffling.
pub const TERRAIN_MIX: [(Terrain, usize); 6] = [
    (Terrain::Forest, 4),
    (Terrain::ClayPit, 3),
    (Terrain::Saltmarsh, 4),
    (Terrain::Fields, 4),
    (Terrain::CopperHills, 3),
    (Terrain::Dunes, 1),
];

/// Number tokens of the 18 producing hexes before shuffling.
pub const TOKENS: [u32; 18] = [2, 3, 3, 4, 4, 5, 5, 6, 6, 8, 8, 9, 9, 10, 10, 11, 11, 12];

/// Number of harbors on the coast.
pub const HARBORS: usize = 9;

/// A hex of the island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hex {
    /// Its id.
    pub id: TileId,
    /// Axial column.
    pub q: i64,
    /// Axial row.
    pub r: i64,
    /// What it is made of.
    pub terrain: Terrain,
    /// Its number token; the dunes have none.
    pub token: Option<u32>,
    /// Its corners, clockwise from the top.
    pub corners: [VertexId; 6],
}

impl Hex {
    /// The lattice point at its centre.
    #[must_use]
    pub const fn centre(&self) -> (i64, i64) {
        (2 * self.q + self.r, 3 * self.r)
    }
}

/// A corner of one to three hexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corner {
    /// Its id.
    pub id: VertexId,
    /// Lattice x (half hex widths, growing rightwards).
    pub x: i64,
    /// Lattice y (half sides, growing downwards).
    pub y: i64,
}

/// A side between two corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Side {
    /// Its id.
    pub id: EdgeId,
    /// Lower-numbered end.
    pub a: VertexId,
    /// Higher-numbered end.
    pub b: VertexId,
}

/// What a harbor trades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HarborKind {
    /// Any resource at 3:1.
    Any,
    /// One resource at 2:1.
    Special(Resource),
}

/// A harbor on a coastal side; both its corners can use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Harbor {
    /// The coastal side it sits on.
    pub edge: EdgeId,
    /// What it trades.
    pub kind: HarborKind,
}

/// A whole island: geometry plus a shuffled layout.
#[derive(Debug, Clone)]
pub struct Island {
    /// Hexes, by id.
    pub hexes: Vec<Hex>,
    /// Corners, by id.
    pub corners: Vec<Corner>,
    /// Sides, by id.
    pub sides: Vec<Side>,
    /// Harbors.
    pub harbors: Vec<Harbor>,
}

/// The axial coordinates of every hex, in id order (row by row, top first).
#[must_use]
pub fn hex_coords() -> Vec<(i64, i64)> {
    let mut coords = Vec::new();
    for r in -RADIUS..=RADIUS {
        for q in -RADIUS..=RADIUS {
            if (q + r).abs() <= RADIUS {
                coords.push((q, r));
            }
        }
    }
    coords
}

/// Whether two axial hexes share a side.
#[must_use]
pub const fn hexes_adjacent(a: (i64, i64), b: (i64, i64)) -> bool {
    let dq = b.0 - a.0;
    let dr = b.1 - a.1;
    matches!((dq, dr), (1 | -1, 0) | (0, 1 | -1) | (1, -1) | (-1, 1))
}

struct Geometry {
    coords: Vec<(i64, i64)>,
    corner_of: Vec<[VertexId; 6]>,
    corners: Vec<Corner>,
    sides: Vec<Side>,
    /// Number of hexes each side borders (1 on the coast, 2 inland).
    side_hexes: BTreeMap<EdgeId, usize>,
}

fn geometry() -> Geometry {
    let coords = hex_coords();
    let mut points: BTreeSet<(i64, i64)> = BTreeSet::new();
    for &(q, r) in &coords {
        for (dx, dy) in CORNERS {
            // Ordered by (y, x): ids run in reading order.
            points.insert((3 * r + dy, 2 * q + r + dx));
        }
    }
    let index: BTreeMap<(i64, i64), VertexId> = points
        .iter()
        .enumerate()
        .map(|(i, &p)| (p, VertexId(i as i64)))
        .collect();
    let corners = points
        .iter()
        .enumerate()
        .map(|(i, &(y, x))| Corner {
            id: VertexId(i as i64),
            x,
            y,
        })
        .collect();

    let mut corner_of = Vec::with_capacity(coords.len());
    let mut pairs: BTreeMap<(VertexId, VertexId), usize> = BTreeMap::new();
    for &(q, r) in &coords {
        let ids = CORNERS.map(|(dx, dy)| index[&(3 * r + dy, 2 * q + r + dx)]);
        for i in 0..6 {
            let (u, v) = (ids[i], ids[(i + 1) % 6]);
            *pairs.entry((u.min(v), u.max(v))).or_default() += 1;
        }
        corner_of.push(ids);
    }
    let mut sides = Vec::with_capacity(pairs.len());
    let mut side_hexes = BTreeMap::new();
    for (i, (&(a, b), &n)) in pairs.iter().enumerate() {
        let id = EdgeId(i as i64);
        sides.push(Side { id, a, b });
        side_hexes.insert(id, n);
    }
    Geometry {
        coords,
        corner_of,
        corners,
        sides,
        side_hexes,
    }
}

/// The coastal sides chosen for harbors: nine sides spread evenly around the
/// coast (no two share a corner).
fn harbor_sides(geo: &Geometry) -> Vec<EdgeId> {
    let mut coast: Vec<(f64, EdgeId)> = geo
        .sides
        .iter()
        .filter(|s| geo.side_hexes[&s.id] == 1)
        .map(|s| {
            let a = geo.corners[s.a.0 as usize];
            let b = geo.corners[s.b.0 as usize];
            // Lattice units are not square: a half width is sqrt(3)/2 of a
            // side and a half side is 1/2, so scale before taking the angle.
            let mx = (a.x + b.x) as f64 * 3f64.sqrt() / 2.0;
            let my = (a.y + b.y) as f64 / 2.0;
            (my.atan2(mx), s.id)
        })
        .collect();
    coast.sort_by(|l, r| l.0.total_cmp(&r.0));
    let n = coast.len();
    (0..HARBORS).map(|i| coast[i * n / HARBORS].1).collect()
}

impl Island {
    /// Builds the island for `seed`. The same seed always gives the same island.
    #[must_use]
    pub fn generate(seed: u64) -> Self {
        let geo = geometry();
        let mut rng = Rng::new(seed ^ 0x15_1E5);

        let mut terrains: Vec<Terrain> = TERRAIN_MIX
            .iter()
            .flat_map(|&(t, n)| std::iter::repeat_n(t, n))
            .collect();
        rng.shuffle(&mut terrains);

        let producing: Vec<usize> = (0..terrains.len())
            .filter(|&i| terrains[i] != Terrain::Dunes)
            .collect();
        let mut tokens = TOKENS.to_vec();
        // Red numbers (6 and 8) never sit side by side. A shuffle satisfies
        // this often, so retry; the attempt bound only guards against a
        // pathological generator.
        for _ in 0..10_000 {
            rng.shuffle(&mut tokens);
            if !red_tokens_touch(&geo.coords, &producing, &tokens) {
                break;
            }
        }

        let mut token_of = vec![None; terrains.len()];
        for (slot, &hex) in producing.iter().enumerate() {
            token_of[hex] = Some(tokens[slot]);
        }

        let hexes = geo
            .coords
            .iter()
            .enumerate()
            .map(|(i, &(q, r))| Hex {
                id: TileId(i as i64),
                q,
                r,
                terrain: terrains[i],
                token: token_of[i],
                corners: geo.corner_of[i],
            })
            .collect();

        let mut kinds: Vec<HarborKind> = std::iter::repeat_n(HarborKind::Any, 4)
            .chain(Resource::ALL.into_iter().map(HarborKind::Special))
            .collect();
        rng.shuffle(&mut kinds);
        let harbors = harbor_sides(&geo)
            .into_iter()
            .zip(kinds)
            .map(|(edge, kind)| Harbor { edge, kind })
            .collect();

        Self {
            hexes,
            corners: geo.corners,
            sides: geo.sides,
            harbors,
        }
    }

    /// The hex holding the dunes (where the storm starts).
    #[must_use]
    pub fn dunes(&self) -> TileId {
        self.hexes
            .iter()
            .find(|h| h.terrain == Terrain::Dunes)
            .map_or(TileId(0), |h| h.id)
    }
}

fn red_tokens_touch(coords: &[(i64, i64)], producing: &[usize], tokens: &[u32]) -> bool {
    let red: Vec<(i64, i64)> = producing
        .iter()
        .zip(tokens)
        .filter(|&(_, &t)| t == 6 || t == 8)
        .map(|(&h, _)| coords[h])
        .collect();
    red.iter()
        .enumerate()
        .any(|(i, &a)| red[i + 1..].iter().any(|&b| hexes_adjacent(a, b)))
}

/// How many of the 36 dice outcomes roll `token` ("pips"): a quick measure of
/// how often a hex produces.
#[must_use]
pub const fn pips(token: u32) -> u32 {
    match token {
        2..=7 => token - 1,
        8..=12 => 13 - token,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_has_standard_size() {
        let island = Island::generate(1);
        assert_eq!(island.hexes.len(), 19);
        assert_eq!(island.corners.len(), 54);
        assert_eq!(island.sides.len(), 72);
        assert_eq!(island.harbors.len(), HARBORS);
    }

    #[test]
    fn generation_is_deterministic_per_seed() {
        let a = Island::generate(7);
        let b = Island::generate(7);
        let c = Island::generate(8);
        assert_eq!(a.hexes, b.hexes);
        assert_ne!(
            a.hexes.iter().map(|h| h.terrain).collect::<Vec<_>>(),
            c.hexes.iter().map(|h| h.terrain).collect::<Vec<_>>()
        );
    }

    #[test]
    fn exactly_one_dunes_without_token() {
        let island = Island::generate(3);
        let dunes: Vec<_> = island
            .hexes
            .iter()
            .filter(|h| h.terrain == Terrain::Dunes)
            .collect();
        assert_eq!(dunes.len(), 1);
        assert_eq!(dunes[0].token, None);
        assert!(
            island
                .hexes
                .iter()
                .filter(|h| h.terrain != Terrain::Dunes)
                .all(|h| h.token.is_some())
        );
    }

    #[test]
    fn red_numbers_never_touch() {
        for seed in 0..200 {
            let island = Island::generate(seed);
            let red: Vec<_> = island
                .hexes
                .iter()
                .filter(|h| matches!(h.token, Some(6 | 8)))
                .collect();
            for (i, a) in red.iter().enumerate() {
                for b in &red[i + 1..] {
                    assert!(!hexes_adjacent((a.q, a.r), (b.q, b.r)), "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn harbors_do_not_share_corners() {
        let island = Island::generate(11);
        let mut used = BTreeSet::new();
        for h in &island.harbors {
            let side = island.sides[h.edge.0 as usize];
            assert!(used.insert(side.a));
            assert!(used.insert(side.b));
        }
        let specials = island
            .harbors
            .iter()
            .filter(|h| matches!(h.kind, HarborKind::Special(_)))
            .count();
        assert_eq!(specials, 5);
    }

    #[test]
    fn adjacent_hexes_share_two_corners() {
        let island = Island::generate(0);
        for a in &island.hexes {
            for b in &island.hexes {
                let shared = a.corners.iter().filter(|c| b.corners.contains(c)).count();
                if a.id == b.id {
                    continue;
                }
                let expected = if hexes_adjacent((a.q, a.r), (b.q, b.r)) {
                    2
                } else {
                    0
                };
                assert_eq!(shared, expected);
            }
        }
    }

    #[test]
    fn pip_counts() {
        assert_eq!(pips(2), 1);
        assert_eq!(pips(6), 5);
        assert_eq!(pips(8), 5);
        assert_eq!(pips(12), 1);
        assert_eq!(pips(7), 6);
        assert_eq!(pips(0), 0);
        let total: u32 = TOKENS.iter().map(|&t| pips(t)).sum();
        assert_eq!(total, 58);
    }
}
