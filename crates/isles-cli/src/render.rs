//! Text rendering: the island map, hands, scores, events and relations.
//!
//! Everything here is a pure function from data to a `String`, so it can be
//! unit tested. [`BoardView::read`] is the one place that reads the game; it
//! takes a snapshot of the relvars the map needs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use isles::rel::{get_int, get_text};
use isles::schema::names as n;
use isles::{
    Award, BuildingKind, Bundle, CharterKind, EdgeId, Game, Knowledge, PlayerId, PlayerInfo,
    Resource, Score, SeatKind, Terrain, TileId, VertexId, cost,
};
use relvar::{Relation, ScalarValue, StorageEngine};

// ---- colours ---------------------------------------------------------------

/// ANSI SGR parameters.
pub mod sgr {
    /// Bold.
    pub const BOLD: &str = "1";
    /// Dim.
    pub const DIM: &str = "2";
    /// Bold red, for the high-yield tokens 6 and 8.
    pub const HOT: &str = "1;31";
    /// Highlighted ids of legal spots.
    pub const SPOT: &str = "1;30;103";
    /// The storm.
    pub const STORM: &str = "1;97;44";
    /// Errors.
    pub const ERROR: &str = "1;31";
    /// Headings.
    pub const HEAD: &str = "1;4";
    /// Harbors.
    pub const HARBOR: &str = "1;36";
}

/// Whether output is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// Emit ANSI escape codes.
    pub color: bool,
}

impl Style {
    /// Plain text.
    pub const PLAIN: Self = Self { color: false };
    /// Coloured text.
    pub const COLOR: Self = Self { color: true };

    /// `text` wrapped in the SGR `code` (unchanged when colour is off).
    #[must_use]
    pub fn paint(self, text: &str, code: &str) -> String {
        if self.color && !code.is_empty() && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

/// The colour of a terrain.
#[must_use]
pub const fn terrain_color(t: Terrain) -> &'static str {
    match t {
        Terrain::Forest => "32",
        Terrain::ClayPit => "33",
        Terrain::Saltmarsh => "96",
        Terrain::Fields => "93",
        Terrain::CopperHills => "35",
        Terrain::Dunes => "2;37",
    }
}

/// The colour of a resource (that of the terrain producing it).
#[must_use]
pub const fn resource_color(r: Resource) -> &'static str {
    match r {
        Resource::Timber => terrain_color(Terrain::Forest),
        Resource::Clay => terrain_color(Terrain::ClayPit),
        Resource::Salt => terrain_color(Terrain::Saltmarsh),
        Resource::Grain => terrain_color(Terrain::Fields),
        Resource::Copper => terrain_color(Terrain::CopperHills),
    }
}

/// A short label for a terrain, at most 7 characters (the width of a hex).
#[must_use]
pub const fn terrain_label(t: Terrain) -> &'static str {
    match t {
        Terrain::Forest => "forest",
        Terrain::ClayPit => "claypit",
        Terrain::Saltmarsh => "marsh",
        Terrain::Fields => "fields",
        Terrain::CopperHills => "hills",
        Terrain::Dunes => "dunes",
    }
}

const PLAYER_COLORS: [&str; 4] = ["1;91", "1;94", "1;38;5;208", "1;97"];

/// How each player is drawn: a colour and a one-letter marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cast {
    players: Vec<(PlayerInfo, char, &'static str)>,
}

impl Cast {
    /// Assigns colours by seat and one-letter markers: a player's initial
    /// when no one else shares it; otherwise, in seat order, the first
    /// letter of their name not yet taken, or failing that the first free
    /// letter of the alphabet. Markers are always letters, never digits,
    /// so they cannot be mistaken for corner or side ids.
    #[must_use]
    pub fn new(players: &[PlayerInfo]) -> Self {
        let letters = |p: &PlayerInfo| -> Vec<char> {
            p.name
                .chars()
                .filter(char::is_ascii_alphabetic)
                .map(|c| c.to_ascii_uppercase())
                .collect()
        };
        let initial = |p: &PlayerInfo| p.name.chars().next().map(|c| c.to_ascii_uppercase());
        let mut taken: BTreeSet<char> = BTreeSet::new();
        let mut markers: Vec<Option<char>> = players
            .iter()
            .map(|p| {
                let c = initial(p).filter(char::is_ascii_alphabetic)?;
                let sharing = players.iter().filter(|q| initial(q) == Some(c)).count();
                let shared = sharing > 1;
                (!shared).then(|| {
                    taken.insert(c);
                    c
                })
            })
            .collect();
        for (p, marker) in players.iter().zip(&mut markers) {
            if marker.is_none() {
                let pick = letters(p)
                    .into_iter()
                    .chain('A'..='Z')
                    .find(|c| !taken.contains(c))
                    .unwrap_or('?');
                taken.insert(pick);
                *marker = Some(pick);
            }
        }
        let players = players
            .iter()
            .zip(markers)
            .enumerate()
            .map(|(i, (p, m))| {
                (
                    p.clone(),
                    m.unwrap_or('?'),
                    PLAYER_COLORS[i % PLAYER_COLORS.len()],
                )
            })
            .collect();
        Self { players }
    }

    /// Every player, in seat order.
    pub fn players(&self) -> impl Iterator<Item = &PlayerInfo> {
        self.players.iter().map(|(p, _, _)| p)
    }

    fn entry(&self, p: PlayerId) -> Option<&(PlayerInfo, char, &'static str)> {
        self.players.iter().find(|(info, _, _)| info.id == p)
    }

    /// The player's name (or "player N" if unknown).
    #[must_use]
    pub fn name(&self, p: PlayerId) -> String {
        self.entry(p)
            .map_or_else(|| format!("player {p}"), |(i, _, _)| i.name.clone())
    }

