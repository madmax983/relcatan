//! The game's vocabulary: identifiers, resources, terrains, pieces and costs.
//!
//! Every identifier is a newtype over the `Int` it is stored as in a relvar,
//! so a [`VertexId`] can never be passed where an [`EdgeId`] is expected.

use core::fmt;
use core::ops::{Index, IndexMut};

macro_rules! id_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub i64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_newtype!(
    /// A seat at the table. Seats are numbered from 0 in turn order.
    PlayerId
);
id_newtype!(
    /// A land hex of the island.
    TileId
);
id_newtype!(
    /// A corner where up to three hexes meet; outposts and citadels stand on vertices.
    VertexId
);
id_newtype!(
    /// A side of a hex between two vertices; causeways run along edges.
    EdgeId
);
id_newtype!(
    /// One card of the charter deck.
    CardId
);

/// The five goods the island produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resource {
    /// Cut in forests.
    Timber,
    /// Dug from clay pits.
    Clay,
    /// Panned from saltmarshes.
    Salt,
    /// Harvested from fields.
    Grain,
    /// Mined from copper hills.
    Copper,
}

impl Resource {
    /// Every resource, in canonical order (the order of [`Bundle`]'s slots).
    pub const ALL: [Self; 5] = [
        Self::Timber,
        Self::Clay,
        Self::Salt,
        Self::Grain,
        Self::Copper,
    ];

    /// The name stored in relvars and typed at the prompt.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Timber => "timber",
            Self::Clay => "clay",
            Self::Salt => "salt",
            Self::Grain => "grain",
            Self::Copper => "copper",
        }
    }

    /// Parses a stored or typed name (case-insensitive; a unique prefix is enough).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        let mut found = Self::ALL
            .into_iter()
            .filter(|r| r.name().starts_with(&lower));
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// The slot of this resource in a [`Bundle`].
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a hex is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Terrain {
    /// Produces timber.
    Forest,
    /// Produces clay.
    ClayPit,
    /// Produces salt.
    Saltmarsh,
    /// Produces grain.
    Fields,
    /// Produces copper.
    CopperHills,
    /// Produces nothing; the storm starts here.
    Dunes,
}

impl Terrain {
    /// Every terrain.
    pub const ALL: [Self; 6] = [
        Self::Forest,
        Self::ClayPit,
        Self::Saltmarsh,
        Self::Fields,
        Self::CopperHills,
        Self::Dunes,
    ];

    /// The name stored in the `TILE` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Forest => "forest",
            Self::ClayPit => "clay pit",
            Self::Saltmarsh => "saltmarsh",
            Self::Fields => "fields",
            Self::CopperHills => "copper hills",
            Self::Dunes => "dunes",
        }
    }

    /// Parses a stored name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == text)
    }

    /// The resource this terrain yields, if any. (Only the producing
    /// terrains appear in the `TERRAIN_YIELD` relvar: there is no NULL for
    /// the dunes, they are simply absent.)
    #[must_use]
    pub const fn resource(self) -> Option<Resource> {
        match self {
            Self::Forest => Some(Resource::Timber),
            Self::ClayPit => Some(Resource::Clay),
            Self::Saltmarsh => Some(Resource::Salt),
            Self::Fields => Some(Resource::Grain),
            Self::CopperHills => Some(Resource::Copper),
            Self::Dunes => None,
        }
    }
}

impl fmt::Display for Terrain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A building standing on a vertex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuildingKind {
    /// Worth 1 point; collects 1 of each adjacent hex's resource.
    Outpost,
    /// An upgraded outpost: worth 2 points; collects 2.
    Citadel,
}

impl BuildingKind {
    /// The name stored in the `BUILDING` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Outpost => "outpost",
            Self::Citadel => "citadel",
        }
    }

    /// Parses a stored name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "outpost" => Some(Self::Outpost),
            "citadel" => Some(Self::Citadel),
            _ => None,
        }
    }

    /// Victory points the building is worth.
    #[must_use]
    pub const fn points(self) -> u32 {
        match self {
            Self::Outpost => 1,
            Self::Citadel => 2,
        }
    }

    /// Resources it collects from each adjacent producing hex.
    #[must_use]
    pub const fn yield_per_tile(self) -> u32 {
        self.points()
    }
}