    /// The player's colour.
    #[must_use]
    pub fn color(&self, p: PlayerId) -> &'static str {
        self.entry(p).map_or(sgr::BOLD, |(_, _, c)| c)
    }

    /// The player's one-letter marker.
    #[must_use]
    pub fn marker(&self, p: PlayerId) -> char {
        self.entry(p).map_or('?', |(_, m, _)| *m)
    }

    /// The player's name in their colour.
    #[must_use]
    pub fn painted(&self, p: PlayerId, style: Style) -> String {
        style.paint(&self.name(p), self.color(p))
    }

    /// Finds a player by name (case-insensitive; a unique prefix is
    /// enough). Players are never found by number: seat ids are internal,
    /// and a number typed at the prompt is a count or a corner.
    #[must_use]
    pub fn find(&self, text: &str) -> Option<PlayerId> {
        let text = text.trim();
        if let Some((i, _, _)) = self
            .players
            .iter()
            .find(|(i, _, _)| i.name.eq_ignore_ascii_case(text))
        {
            return Some(i.id);
        }
        let lower = text.to_ascii_lowercase();
        let mut matches = self.players.iter().filter(|(i, _, _)| {
            !lower.is_empty() && i.name.to_ascii_lowercase().starts_with(&lower)
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first.0.id)
    }

    /// How many seats are human.
    #[must_use]
    pub fn humans(&self) -> usize {
        self.players().filter(|p| p.kind == SeatKind::Human).count()
    }

    /// Replaces every "player N" in `text` with that player's (coloured)
    /// name. A player called "You" is put in the second person: "you"
    /// inside a sentence, "your" for "'s", and the verb that follows agrees
    /// ("You collect", "you now hold").
    #[must_use]
    pub fn name_players(&self, text: &str, style: Style) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find("player ") {
            out.push_str(&rest[..at]);
            let after = &rest[at + "player ".len()..];
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            match after[..digits].parse::<i64>() {
                Ok(id) if self.entry(PlayerId(id)).is_some() => {
                    let p = PlayerId(id);
                    rest = &after[digits..];
                    if self.name(p) == "You" {
                        let (word, verb, tail) = second_person(rest, sentence_starts(&out));
                        out.push_str(&style.paint(&word, self.color(p)));
                        out.push_str(verb);
                        rest = tail;
                    } else {
                        out.push_str(&self.painted(p, style));
                    }
                }
                _ => {
                    out.push_str("player ");
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// The first player an event text mentions.
    #[must_use]
    pub fn first_mentioned(&self, text: &str) -> Option<PlayerId> {
        let at = text.find("player ")?;
        let after = &text[at + "player ".len()..];
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().map(PlayerId)
    }
}

/// Whether text appended to `before` starts a sentence.
fn sentence_starts(before: &str) -> bool {
    let before = before.trim_end();
    before.is_empty() || before.ends_with(['.', '!', '?'])
}

/// "You"/"you" or "Your"/"your" for a player called "You", with the verb
/// after it made to agree: returns the pronoun, the verb (or nothing) and
/// the rest of `rest`.
fn second_person(rest: &str, capital: bool) -> (String, &'static str, &str) {
    const VERBS: [(&str, &str); 11] = [
        (" starts", " start"),
        (" offers", " offer"),
        (" accepts", " accept"),
        (" declines", " decline"),
        (" collects", " collect"),
        (" discards", " discard"),
        (" wins", " win"),
        (" now holds", " now hold"),
        (" holds", " hold"),
        (" has", " have"),
        (" is", " are"),
    ];
    let pronoun = |lower: &str| {
        if capital {
            let mut c = lower.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_ascii_uppercase().to_string() + c.as_str()
            })
        } else {
            lower.to_string()
        }
    };
    if let Some(tail) = rest.strip_prefix("'s") {
        return (pronoun("your"), "", tail);
    }

    for (third, second) in VERBS {
        if let Some(tail) = rest.strip_prefix(third)
            && !tail.starts_with(|c: char| c.is_ascii_alphabetic())
        {
            return (pronoun("you"), second, tail);
        }
    }
    (pronoun("you"), "", rest)
}

/// A coloured bundle, e.g. "2 clay, 1 salt".
#[must_use]
pub fn bundle(b: &Bundle, style: Style) -> String {
    if b.is_empty() {
        return "nothing".to_string();
    }
    b.iter()
        .map(|(r, k)| style.paint(&format!("{k} {r}"), resource_color(r)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the table knows of one hand, e.g. "2-3 timber, 1 clay, 0-1 salt".
///
/// Lists each resource the hand may hold with its bounds (a single number
/// when the table knows it exactly), or "no cards" when it surely holds none.
#[must_use]
pub fn knowledge(k: &Knowledge, style: Style) -> String {
    let parts: Vec<String> = Resource::ALL
        .into_iter()
        .filter(|&r| k.high[r] > 0)
        .map(|r| {
            let (low, high) = k.bounds(r);
            let range = if low == high {
                format!("{low} {r}")
            } else {
                format!("{low}-{high} {r}")
            };
            style.paint(&range, resource_color(r))
        })
        .collect();
    if parts.is_empty() {
        "no cards".to_string()
    } else {
        parts.join(", ")
    }
}

/// One line describing an event, with player names and a coloured bullet.
#[must_use]
pub fn event_line(text: &str, cast: &Cast, style: Style) -> String {
    let bullet = cast
        .first_mentioned(text)
        .map_or_else(|| "•".to_string(), |p| style.paint("●", cast.color(p)));
    format!("  {bullet} {}", cast.name_players(text, style))
}

// ---- the board -------------------------------------------------------------

/// One hex, as the map needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexView {
    /// Its id.
    pub id: TileId,
    /// Its terrain.
    pub terrain: Terrain,
    /// Its number token (none on the dunes).
    pub token: Option<u32>,
    /// Its six corners.
    pub corners: Vec<VertexId>,
}

/// A harbor: two coastal corners and the resource it takes 2:1 (any 3:1 if none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarborView {
    /// The side it lies on.
    pub side: EdgeId,
    /// The 2:1 resource, or `None` for a 3:1 harbor.
    pub resource: Option<Resource>,
}

/// A snapshot of everything the map shows, read from the relvars.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoardView {
    /// The hexes.
    pub hexes: Vec<HexView>,
    /// Corner lattice coordinates `(x, y)` from the `VERTEX` relvar.
    pub corners: BTreeMap<VertexId, (i64, i64)>,
    /// Each side's two corners.
    pub sides: BTreeMap<EdgeId, (VertexId, VertexId)>,
    /// Buildings by corner.
    pub buildings: BTreeMap<VertexId, (PlayerId, BuildingKind)>,
    /// Causeways by side.
    pub causeways: BTreeMap<EdgeId, PlayerId>,
    /// Where the storm is.
    pub storm: Option<TileId>,
    /// The harbors.
    pub harbors: Vec<HarborView>,
}

fn resource_of(name: &str) -> isles::Result<Resource> {
    Resource::ALL
        .into_iter()
        .find(|r| r.name() == name)
        .ok_or_else(|| isles::GameError::Corrupt(format!("unknown resource {name}")))
}

impl BoardView {
    /// Reads the map's relvars.
    ///
    /// # Errors
    ///
    /// A database error, or [`isles::GameError::Corrupt`] for malformed tuples.
    pub fn read<E: StorageEngine>(game: &Game<E>) -> isles::Result<Self> {
        let db = game.database();
        let q = |name: &str| -> isles::Result<Relation> { Ok(db.query(name)?) };
        let mut view = Self::default();
        for t in q(n::VERTEX)?.tuples() {
            view.corners.insert(
                VertexId(get_int(t, "vertex_id")?),
                (get_int(t, "x")?, get_int(t, "y")?),
            );
        }
        for t in q(n::EDGE)?.tuples() {
            view.sides.insert(
                EdgeId(get_int(t, "edge_id")?),
                (VertexId(get_int(t, "a")?), VertexId(get_int(t, "b")?)),
            );
        }
        let mut tokens = BTreeMap::new();
        for t in q(n::TILE_TOKEN)?.tuples() {
            tokens.insert(get_int(t, "tile_id")?, get_int(t, "token")?);
        }
        let mut corners_of: BTreeMap<i64, Vec<VertexId>> = BTreeMap::new();
        for t in q(n::TILE_VERTEX)?.tuples() {
            corners_of
                .entry(get_int(t, "tile_id")?)
                .or_default()
                .push(VertexId(get_int(t, "vertex_id")?));
        }
        for t in q(n::TILE)?.tuples() {
            let id = get_int(t, "tile_id")?;
            let name = get_text(t, "terrain")?;
            let terrain = Terrain::parse(name)
                .ok_or_else(|| isles::GameError::Corrupt(format!("unknown terrain {name}")))?;
            let mut corners = corners_of.remove(&id).unwrap_or_default();
            corners.sort_unstable();
            view.hexes.push(HexView {
                id: TileId(id),
                terrain,
                token: tokens.get(&id).and_then(|&tok| u32::try_from(tok).ok()),
                corners,
            });
        }
        view.hexes.sort_by_key(|h| h.id);
        for t in q(n::BUILDING)?.tuples() {
            let kind = get_text(t, "kind")?;
            let kind = BuildingKind::parse(kind)
                .ok_or_else(|| isles::GameError::Corrupt(format!("unknown building {kind}")))?;
            view.buildings.insert(
                VertexId(get_int(t, "vertex_id")?),
                (PlayerId(get_int(t, "player_id")?), kind),
            );
        }
        for t in q(n::CAUSEWAY)?.tuples() {
            view.causeways.insert(
                EdgeId(get_int(t, "edge_id")?),
                PlayerId(get_int(t, "player_id")?),
            );
        }
        view.storm = q(n::STORM)?
            .tuples()
            .next()
            .map(|t| get_int(t, "tile_id").map(TileId))
            .transpose()?;
        // A harbor's two corners are the ends of one coastal side.
        let mut harbor_corner: BTreeMap<VertexId, Option<Resource>> = BTreeMap::new();
        for t in q(n::HARBOR_ANY)?.tuples() {
            harbor_corner.insert(VertexId(get_int(t, "vertex_id")?), None);
        }
        for t in q(n::HARBOR_SPECIAL)?.tuples() {
            harbor_corner.insert(
                VertexId(get_int(t, "vertex_id")?),
                Some(resource_of(get_text(t, "resource")?)?),
            );
        }
        for (&side, &(a, b)) in &view.sides {
            if let (Some(ra), Some(rb)) = (harbor_corner.get(&a), harbor_corner.get(&b))
                && ra == rb
            {
                view.harbors.push(HarborView {
                    side,
                    resource: *ra,
                });
            }
        }
        Ok(view)
    }
}

/// Which ids the map prints.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoardIds {
    /// Print every corner id.
    pub all_corners: bool,
    /// Print every free side's id (number tokens are left out to avoid confusion).
    pub all_sides: bool,
    /// Corners to highlight with their id (legal spots).
    pub corners: BTreeSet<VertexId>,
    /// Sides to highlight with their id (legal spots).
    pub sides: BTreeSet<EdgeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    ch: char,
    style: &'static str,
}

const BLANK: Cell = Cell { ch: ' ', style: "" };

struct Canvas {
    cells: Vec<Vec<Cell>>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            cells: vec![vec![BLANK; width]; height],
        }
    }

    fn put(&mut self, row: i64, col: i64, ch: char, style: &'static str) {
        let (Ok(r), Ok(c)) = (usize::try_from(row), usize::try_from(col)) else {
            return;
        };
        if let Some(cell) = self.cells.get_mut(r).and_then(|line| line.get_mut(c)) {
            *cell = Cell { ch, style };
        }
    }

    /// Whether the cell is on the canvas and empty.
    fn is_blank(&self, row: i64, col: i64) -> bool {
        let (Ok(r), Ok(c)) = (usize::try_from(row), usize::try_from(col)) else {
            return false;
        };
        self.cells
            .get(r)
            .and_then(|line| line.get(c))
            .is_some_and(|cell| cell.ch == ' ')
    }

    /// Whether columns `from..=to` of `row` are all on the canvas and empty,
    /// except column `but`.
    fn is_clear(&self, row: i64, from: i64, to: i64, but: Option<i64>) -> bool {
        (from..=to).all(|c| Some(c) == but || self.is_blank(row, c))
    }

    fn text(&mut self, row: i64, col: i64, text: &str, style: &'static str) {
        for (i, ch) in text.chars().enumerate() {
            self.put(row, col + i as i64, ch, style);
        }
    }

    /// `text` centred on column `col`.
    fn centred(&mut self, row: i64, col: i64, text: &str, style: &'static str) {
        let len = text.chars().count() as i64;
        self.text(row, col - (len - 1) / 2, text, style);
    }

    fn lines(&self, style: Style) -> Vec<String> {
        self.cells
            .iter()
            .map(|line| {
                let mut out = String::new();
                let mut run = String::new();
                let mut run_style = "";
                for cell in line {
                    if cell.style != run_style {
                        out.push_str(&style.paint(&run, run_style));
                        run.clear();
                        run_style = cell.style;
                    }
                    run.push(cell.ch);
                }
                out.push_str(&style.paint(&run, run_style));
                out
            })
            .collect()
    }
}

/// Columns per lattice unit across, rows per lattice unit down.
const SX: i64 = 4;
const SY: i64 = 2;
const MARGIN_X: i64 = 6;
const MARGIN_Y: i64 = 1;

/// The width of the drawn map in columns (without the side panel).
pub const MAP_WIDTH: usize = 53;

/// Maps lattice coordinates to canvas rows and columns.
struct Frame<'a> {
    view: &'a BoardView,
    xmin: i64,
    ymin: i64,
}

impl Frame<'_> {
    const fn col(&self, x: i64) -> i64 {
        (x - self.xmin) * SX + MARGIN_X
    }

    const fn row(&self, y: i64) -> i64 {
        (y - self.ymin) * SY + MARGIN_Y
    }

    /// A corner's canvas position.
    fn at(&self, v: VertexId) -> Option<(i64, i64)> {
        self.view
            .corners
            .get(&v)
            .map(|&(x, y)| (self.row(y), self.col(x)))
    }

    /// A hex's centre on the canvas: the mean of its corners.
    fn centre(&self, hex: &HexView) -> Option<(i64, i64)> {
        let pts: Vec<(i64, i64)> = hex.corners.iter().filter_map(|v| self.at(*v)).collect();
        let k = i64::try_from(pts.len()).ok().filter(|k| *k > 0)?;
        Some((
            pts.iter().map(|p| p.0).sum::<i64>() / k,
            pts.iter().map(|p| p.1).sum::<i64>() / k,
        ))
    }

    /// A side's two ends on the canvas.
    fn ends(&self, side: EdgeId) -> Option<((i64, i64), (i64, i64))> {
        let &(a, b) = self.view.sides.get(&side)?;
        Some((self.at(a)?, self.at(b)?))
    }
}

/// Draws the island: hexes with id, terrain, token and pips; the storm;
/// buildings, causeways and harbors.
///
/// Outposts are drawn `(A)` and citadels `[A]`, causeways with the owner's
/// lower-case marker, all in the owner's colour; the ids `ids` asks for are
/// printed on their corners and sides. Returns the map lines, each exactly
/// [`MAP_WIDTH`] columns wide before colouring.
#[must_use]
pub fn map(view: &BoardView, cast: &Cast, ids: &BoardIds, style: Style) -> Vec<String> {
    let xs = view.corners.values().map(|c| c.0);
    let ys = view.corners.values().map(|c| c.1);
    let (xmin, xmax) = (xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0));
    let (ymin, ymax) = (ys.clone().min().unwrap_or(0), ys.max().unwrap_or(0));
    let width = usize::try_from((xmax - xmin) * SX + 2 * MARGIN_X + 1)
        .unwrap_or(0)
        .max(MAP_WIDTH);
    let height = usize::try_from((ymax - ymin) * SY + 2 * MARGIN_Y + 1).unwrap_or(0);
    let mut canvas = Canvas::new(width, height);
    let frame = Frame { view, xmin, ymin };
    // Sides first: everything else is drawn over them.
    draw_sides(&mut canvas, &frame, cast, ids);
    draw_hexes(&mut canvas, &frame, ids);
    draw_corners(&mut canvas, &frame, cast, ids);
    draw_harbors(&mut canvas, &frame, ids);
    canvas.lines(style)
}

fn draw_sides(canvas: &mut Canvas, frame: &Frame<'_>, cast: &Cast, ids: &BoardIds) {
    let view = frame.view;
    for &side in view.sides.keys() {
        let Some(((ra, ca), (rb, cb))) = frame.ends(side) else {
            continue;
        };
        let owner = view.causeways.get(&side).copied();
        let (paint, mark) = owner.map_or(("2", None), |p| {
            (cast.color(p), Some(cast.marker(p).to_ascii_lowercase()))
        });
        let label = if ids.sides.contains(&side) {
            Some((side.to_string(), sgr::SPOT))
        } else if ids.all_sides && owner.is_none() {
            Some((side.to_string(), sgr::DIM))
        } else {
            None
        };
        let (mid_r, mid_c) = (i64::midpoint(ra, rb), i64::midpoint(ca, cb));
        if ca == cb {
            for r in ra.min(rb) + 1..ra.max(rb) {
                canvas.put(r, ca, if mark.is_some() { '║' } else { '|' }, paint);
            }
            if let Some(m) = mark {
                canvas.put(mid_r, ca, m, paint);
            }
        } else {
            let down_right = (cb - ca) * (rb - ra) > 0;
            let ch = mark.unwrap_or(if down_right { '\\' } else { '/' });
            canvas.put(mid_r, mid_c, ch, paint);
        }
        if let Some((text, s)) = label {
            canvas.text(mid_r, mid_c, &text, s);
        }
    }
}