impl fmt::Display for BuildingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The kinds of charter card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CharterKind {
    /// Move the storm and raid a neighbour; three played earn the Wardens' Banner.
    Warden,
    /// Build two causeways for free.
    Surveyor,
    /// Take any two resources from the bank.
    Bounty,
    /// Name a resource: every other player hands you all of theirs.
    Decree,
    /// A hidden victory point; never played.
    Monument,
}

impl CharterKind {
    /// Every kind.
    pub const ALL: [Self; 5] = [
        Self::Warden,
        Self::Surveyor,
        Self::Bounty,
        Self::Decree,
        Self::Monument,
    ];

    /// How many of each kind the deck holds.
    #[must_use]
    pub const fn copies(self) -> u32 {
        match self {
            Self::Warden => 14,
            Self::Monument => 5,
            Self::Surveyor | Self::Bounty | Self::Decree => 2,
        }
    }

    /// The name stored in the `CHARTER` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Warden => "warden",
            Self::Surveyor => "surveyor",
            Self::Bounty => "bounty",
            Self::Decree => "decree",
            Self::Monument => "monument",
        }
    }

    /// Parses a stored name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == text)
    }
}

impl fmt::Display for CharterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The two end-of-game bonuses, each worth 2 points to its single holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Award {
    /// Longest unbroken causeway of at least 5 segments.
    GrandCauseway,
    /// Most wardens played, at least 3.
    WardensBanner,
}

impl Award {
    /// Both awards.
    pub const ALL: [Self; 2] = [Self::GrandCauseway, Self::WardensBanner];

    /// The name stored in the `AWARD` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::GrandCauseway => "grand causeway",
            Self::WardensBanner => "wardens' banner",
        }
    }

    /// Parses a stored name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == text)
    }
}

impl fmt::Display for Award {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A count of each resource: a hand, a cost, a trade offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Bundle(pub [u32; 5]);

impl Bundle {
    /// No resources.
    pub const EMPTY: Self = Self([0; 5]);

    /// A bundle of `n` of one resource.
    #[must_use]
    pub const fn of(resource: Resource, n: u32) -> Self {
        let mut slots = [0; 5];
        slots[resource.index()] = n;
        Self(slots)
    }

    /// Builds a bundle from `(resource, count)` pairs; repeated resources add up.
    #[must_use]
    pub fn from_pairs(pairs: &[(Resource, u32)]) -> Self {
        let mut bundle = Self::EMPTY;
        for &(resource, n) in pairs {
            bundle[resource] += n;
        }
        bundle
    }

    /// Total number of cards.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.0.iter().sum()
    }

    /// Whether every slot is at least `other`'s.
    #[must_use]
    pub fn covers(&self, other: &Self) -> bool {
        self.0.iter().zip(other.0.iter()).all(|(a, b)| a >= b)
    }

    /// `self - other`, or `None` if some slot would go negative.
    #[must_use]
    pub fn checked_sub(&self, other: &Self) -> Option<Self> {
        let mut out = [0; 5];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.0[i].checked_sub(other.0[i])?;
        }
        Some(Self(out))
    }

    /// `self + other`, or `None` on overflow.
    #[must_use]
    pub fn checked_add(&self, other: &Self) -> Option<Self> {
        let mut out = [0; 5];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.0[i].checked_add(other.0[i])?;
        }
        Some(Self(out))
    }

    /// The resources with a non-zero count, with their counts.
    pub fn iter(&self) -> impl Iterator<Item = (Resource, u32)> + '_ {
        Resource::ALL
            .into_iter()
            .map(|r| (r, self[r]))
            .filter(|&(_, n)| n > 0)
    }

    /// Whether the bundle holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

impl Index<Resource> for Bundle {
    type Output = u32;
    fn index(&self, resource: Resource) -> &u32 {
        &self.0[resource.index()]
    }
}

impl IndexMut<Resource> for Bundle {
    fn index_mut(&mut self, resource: Resource) -> &mut u32 {
        &mut self.0[resource.index()]
    }
}