fn draw_hexes(canvas: &mut Canvas, frame: &Frame<'_>, ids: &BoardIds) {
    for hex in &frame.view.hexes {
        let Some((r, c)) = frame.centre(hex) else {
            continue;
        };
        canvas.centred(r - 2, c, &format!("#{}", hex.id), sgr::BOLD);
        canvas.centred(
            r - 1,
            c,
            terrain_label(hex.terrain),
            terrain_color(hex.terrain),
        );
        // With every side id shown, tokens would read like ids: leave them out.
        if let Some(tok) = hex.token.filter(|_| !ids.all_sides) {
            let hot = tok == 6 || tok == 8;
            let paint = if hot { sgr::HOT } else { sgr::BOLD };
            canvas.centred(r, c, &tok.to_string(), paint);
            let pips = "•".repeat(isles::board::pips(tok) as usize);
            canvas.centred(r + 1, c, &pips, if hot { sgr::HOT } else { "" });
        }
        // The storm takes the pips' row, inside the hex, clear of the
        // corner ids below.
        if frame.view.storm == Some(hex.id) {
            canvas.centred(r + 1, c, "STORM", sgr::STORM);
        }
    }
}

fn draw_corners(canvas: &mut Canvas, frame: &Frame<'_>, cast: &Cast, ids: &BoardIds) {
    let view = frame.view;
    for &v in view.corners.keys() {
        let Some((r, c)) = frame.at(v) else {
            continue;
        };
        if let Some(&(p, kind)) = view.buildings.get(&v) {
            let m = cast.marker(p);
            let glyph = match kind {
                BuildingKind::Outpost => format!("({m})"),
                BuildingKind::Citadel => format!("[{m}]"),
            };
            canvas.text(r, c - 1, &glyph, cast.color(p));
        } else if ids.corners.contains(&v) || ids.all_corners {
            let text = v.to_string();
            let s = if ids.corners.contains(&v) {
                sgr::SPOT
            } else {
                sgr::DIM
            };
            canvas.text(r, c + 1 - text.len() as i64, &text, s);
        } else {
            canvas.put(r, c, '·', sgr::DIM);
        }
    }
}

/// Harbor labels, on the coast beside their own side, always with a blank
/// column on either hand so they never run into an id or a building.
///
/// Beside a vertical side the label goes out to sea on the side's middle
/// row. A slanted side's label goes on the side's own row: out to sea next
/// to its glyph when there is room, or else in place of the glyph (where two
/// coastal sides meet, so the label still marks that side and no other). A
/// side carrying a causeway or a shown id keeps it, and the label goes by
/// the side's outer corner: beyond it, out to sea, if there is room.
fn draw_harbors(canvas: &mut Canvas, frame: &Frame<'_>, ids: &BoardIds) {
    let view = frame.view;
    for harbor in &view.harbors {
        let Some(&(a, b)) = view.sides.get(&harbor.side) else {
            continue;
        };
        let Some(((ra, ca), (rb, cb))) = frame.ends(harbor.side) else {
            continue;
        };
        let Some((hr, hc)) = view
            .hexes
            .iter()
            .find(|h| h.corners.contains(&a) && h.corners.contains(&b))
            .and_then(|h| frame.centre(h))
        else {
            continue;
        };
        let (mr, mc) = (i64::midpoint(ra, rb), i64::midpoint(ca, cb));
        let dc = (mc - hc).signum();
        let (label, s) = harbor.resource.map_or_else(
            || ("3:1".to_string(), sgr::HARBOR),
            |res| (format!("2:{}", &res.name()[..2]), resource_color(res)),
        );
        let len = label.chars().count() as i64;
        // Where the label starts if it goes `gap` columns out to sea from
        // column `from` (a side's glyph or a corner).
        let beyond = |from: i64, gap: i64| {
            if dc < 0 {
                from - gap - len + 1
            } else {
                from + gap
            }
        };
        let fits = |canvas: &Canvas, row: i64, start: i64, but: Option<i64>| {
            canvas.is_clear(row, start - 1, start + len, but)
        };
        let marked = view.causeways.contains_key(&harbor.side)
            || ids.sides.contains(&harbor.side)
            || ids.all_sides;
        let mut spots: Vec<(i64, i64)> = Vec::new();
        if ca == cb {
            spots.push((mr, beyond(mc, 3)));
        } else {
            // Beside the glyph (or beside the side's shown id).
            spots.push((mr, beyond(mc, 2)));
            spots.push((mr, beyond(mc, 3)));
            if !marked {
                spots.push((mr, mc - 1));
            }
            // Then by the outer corner: beyond it, out to sea, or beside it.
            let (or, oc) = if (ra - hr).abs() > (rb - hr).abs() {
                (ra, ca)
            } else {
                (rb, cb)
            };
            spots.push((or + (or - hr).signum(), oc - (len - 1) / 2));
            for gap in 3..6 {
                spots.push((or, beyond(oc, gap)));
            }
        }
        let spot = spots.iter().copied().find(|&(row, start)| {
            let but = (row == mr && !marked && ca != cb).then_some(mc);
            fits(canvas, row, start, but)
        });
        if let Some((row, start)) = spot.or_else(|| spots.first().copied()) {
            canvas.text(row, start, &label, s);
        }
    }
}

/// Pads a line holding escape codes to `width` visible columns.
fn pad(line: &str, width: usize) -> String {
    let visible = visible_width(line);
    format!("{line}{}", " ".repeat(width.saturating_sub(visible)))
}

/// The number of visible characters of `text` (escape codes not counted).
#[must_use]
pub fn visible_width(text: &str) -> usize {
    strip_ansi(text).chars().count()
}

/// `text` without ANSI escape codes.
#[must_use]
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Two blocks of lines side by side.
#[must_use]
pub fn side_by_side(left: &[String], right: &[String], left_width: usize) -> String {
    let rows = left.len().max(right.len());
    let mut out = String::new();
    for i in 0..rows {
        let l = left.get(i).map_or("", String::as_str);
        let r = right.get(i).map_or("", String::as_str);
        let line = if r.is_empty() {
            l.to_string()
        } else {
            format!("{} {r}", pad(l, left_width))
        };
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// The legend printed beside the map.
#[must_use]
pub fn legend(view: &BoardView, cast: &Cast, style: Style) -> Vec<String> {
    let mut out = vec![style.paint("Legend", sgr::HEAD)];
    for p in cast.players() {
        let m = cast.marker(p.id);
        let marks = style.paint(
            &format!("({m}) [{m}] {}", m.to_ascii_lowercase()),
            cast.color(p.id),
        );
        out.push(format!(
            " {marks}  {} ({})",
            cast.painted(p.id, style),
            p.kind.name()
        ));
    }
    out.push(" (A) outpost  [A] citadel  a causeway".to_string());
    out.push(format!(
        " {} 6 and 8 roll most often; dots = chances",
        style.paint("•", sgr::HOT)
    ));
    out.push(String::new());
    out.push(style.paint("Terrain → resource", sgr::HEAD));
    for t in Terrain::ALL {
        let label = style.paint(&format!("{:<7}", terrain_label(t)), terrain_color(t));
        let yields = t
            .resource()
            .map_or_else(|| "nothing".to_string(), |r| r.name().to_string());
        out.push(format!(" {label} {} → {yields}", t.name()));
    }
    out.push(String::new());
    out.push(style.paint("Harbors", sgr::HEAD));
    for h in &view.harbors {
        let corners = view
            .sides
            .get(&h.side)
            .map_or_else(String::new, |(a, b)| format!("corners {a}, {b}"));
        let what = h.resource.map_or_else(
            || style.paint("3:1 any", sgr::HARBOR),
            |r| style.paint(&format!("2:1 {r}"), resource_color(r)),
        );
        out.push(format!(" {} {corners}", pad(&what, 12)));
    }
    if let Some(t) = view.storm {
        out.push(String::new());
        out.push(format!("{} over hex {t}", style.paint("STORM", sgr::STORM)));
    }
    out
}

/// The map with its legend beside it.
#[must_use]
pub fn board(view: &BoardView, cast: &Cast, ids: &BoardIds, style: Style) -> String {
    let map = map(view, cast, ids, style);
    let legend = legend(view, cast, style);
    side_by_side(&map, &legend, MAP_WIDTH)
}

// ---- hands, scores, status ---------------------------------------------------

/// What a player sees of their own position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandView {
    /// Whose hand.
    pub player: PlayerId,
    /// The cards.
    pub cards: Bundle,
    /// Charters held, and whether each was bought this turn.
    pub charters: Vec<(CharterKind, bool)>,
    /// Pieces left: outposts, citadels, causeways.
    pub pieces_left: (u32, u32, u32),
    /// Bank rate per resource (4, 3 or 2).
    pub rates: [u32; 5],
    /// Their outposts and citadels.
    pub buildings: Vec<(VertexId, BuildingKind)>,
}

/// Renders a player's own hand, charters, pieces and trade rates.
#[must_use]
pub fn hand(view: &HandView, cast: &Cast, style: Style) -> String {
    let mut out = String::new();
    let whose = if cast.name(view.player) == "You" {
        style.paint("Your", cast.color(view.player))
    } else {
        format!("{}'s", cast.painted(view.player, style))
    };
    let total = view.cards.total();
    let _ = writeln!(
        out,
        "{whose} hand: {} ({total} card{})",
        bundle(&view.cards, style),
        if total == 1 { "" } else { "s" }
    );
    let cards: Vec<String> = Resource::ALL
        .iter()
        .map(|&r| {
            style.paint(
                &format!("{} {:>2}", r.name(), view.cards[r]),
                resource_color(r),
            )
        })
        .collect();
    let _ = writeln!(out, "  {}", cards.join("   "));
    if view.charters.is_empty() {
        let _ = writeln!(out, "  charters: none");
    } else {
        let list: Vec<String> = view
            .charters
            .iter()
            .map(|(k, new)| {
                if *new {
                    format!("{k} (new: playable next turn)")
                } else {
                    k.to_string()
                }
            })
            .collect();
        let _ = writeln!(out, "  charters: {}", list.join(", "));
    }
    let (o, c, w) = view.pieces_left;
    let _ = writeln!(
        out,
        "  pieces left: {o} outposts, {c} citadels, {w} causeways"
    );
    let rates: Vec<String> = Resource::ALL
        .iter()
        .map(|&r| format!("{} {}:1", r.name(), view.rates[r.index()]))
        .collect();
    let _ = writeln!(out, "  bank rates: {}", rates.join(", "));
    let list = |kind: BuildingKind| -> String {
        let v: Vec<String> = view
            .buildings
            .iter()
            .filter(|(_, k)| *k == kind)
            .map(|(v, _)| v.to_string())
            .collect();
        if v.is_empty() {
            "none".to_string()
        } else {
            v.join(", ")
        }
    };
    let _ = writeln!(
        out,
        "  outposts at corners: {}; citadels at: {}",
        list(BuildingKind::Outpost),
        list(BuildingKind::Citadel)
    );
    out
}

/// What the score table shows besides the scores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// Every player's score.
    pub scores: Vec<Score>,
    /// Award holders.
    pub awards: BTreeMap<Award, PlayerId>,
    /// Charters left in the deck.
    pub deck: usize,
    /// The bank.
    pub bank: Bundle,
    /// This turn's dice, if rolled.
    pub dice: Option<(u32, u32)>,
    /// Turn number.
    pub turn: u32,
    /// Phase name.
    pub phase: String,
    /// Whose turn it is.
    pub current: PlayerId,
    /// What the whole table knows of each hand (public information).
    pub known: BTreeMap<PlayerId, Knowledge>,
}

/// The score table. `viewer` sees their own hidden monuments; with
/// `reveal` everyone's points are shown in full (after the game, or when
/// only bots play).
#[must_use]
pub fn scores(
    standing: &Standing,
    cast: &Cast,
    viewer: Option<PlayerId>,
    reveal: bool,
    style: Style,
) -> String {
    let mut out = String::new();
    let whose = if standing.phase == isles::Phase::Over.name() {
        "game over".to_string()
    } else {
        format!(
            "{} to play · phase: {}",
            cast.painted(standing.current, style),
            standing.phase
        )
    };
    let _ = writeln!(
        out,
        "Turn {} · {whose}{}",
        standing.turn,
        standing.dice.map_or_else(String::new, |(a, b)| format!(
            " · dice {a} + {b} = {}",
            a + b
        ))
    );
    let header = format!(
        "  {:<12} {:>4} {:>6} {:>9} {:>8} {:>7} {:>9} {:>10}",
        "player", "VP", "cards", "charters", "wardens", "longest", "buildings", "causeways"
    );
    let _ = writeln!(out, "{}", style.paint(&header, sgr::BOLD));
    for s in &standing.scores {
        let full = reveal || viewer == Some(s.player);
        let vp = if full {
            let hidden = if s.monuments > 0 { "*" } else { " " };
            format!("{:>3}{hidden}", s.total_points())
        } else {
            format!("{:>3}+", s.public_points())
        };
        let name = format!("{:<12}", cast.name(s.player));
        let _ = writeln!(
            out,
            "  {} {:>4} {:>6} {:>9} {:>8} {:>7} {:>9} {:>10}",
            style.paint(&name, cast.color(s.player)),
            vp,
            s.cards,
            s.charters,
            s.wardens,
            s.longest_causeway,
            format!("{}o {}c", s.outposts, s.citadels),
            s.causeways
        );
    }
    let _ = writeln!(
        out,
        "  (+ = may hold hidden monuments; * = includes monuments)"
    );
    if !standing.known.is_empty() {
        let _ = writeln!(
            out,
            "  What the table knows of each hand (from public moves):"
        );
        for (p, k) in &standing.known {
            let _ = writeln!(
                out,
                "    {}: {}",
                cast.painted(*p, style),
                knowledge(k, style)
            );
        }
    }
    for award in Award::ALL {
        let holder = standing
            .awards
            .get(&award)
            .map_or_else(|| "nobody".to_string(), |p| cast.painted(*p, style));
        let rule = match award {
            Award::GrandCauseway => "longest causeway, at least 5",
            Award::WardensBanner => "most wardens played, at least 3",
        };
        let _ = writeln!(out, "  {award} (2 VP, {rule}): {holder}");
    }
    let _ = writeln!(
        out,
        "  charter deck: {} left · bank: {}",
        standing.deck,
        bundle(&standing.bank, style)
    );
    out
}

/// What everything costs.
#[must_use]
pub fn costs(style: Style) -> String {
    let rows = [
        (
            "causeway",
            cost::CAUSEWAY,
            "along a side, joined to your network",
        ),
        (
            "outpost",
            cost::OUTPOST,
            "1 VP; on a free corner of your causeways, two sides from any building",
        ),
        (
            "citadel",
            cost::CITADEL,
            "2 VP; upgrades one of your outposts, collects double",
        ),
        (
            "charter",
            cost::CHARTER,
            "a card from the deck: warden, surveyor, bounty, decree or monument",
        ),
    ];
    let mut out = String::new();
    for (name, price, note) in rows {
        let _ = writeln!(
            out,
            "  {:<9} {:<38} {note}",
            name,
            pad(&bundle(&price, style), 38)
        );
    }
    let _ = writeln!(
        out,
        "  First to {} VP on their own turn wins. Grand Causeway and Wardens' Banner are worth 2 VP each.",
        cost::POINTS_TO_WIN
    );
    out
}

// ---- relations ------------------------------------------------------------