impl fmt::Display for Bundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("nothing");
        }
        let parts: Vec<String> = self.iter().map(|(r, n)| format!("{n} {r}")).collect();
        f.write_str(&parts.join(", "))
    }
}

/// What things cost.
pub mod cost {
    use super::{Bundle, Resource};

    /// A causeway: timber and clay.
    pub const CAUSEWAY: Bundle = Bundle([1, 1, 0, 0, 0]);
    /// An outpost: timber, clay, salt and grain.
    pub const OUTPOST: Bundle = Bundle([1, 1, 1, 1, 0]);
    /// Upgrading an outpost to a citadel: two grain and three copper.
    pub const CITADEL: Bundle = Bundle([0, 0, 0, 2, 3]);
    /// A charter card: salt, grain and copper.
    pub const CHARTER: Bundle = Bundle([0, 0, 1, 1, 1]);

    /// Cards of each resource in the bank at the start.
    pub const BANK_PER_RESOURCE: u32 = 19;

    /// Pieces each player owns.
    pub const OUTPOSTS_PER_PLAYER: u32 = 5;
    /// Pieces each player owns.
    pub const CITADELS_PER_PLAYER: u32 = 4;
    /// Pieces each player owns.
    pub const CAUSEWAYS_PER_PLAYER: u32 = 15;

    /// Points needed to win.
    pub const POINTS_TO_WIN: u32 = 10;

    /// Shortest causeway that can earn the Grand Causeway.
    pub const GRAND_CAUSEWAY_MIN: u32 = 5;
    /// Fewest wardens that can earn the Wardens' Banner.
    pub const WARDENS_BANNER_MIN: u32 = 3;

    /// Trade offers each player may make on one turn (keeps games finite).
    pub const OFFERS_PER_TURN: u32 = 3;

    // The slot order of the cost bundles above is `Resource::ALL`'s.
    const _: () = assert!(Resource::Timber.index() == 0 && Resource::Copper.index() == 4);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_parse_accepts_unique_prefixes() {
        assert_eq!(Resource::parse("tim"), Some(Resource::Timber));
        assert_eq!(Resource::parse("COPPER"), Some(Resource::Copper));
        assert_eq!(Resource::parse("g"), Some(Resource::Grain));
        assert_eq!(Resource::parse(""), None);
        assert_eq!(Resource::parse("pebble"), None);
    }

    #[test]
    fn names_round_trip() {
        for r in Resource::ALL {
            assert_eq!(Resource::parse(r.name()), Some(r));
        }
        for t in Terrain::ALL {
            assert_eq!(Terrain::parse(t.name()), Some(t));
        }
        for k in CharterKind::ALL {
            assert_eq!(CharterKind::parse(k.name()), Some(k));
        }
        for a in Award::ALL {
            assert_eq!(Award::parse(a.name()), Some(a));
        }
        for b in [BuildingKind::Outpost, BuildingKind::Citadel] {
            assert_eq!(BuildingKind::parse(b.name()), Some(b));
        }
    }

    #[test]
    fn bundle_arithmetic() {
        let hand = Bundle::from_pairs(&[(Resource::Timber, 2), (Resource::Clay, 1)]);
        assert!(hand.covers(&cost::CAUSEWAY));
        assert!(!hand.covers(&cost::OUTPOST));
        assert_eq!(
            hand.checked_sub(&cost::CAUSEWAY),
            Some(Bundle::of(Resource::Timber, 1))
        );
        assert_eq!(hand.checked_sub(&cost::OUTPOST), None);
        assert_eq!(hand.total(), 3);
        assert_eq!(hand.to_string(), "2 timber, 1 clay");
        assert_eq!(Bundle::EMPTY.to_string(), "nothing");
    }

    #[test]
    fn deck_has_25_cards() {
        let total: u32 = CharterKind::ALL.iter().map(|k| k.copies()).sum();
        assert_eq!(total, 25);
    }

    #[test]
    fn dunes_produce_nothing() {
        assert_eq!(Terrain::Dunes.resource(), None);
        assert_eq!(Terrain::Forest.resource(), Some(Resource::Timber));
    }
}