/// A scalar as text.
#[must_use]
pub fn scalar(v: &ScalarValue) -> String {
    match v {
        ScalarValue::Int(i) => i.to_string(),
        ScalarValue::Float(f) => f.to_string(),
        ScalarValue::String(s) => s.clone(),
        ScalarValue::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// Renders a relation as a boxed table of at most `limit` tuples.
///
/// Identifying attributes (`*_id`) come first, then the rest alphabetically;
/// tuples are sorted by value, since a relation's body has no order of its own.
#[must_use]
pub fn relation_table(name: &str, rel: &Relation, limit: usize, style: Style) -> String {
    let mut attrs: Vec<String> = rel
        .relation_type()
        .heading()
        .attribute_names()
        .cloned()
        .collect();
    attrs.sort_by_key(|a| (!a.ends_with("_id"), a.clone()));
    let mut rows: Vec<Vec<ScalarValue>> = rel
        .tuples()
        .map(|t| {
            attrs
                .iter()
                .map(|a| t.get(a).cloned().unwrap_or(ScalarValue::Bool(false)))
                .collect()
        })
        .collect();
    rows.sort();
    let shown = rows.len().min(limit);
    let cells: Vec<Vec<String>> = rows[..shown]
        .iter()
        .map(|r| r.iter().map(scalar).collect())
        .collect();
    let widths: Vec<usize> = attrs
        .iter()
        .enumerate()
        .map(|(i, a)| {
            cells
                .iter()
                .map(|r| r[i].chars().count())
                .chain([a.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let numeric: Vec<bool> = (0..attrs.len())
        .map(|i| rows.iter().all(|r| matches!(r[i], ScalarValue::Int(_))))
        .collect();
    let rule = |l: &str, m: &str, r: &str| -> String {
        let parts: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        format!("{l}{}{r}", parts.join(m))
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} ({} tuple{}, degree {})",
        style.paint(name, sgr::BOLD),
        rel.cardinality(),
        if rel.cardinality() == 1 { "" } else { "s" },
        attrs.len()
    );
    let _ = writeln!(out, "{}", rule("┌", "┬", "┐"));
    let head: Vec<String> = attrs
        .iter()
        .zip(&widths)
        .map(|(a, w)| style.paint(&format!(" {a:<w$} "), sgr::BOLD))
        .collect();
    let _ = writeln!(out, "│{}│", head.join("│"));
    let _ = writeln!(out, "{}", rule("├", "┼", "┤"));
    for r in &cells {
        let line: Vec<String> = r
            .iter()
            .zip(&widths)
            .zip(&numeric)
            .map(|((v, w), num)| {
                if *num {
                    format!(" {v:>w$} ")
                } else {
                    format!(" {v:<w$} ")
                }
            })
            .collect();
        let _ = writeln!(out, "│{}│", line.join("│"));
    }
    let _ = writeln!(out, "{}", rule("└", "┴", "┘"));
    if shown < rows.len() {
        let _ = writeln!(out, "… and {} more tuples", rows.len() - shown);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use isles::{Action, Config, Seat};

    fn game() -> Game<relvar::InMemoryEngine> {
        Game::new_in_memory(&Config {
            seed: 4,
            seats: vec![Seat::human("Ada"), Seat::bot("Rook"), Seat::bot("Wren")],
        })
        .unwrap()
    }

    fn cast(g: &Game<relvar::InMemoryEngine>) -> Cast {
        Cast::new(&g.players().unwrap())
    }

    fn plain_board(g: &Game<relvar::InMemoryEngine>, ids: &BoardIds) -> String {
        board(&BoardView::read(g).unwrap(), &cast(g), ids, Style::PLAIN)
    }

    #[test]
    fn every_hex_id_appears() {
        let text = plain_board(&game(), &BoardIds::default());
        for id in 0..19 {
            assert!(
                text.contains(&format!("#{id} ")) || text.contains(&format!("#{id}\n")),
                "hex {id} missing:\n{text}"
            );
        }
    }

    #[test]
    fn the_storm_starts_on_the_dunes() {
        let g = game();
        let view = BoardView::read(&g).unwrap();
        let dunes = view
            .hexes
            .iter()
            .find(|h| h.terrain == Terrain::Dunes)
            .unwrap();
        assert_eq!(view.storm, Some(dunes.id));
        assert_eq!(dunes.token, None);
        assert!(plain_board(&g, &BoardIds::default()).contains("STORM"));
    }

    #[test]
    fn the_snapshot_matches_the_island() {
        let view = BoardView::read(&game()).unwrap();
        assert_eq!(view.hexes.len(), 19);
        assert_eq!(view.corners.len(), 54);
        assert_eq!(view.sides.len(), 72);
        assert_eq!(view.harbors.len(), 9);
        assert!(view.hexes.iter().all(|h| h.corners.len() == 6));
        assert!(view.buildings.is_empty() && view.causeways.is_empty());
    }

    #[test]
    fn map_lines_have_a_fixed_width() {
        let g = game();
        let lines = map(
            &BoardView::read(&g).unwrap(),
            &cast(&g),
            &BoardIds::default(),
            Style::PLAIN,
        );
        assert!(lines.len() > 30);
        assert!(lines.iter().all(|l| l.chars().count() == MAP_WIDTH));
    }

    #[test]
    fn buildings_and_causeways_appear_after_placement() {
        let mut g = game();
        let view = BoardView::read(&g).unwrap();
        let before = map(&view, &cast(&g), &BoardIds::default(), Style::PLAIN).concat();
        assert!(!before.contains("(A)"));
        let p = PlayerId(0);
        let corner = VertexId(20);
        g.apply(p, &Action::BuildOutpost(corner)).unwrap();
        let side = match g.legal_actions(p).unwrap()[0] {
            Action::BuildCauseway(e) => e,
            ref other => panic!("{other:?}"),
        };
        g.apply(p, &Action::BuildCauseway(side)).unwrap();
        let view = BoardView::read(&g).unwrap();
        assert_eq!(
            view.buildings.get(&corner),
            Some(&(p, BuildingKind::Outpost))
        );
        assert_eq!(view.causeways.get(&side), Some(&p));
        let after = board(&view, &cast(&g), &BoardIds::default(), Style::PLAIN);
        assert!(after.contains("(A)"), "{after}");
        let map_only: String = map(&view, &cast(&g), &BoardIds::default(), Style::PLAIN).concat();
        assert!(map_only.contains('a'), "causeway marker missing");
    }

    #[test]
    fn citadels_use_square_brackets() {
        let g = game();
        let mut view = BoardView::read(&g).unwrap();
        view.buildings
            .insert(VertexId(3), (PlayerId(1), BuildingKind::Citadel));
        let text = board(&view, &cast(&g), &BoardIds::default(), Style::PLAIN);
        assert!(text.contains("[R]"));
    }

    #[test]
    fn highlighted_spots_show_their_ids() {
        let g = game();
        let view = BoardView::read(&g).unwrap();
        let none = map(&view, &cast(&g), &BoardIds::default(), Style::PLAIN).concat();
        let ids = BoardIds {
            all_corners: false,
            all_sides: false,
            corners: [VertexId(47)].into(),
            sides: BTreeSet::new(),
        };
        let some = map(&view, &cast(&g), &ids, Style::PLAIN).concat();
        assert!(!none.contains("47"));
        assert!(some.contains("47"));
        let all = map(
            &view,
            &cast(&g),
            &BoardIds {
                all_corners: true,
                ..BoardIds::default()
            },
            Style::PLAIN,
        )
        .concat();
        for id in [0, 9, 53] {
            assert!(all.contains(&id.to_string()));
        }
    }

    #[test]
    fn plain_output_has_no_escape_codes_and_colour_output_does() {
        let g = game();
        assert!(!plain_board(&g, &BoardIds::default()).contains('\x1b'));
        let coloured = board(
            &BoardView::read(&g).unwrap(),
            &cast(&g),
            &BoardIds::default(),
            Style::COLOR,
        );
        assert!(coloured.contains("\x1b["));
        assert_eq!(strip_ansi(&coloured), plain_board(&g, &BoardIds::default()));
    }

    #[test]
    fn legend_lists_every_harbor() {
        let g = game();
        let view = BoardView::read(&g).unwrap();
        let text = legend(&view, &cast(&g), Style::PLAIN).join("\n");
        let harbors = text.matches("corners").count();
        assert_eq!(harbors, 9);
        assert!(text.contains("3:1 any"));
        assert!(text.contains("2:1"));
    }

    #[test]
    fn cast_names_and_finds_players() {
        let g = game();
        let c = cast(&g);
        assert_eq!(c.name(PlayerId(1)), "Rook");
        assert_eq!(c.find("rook"), Some(PlayerId(1)));
        assert_eq!(c.find("WR"), Some(PlayerId(2)));
        // Seats are never found by number.
        assert_eq!(c.find("2"), None);
        assert_eq!(c.find("0"), None);
        assert_eq!(c.find("9"), None);
        assert_eq!(c.find("zed"), None);
        assert_eq!(c.find(""), None);
        assert_eq!(c.marker(PlayerId(0)), 'A');
        assert_eq!(c.humans(), 1);
        assert_eq!(
            c.name_players("player 1 raided a card from player 0", Style::PLAIN),
            "Rook raided a card from Ada"
        );
        assert_eq!(
            c.name_players("player 7 and player x", Style::PLAIN),
            "player 7 and player x"
        );
        let you = Cast::new(&[PlayerInfo {
            id: PlayerId(0),
            name: "You".into(),
            kind: SeatKind::Human,
        }]);
        assert_eq!(
            you.name_players(
                "player 0 starts with 1 clay; player 0 collects 2 salt",
                Style::PLAIN
            ),
            "You start with 1 clay; you collect 2 salt"
        );
        assert_eq!(
            you.name_players("player 0 now holds the grand causeway", Style::PLAIN),
            "You now hold the grand causeway"
        );
        assert_eq!(
            you.name_players("the bank gave player 0 1 clay", Style::PLAIN),
            "the bank gave you 1 clay"
        );
        assert_eq!(
            you.name_players("it is not player 0's move", Style::PLAIN),
            "it is not your move"
        );
        assert_eq!(
            you.name_players("turn 3: player 0 to play", Style::PLAIN),
            "turn 3: you to play"
        );
        assert_eq!(
            you.name_players("a 7! player 0 discards 4", Style::PLAIN),
            "a 7! You discard 4"
        );
        assert_eq!(
            you.name_players("player 0 hasty player 0 holds", Style::PLAIN),
            "You hasty you hold"
        );
        assert_eq!(you.name_players("player 0 wins!", Style::PLAIN), "You win!");
        assert_eq!(
            you.name_players("player 0 offers player 0 1 clay for 1 salt", Style::PLAIN),
            "You offer you 1 clay for 1 salt"
        );
        assert_eq!(
            you.name_players("player 0 accepts player 0's offer", Style::PLAIN),
            "You accept your offer"
        );
        assert_eq!(
            you.name_players("player 0 declines player 0's offer", Style::PLAIN),
            "You decline your offer"
        );
        assert_eq!(
            you.name_players("player 0 rolled 7", Style::PLAIN),
            "You rolled 7"
        );
        assert_eq!(
            c.first_mentioned("the bank gave player 2 1 clay"),
            Some(PlayerId(2))
        );
        assert_eq!(c.first_mentioned("the storm moves"), None);
    }

    #[test]
    fn shared_initials_fall_back_to_other_letters() {
        let players = vec![
            PlayerInfo {
                id: PlayerId(0),
                name: "Rook".into(),
                kind: SeatKind::Bot,
            },
            PlayerInfo {
                id: PlayerId(1),
                name: "Raven".into(),
                kind: SeatKind::Bot,
            },
            PlayerInfo {
                id: PlayerId(2),
                name: "Ada".into(),
                kind: SeatKind::Human,
            },
        ];
        let c = Cast::new(&players);
        // Rook keeps R; Raven's R and A are taken (A by Ada), so V.
        assert_eq!(c.marker(PlayerId(0)), 'R');
        assert_eq!(c.marker(PlayerId(1)), 'V');
        assert_eq!(c.marker(PlayerId(2)), 'A');
        assert_ne!(c.color(PlayerId(0)), c.color(PlayerId(1)));
        // Names with no free letter of their own get the first free one.
        let same = |name: &str, id| PlayerInfo {
            id: PlayerId(id),
            name: name.into(),
            kind: SeatKind::Bot,
        };
        let c = Cast::new(&[same("Bo", 0), same("Ob", 1), same("Bob", 2), same("Oo", 3)]);
        let markers: Vec<char> = (0..4).map(|i| c.marker(PlayerId(i))).collect();
        assert_eq!(markers, vec!['B', 'O', 'A', 'C']);
        assert!(markers.iter().all(char::is_ascii_uppercase));
    }

    #[test]
    fn event_lines_use_names() {
        let g = game();
        let line = event_line("player 2 rolled 3 + 4 = 7", &cast(&g), Style::PLAIN);
        assert_eq!(line, "  ● Wren rolled 3 + 4 = 7");
        let line = event_line(
            "player 0 built an outpost at corner 4",
            &cast(&g),
            Style::PLAIN,
        );
        assert_eq!(line, "  ● Ada built an outpost at corner 4");
        let line = event_line("the storm moves to hex 3", &cast(&g), Style::PLAIN);
        assert_eq!(line, "  • the storm moves to hex 3");
    }

    #[test]
    fn hand_shows_cards_charters_and_rates() {
        let g = game();
        let view = HandView {
            player: PlayerId(0),
            cards: Bundle::from_pairs(&[(Resource::Clay, 2), (Resource::Copper, 1)]),
            charters: vec![(CharterKind::Warden, false), (CharterKind::Monument, true)],
            pieces_left: (3, 4, 13),
            rates: [4, 2, 4, 3, 4],
            buildings: vec![(VertexId(5), BuildingKind::Outpost)],
        };
        let text = hand(&view, &cast(&g), Style::PLAIN);
        assert!(text.contains("Ada's hand: 2 clay, 1 copper (3 cards)"));
        assert!(text.contains("warden, monument (new"));
        assert!(text.contains("3 outposts, 4 citadels, 13 causeways"));
        assert!(text.contains("clay 2:1"));
        assert!(text.contains("outposts at corners: 5; citadels at: none"));
        let empty = HandView {
            charters: vec![],
            cards: Bundle::EMPTY,
            ..view
        };
        let text = hand(&empty, &cast(&g), Style::PLAIN);
        assert!(text.contains("nothing (0 cards)"));
        let one = HandView {
            cards: Bundle::of(Resource::Salt, 1),
            ..empty
        };
        assert!(hand(&one, &cast(&g), Style::PLAIN).contains("1 salt (1 card)\n"));
        assert!(text.contains("charters: none"));
    }

    fn standing(g: &Game<relvar::InMemoryEngine>) -> Standing {
        let mut scores = g.scores().unwrap();
        scores[1].monuments = 2;
        Standing {
            scores,
            awards: BTreeMap::from([(Award::GrandCauseway, PlayerId(1))]),
            deck: 25,
            bank: g.bank().unwrap(),
            dice: Some((2, 5)),
            turn: 3,
            phase: "main".to_string(),
            current: PlayerId(0),
            known: BTreeMap::from([
                (
                    PlayerId(0),
                    Knowledge {
                        low: Bundle::of(Resource::Clay, 1),
                        high: Bundle::from_pairs(&[(Resource::Clay, 2), (Resource::Salt, 1)]),
                    },
                ),
                (PlayerId(1), Knowledge::exact(Bundle::EMPTY)),
            ]),
        }
    }

    #[test]
    fn knowledge_shows_ranges_and_exact_counts() {
        let k = Knowledge {
            low: Bundle::from_pairs(&[(Resource::Timber, 2), (Resource::Clay, 1)]),
            high: Bundle::from_pairs(&[
                (Resource::Timber, 3),
                (Resource::Clay, 1),
                (Resource::Salt, 1),
            ]),
        };
        assert_eq!(knowledge(&k, Style::PLAIN), "2-3 timber, 1 clay, 0-1 salt");
        assert_eq!(
            knowledge(&Knowledge::exact(Bundle::EMPTY), Style::PLAIN),
            "no cards"
        );
    }

    #[test]
    fn scores_show_what_the_table_knows_of_each_hand() {
        let g = game();
        let text = scores(
            &standing(&g),
            &cast(&g),
            Some(PlayerId(0)),
            false,
            Style::PLAIN,
        );
        assert!(text.contains("What the table knows of each hand"), "{text}");
        assert!(text.contains("Ada: 1-2 clay, 0-1 salt"), "{text}");
        assert!(text.contains("Rook: no cards"), "{text}");
    }

    #[test]
    fn scores_hide_other_players_monuments() {
        let g = game();
        let s = standing(&g);
        let hidden = scores(&s, &cast(&g), Some(PlayerId(0)), false, Style::PLAIN);
        let rook = hidden.lines().find(|l| l.starts_with("  Rook")).unwrap();
        assert!(rook.contains(" 0+"), "{rook}");
        let shown = scores(&s, &cast(&g), Some(PlayerId(1)), false, Style::PLAIN);
        let rook = shown.lines().find(|l| l.starts_with("  Rook")).unwrap();
        assert!(rook.contains(" 2*"), "{rook}");
        let revealed = scores(&s, &cast(&g), None, true, Style::PLAIN);
        assert!(revealed.contains(" 2*"));
        assert!(revealed.contains("grand causeway (2 VP, longest causeway, at least 5): Rook"));
        assert!(
            revealed.contains("wardens' banner (2 VP, most wardens played, at least 3): nobody")
        );
        assert!(revealed.contains("dice 2 + 5 = 7"));
        assert!(revealed.contains("25 left"));
    }

    #[test]
    fn costs_list_every_piece() {
        let text = costs(Style::PLAIN);
        assert!(text.contains("1 timber, 1 clay, 1 salt, 1 grain"));
        assert!(text.contains("2 grain, 3 copper"));
        assert!(text.contains("10 VP"));
    }

    #[test]
    fn relation_tables_are_sorted_and_boxed() {
        let g = game();
        let rel = g.database().query(n::TILE_TOKEN).unwrap();
        let text = relation_table(n::TILE_TOKEN, &rel, 100, Style::PLAIN);
        assert!(text.starts_with("TILE_TOKEN (18 tuples, degree 2)"));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[2].contains("tile_id") && lines[2].contains("token"));
        assert!(
            lines[2].find("tile_id") < lines[2].find("token"),
            "ids first"
        );
        let ids: Vec<i64> = lines[4..lines.len() - 1]
            .iter()
            .map(|l| l.split('│').nth(1).unwrap().trim().parse().unwrap())
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted);
        assert_eq!(ids.len(), 18);
        let short = relation_table(n::TILE_TOKEN, &rel, 5, Style::PLAIN);
        assert!(short.contains("… and 13 more tuples"));
    }

    #[test]
    fn empty_relations_render() {
        let g = game();
        let rel = g.database().query(n::BUILDING).unwrap();
        let text = relation_table(n::BUILDING, &rel, 10, Style::PLAIN);
        assert!(text.contains("(0 tuples, degree 3)"));
        assert!(text.contains("vertex_id"));
    }

    /// Where each harbor's label is drawn: its row and first column.
    fn harbor_labels(lines: &[String], view: &BoardView) -> Vec<(HarborView, usize, usize)> {
        let grid: Vec<Vec<char>> = lines.iter().map(|l| l.chars().collect()).collect();
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for h in &view.harbors {
            let label = h
                .resource
                .map_or_else(|| "3:1".to_string(), |r| format!("2:{}", &r.name()[..2]));
            let label: Vec<char> = label.chars().collect();
            let frame = Frame {
                view,
                xmin: view.corners.values().map(|c| c.0).min().unwrap(),
                ymin: view.corners.values().map(|c| c.1).min().unwrap(),
            };
            let ((ra, ca), (rb, cb)) = frame.ends(h.side).unwrap();
            let (mr, mc) = (i64::midpoint(ra, rb), i64::midpoint(ca, cb));
            // The nearest unclaimed occurrence of the label.
            let best = grid
                .iter()
                .enumerate()
                .flat_map(|(r, line)| {
                    line.windows(label.len())
                        .enumerate()
                        .filter(|(_, w)| *w == label.as_slice())
                        .map(move |(c, _)| (r, c))
                })
                .filter(|spot| !seen.contains(spot))
                .min_by_key(|&(r, c)| (r as i64 - mr).abs() * 8 + (c as i64 - mc).abs())
                .unwrap();
            seen.insert(best);
            out.push((h.clone(), best.0, best.1));
        }
        out
    }

    #[test]
    fn harbor_labels_sit_by_their_own_side_with_room_around_them() {
        for seed in [0, 4, 7, 42, 99] {
            let g = Game::new_in_memory(&Config {
                seed,
                seats: vec![Seat::human("Ada"), Seat::bot("Rook")],
            })
            .unwrap();
            let view = BoardView::read(&g).unwrap();
            let lines = map(&view, &cast(&g), &BoardIds::default(), Style::PLAIN);
            let grid: Vec<Vec<char>> = lines.iter().map(|l| l.chars().collect()).collect();
            let frame = Frame {
                view: &view,
                xmin: view.corners.values().map(|c| c.0).min().unwrap(),
                ymin: view.corners.values().map(|c| c.1).min().unwrap(),
            };
            for (h, row, col) in harbor_labels(&lines, &view) {
                let ((ra, ca), (rb, cb)) = frame.ends(h.side).unwrap();
                let mr = i64::midpoint(ra, rb);
                // On the side's own middle row, not on a row of corners
                // where it would sit between two unrelated corners.
                assert_eq!(row as i64, mr, "seed {seed}, side {}", h.side);
                let len = if h.resource.is_some() { 4 } else { 3 };
                let before = grid[row].get(col.wrapping_sub(1)).copied();
                let after = grid[row].get(col + len).copied();
                assert_eq!(before, Some(' '), "seed {seed}: {}", lines[row]);
                assert_eq!(after, Some(' '), "seed {seed}: {}", lines[row]);
                // Within the side's own reach.
                let mc = i64::midpoint(ca, cb);
                assert!((col as i64 - mc).abs() <= 8, "seed {seed}: {}", lines[row]);
            }
        }
    }

    #[test]
    fn a_harbor_side_with_a_causeway_keeps_both() {
        let g = game();
        let mut view = BoardView::read(&g).unwrap();
        let side = view.harbors[0].side;
        view.causeways.insert(side, PlayerId(1));
        let lines = map(&view, &cast(&g), &BoardIds::default(), Style::PLAIN);
        let text = lines.join("\n");
        let label = view.harbors[0]
            .resource
            .map_or_else(|| "3:1".to_string(), |r| format!("2:{}", &r.name()[..2]));
        assert!(text.contains(&label), "{text}");
        assert!(text.contains('r') || text.contains('║'), "{text}");
        for (_, row, col) in harbor_labels(&lines, &view) {
            let line: Vec<char> = lines[row].chars().collect();
            assert_eq!(line.get(col.wrapping_sub(1)), Some(&' '), "{}", lines[row]);
        }
    }

    #[test]
    fn the_storm_label_has_room_inside_its_hex() {
        for seed in 0..12 {
            let g = Game::new_in_memory(&Config {
                seed,
                seats: vec![Seat::human("Ada"), Seat::bot("Rook")],
            })
            .unwrap();
            let lines = map(
                &BoardView::read(&g).unwrap(),
                &cast(&g),
                &BoardIds {
                    all_corners: true,
                    ..BoardIds::default()
                },
                Style::PLAIN,
            );
            let line = lines.iter().find(|l| l.contains("STORM")).unwrap();
            assert!(line.contains("| STORM |"), "seed {seed}: {line}");
        }
    }

    #[test]
    fn strip_and_pad() {
        let s = Style::COLOR.paint("abc", "1");
        assert_eq!(visible_width(&s), 3);
        assert_eq!(strip_ansi(&s), "abc");
        assert_eq!(Style::PLAIN.paint("abc", "1"), "abc");
        assert_eq!(visible_width(&pad(&s, 6)), 6);
        let joined = side_by_side(&["ab".into(), "c".into()], &["x".into()], 4);
        assert_eq!(joined, "ab   x\nc\n");
    }
}
