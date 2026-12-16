//! The trade assistant: ideas for offers, what the table knows of each
//! partner, and what an offer being built would do.
//!
//! Everything here is worked out from public information and the
//! proposer's own hand: card counts, what the whole table knows of every
//! hand ([`Knowledge`], ADR 0007 of the engine), what each player's
//! buildings yield, and the offers made and declined this turn. No type
//! here has a place for another player's hand, so nothing the assistant
//! says can tell the proposer more than a careful watcher of the table
//! already knows. Whether a bot would welcome an offer is asked of a judge
//! the caller passes in; the window passes [`isles::bot::TradeCounsel`],
//! which judges by the same public knowledge.
//!
//! See the "Trade assistant" section of ADR 0006.

use isles::{Bundle, Knowledge, PlayerId, Resource, cost};

use crate::text;

/// How many ideas the picker shows (the best first).
pub const IDEAS_SHOWN: usize = 5;

/// Something the proposer may save cards for, most valuable first (the
/// order the bot ranks its own goals in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Goal {
    /// Upgrade an outpost.
    Citadel,
    /// Build an outpost.
    Outpost,
    /// Buy a charter.
    Charter,
    /// Build a causeway.
    Causeway,
}

impl Goal {
    /// Every goal, most valuable first.
    pub const ALL: [Self; 4] = [Self::Citadel, Self::Outpost, Self::Charter, Self::Causeway];

    /// What it costs.
    #[must_use]
    pub const fn cost(self) -> Bundle {
        match self {
            Self::Citadel => cost::CITADEL,
            Self::Outpost => cost::OUTPOST,
            Self::Charter => cost::CHARTER,
            Self::Causeway => cost::CAUSEWAY,
        }
    }

    /// Its name with an article: "a citadel", "an outpost".
    #[must_use]
    pub const fn named(self) -> &'static str {
        match self {
            Self::Citadel => "a citadel",
            Self::Outpost => "an outpost",
            Self::Charter => "a charter",
            Self::Causeway => "a causeway",
        }
    }

    /// Its bare name: "citadel".
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Citadel => "citadel",
            Self::Outpost => "outpost",
            Self::Charter => "charter",
            Self::Causeway => "causeway",
        }
    }

    /// What paying for it does: "build an outpost", "buy a charter".
    #[must_use]
    pub const fn deed(self) -> &'static str {
        match self {
            Self::Citadel => "build a citadel",
            Self::Outpost => "build an outpost",
            Self::Charter => "buy a charter",
            Self::Causeway => "build a causeway",
        }
    }
}

/// Cards missing from `hand` to pay `target`.
#[must_use]
pub fn missing(hand: &Bundle, target: &Bundle) -> u32 {
    Resource::ALL
        .iter()
        .map(|&r| target[r].saturating_sub(hand[r]))
        .sum()
}

/// Cards of `target` that `hand` already covers.
fn covered(hand: &Bundle, target: &Bundle) -> u32 {
    Resource::ALL.iter().map(|&r| hand[r].min(target[r])).sum()
}

/// How close `hand` is to paying for `goals` (the bot's own measure).
///
/// For each goal, its weight (citadel 4, outpost 3, charter 2, causeway 1) times the
/// square of the fraction of its cost covered, plus its weight again once
/// it is fully covered. Squaring rewards finishing one goal over spreading
/// cards thinly, so an offer that raises it brings the goals closer as a
/// whole rather than robbing a nearer goal for a farther one.
#[must_use]
pub fn progress(hand: &Bundle, goals: &[Goal]) -> u64 {
    goals
        .iter()
        .map(|&g| {
            let weight = match g {
                Goal::Citadel => 4,
                Goal::Outpost => 3,
                Goal::Charter => 2,
                Goal::Causeway => 1,
            };
            let c = g.cost();
            let (total, covered) = (u64::from(c.total()), u64::from(covered(hand, &c)));
            let complete = if covered == total { 100 * weight } else { 0 };
            weight * 100 * covered * covered / (total * total) + complete
        })
        .sum()
}

/// What the table knows of whether a partner can pay what is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pay {
    /// The table knows they hold it (its lows cover it).
    Surely,
    /// They may hold it (the highs cover it, the lows do not).
    Maybe,
    /// They surely do not hold it (the highs do not cover it).
    Cannot,
}

/// Another player, as the whole table sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partner {
    /// The seat.
    pub player: PlayerId,
    /// Their name.
    pub name: String,
    /// Whether a bot plays the seat.
    pub bot: bool,
    /// How many cards they hold (public).
    pub cards: u32,
    /// What the table knows of their hand (public).
    pub known: Knowledge,
    /// What their buildings yield of each resource, in pips per 36 rolls,
    /// indexed by [`Resource::index`] (the board is public).
    pub yields: [u32; 5],
    /// Offers made to them this turn.
    pub asked: u32,
    /// The offers they declined this turn, as `(give, get)` from the
    /// proposer's side.
    pub declined: Vec<(Bundle, Bundle)>,
}

impl Partner {
    /// A partner with nothing known but their card count (for tests and
    /// for a seat the table has never seen a card of).
    #[must_use]
    pub fn unseen(player: PlayerId, name: &str, cards: u32) -> Self {
        Self {
            player,
            name: name.to_string(),
            bot: true,
            cards,
            known: Knowledge::vague(cards),
            yields: [0; 5],
            asked: 0,
            declined: Vec::new(),
        }
    }

    /// Whether they can pay `get`, as far as the table knows.
    #[must_use]
    pub fn pay(&self, get: &Bundle) -> Pay {
        if get.total() > self.cards || !self.known.may_cover(get) {
            Pay::Cannot
        } else if self.known.surely_covers(get) {
            Pay::Surely
        } else {
            Pay::Maybe
        }
    }

    /// Whether their buildings yield every resource in `get`.
    #[must_use]
    pub fn yields_all(&self, get: &Bundle) -> bool {
        get.iter().all(|(r, _)| self.yields[r.index()] > 0)
    }

    /// Whether they declined this turn an offer at least as good for them
    /// as `give` for `get`: one that gave them as much of every resource
    /// and asked no more. (A bot's answer only gets worse as it receives
    /// less or pays more, so it would decline this one too.)
    #[must_use]
    pub fn declined_already(&self, give: &Bundle, get: &Bundle) -> bool {
        self.declined
            .iter()
            .any(|(g, a)| g.covers(give) && get.covers(a))
    }

    /// Why they cannot pay `get`, if the table knows they cannot.
    #[must_use]
    pub fn cannot_pay(&self, get: &Bundle) -> Option<String> {
        if self.pay(get) != Pay::Cannot {
            return None;
        }
        if get.total() > self.cards {
            return Some(format!(
                "{} holds only {}, so cannot pay {}.",
                self.name,
                cards(self.cards),
                text::bundle(get)
            ));
        }
        let short: Vec<String> = get
            .iter()
            .filter(|&(r, k)| self.known.high[r] < k)
            .map(|(r, _)| match self.known.high[r] {
                0 => format!("no {r}"),
                h => format!("at most {h} {r}"),
            })
            .collect();
        Some(format!(
            "{} cannot pay {}: the table knows they hold {}.",
            self.name,
            text::bundle(get),
            short.join(" and ")
        ))
    }

    /// What the table knows of their hand, in words: "surely 2 grain, 1
    /// clay; may hold more grain, timber", "known card for card: 2 salt",
    /// "no cards".
    #[must_use]
    pub fn knowledge_line(&self) -> String {
        if self.cards == 0 {
            return "no cards".to_string();
        }
        if self.known.is_exact() {
            return format!("known card for card: {}", text::bundle(&self.known.low));
        }
        let maybe: Vec<String> = Resource::ALL
            .into_iter()
            .filter(|&r| self.known.high[r] > self.known.low[r])
            .map(|r| {
                if self.known.low[r] > 0 {
                    format!("more {r}")
                } else {
                    r.name().to_string()
                }
            })
            .collect();
        let may = if maybe.len() == Resource::ALL.len() {
            "may hold any resource".to_string()
        } else {
            format!("may hold {}", maybe.join(", "))
        };
        if self.known.low.is_empty() {
            format!("nothing seen for sure; {may}")
        } else {
            format!("surely {}; {may}", text::bundle(&self.known.low))
        }
    }

    /// What happened with them this turn, if anything: "asked once this
    /// turn · declined 1 clay for 1 grain".
    #[must_use]
    pub fn turn_line(&self) -> Option<String> {
        if self.asked == 0 {
            return None;
        }
        let asked = match self.asked {
            1 => "asked once this turn".to_string(),
            n => format!("asked {n} times this turn"),
        };
        let declined: Vec<String> = self
            .declined
            .iter()
            .map(|(g, a)| format!("declined {} for {}", text::bundle(g), text::bundle(a)))
            .collect();
        Some(if declined.is_empty() {
            asked
        } else {
            format!("{asked} · {}", declined.join(" · "))
        })
    }
}

/// "1 card", "3 cards".
fn cards(n: u32) -> String {
    format!("{n} card{}", if n == 1 { "" } else { "s" })
}

/// A suggested offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idea {
    /// The goal it brings closer.
    pub goal: Goal,
    /// Whom to ask.
    pub with: PlayerId,
    /// What the proposer gives.
    pub give: Bundle,
    /// What the proposer asks for.
    pub get: Bundle,
    /// Whether the partner surely or only maybe holds `get`.
    pub pay: Pay,
    /// Whether, as far as the table can tell, the partner may accept.
    pub welcome: bool,
    /// Why: "for an outpost · Rook surely holds 1 grain".
    pub reason: String,
}

impl Idea {
    /// The terms, with the partner's name: "1 clay for 1 grain from Rook".
    #[must_use]
    pub fn terms(&self, partner: &str) -> String {
        format!(
            "{} for {} from {partner}",
            text::bundle(&self.give),
            text::bundle(&self.get)
        )
    }
}

/// Offers towards `target`, best first, as `(give, get)`.
///
/// One card `target` lacks for one spare card (one it does not need), then
/// for two spare cards, then, when it lacks exactly two cards, both of them
/// for two spare cards. Resources go in [`Resource::ALL`] order, so the list is
/// deterministic. Empty when nothing is lacking or nothing is spare.
#[must_use]
pub fn candidates(hand: &Bundle, target: &Bundle) -> Vec<(Bundle, Bundle)> {
    let lacking: Vec<Resource> = Resource::ALL
        .into_iter()
        .filter(|&r| hand[r] < target[r])
        .collect();
    let spare = |r: Resource| hand[r].saturating_sub(target[r]);
    let spares: Vec<Resource> = Resource::ALL
        .into_iter()
        .filter(|&r| spare(r) > 0)
        .collect();
    let pairs = || {
        let mut out = Vec::new();
        for (i, &a) in spares.iter().enumerate() {
            if spare(a) >= 2 {
                out.push(Bundle::of(a, 2));
            }
            for &b in &spares[i + 1..] {
                out.push(Bundle::from_pairs(&[(a, 1), (b, 1)]));
            }
        }
        out
    };
    let mut out = Vec::new();
    for &want in &lacking {
        let get = Bundle::of(want, 1);
        out.extend(spares.iter().map(|&r| (Bundle::of(r, 1), get)));
    }
    for &want in &lacking {
        let get = Bundle::of(want, 1);
        out.extend(pairs().into_iter().map(|give| (give, get)));
    }
    let all_lacking = Bundle(Resource::ALL.map(|r| target[r].saturating_sub(hand[r])));
    if all_lacking.total() == 2 {
        out.extend(pairs().into_iter().map(|give| (give, all_lacking)));
    }
    out
}

/// The partner best placed to accept `give` for `get`, judged only from
/// public information, and whether they surely or maybe hold `get`.
///
/// Nobody who surely cannot pay is asked, nor anyone who only may hold
/// `get` unless their buildings yield all of it, nor anyone who declined
/// this turn an offer at least as good for them. Then partners who may
/// welcome it come first, then those not asked yet this turn, those who
/// surely hold `get`, those whose buildings yield none of what is given,
/// those whose buildings yield most of what is asked, and the lower seat.
fn best_partner<'a>(
    partners: &'a [Partner],
    give: &Bundle,
    get: &Bundle,
    welcome: &dyn Fn(&Partner, &Bundle, &Bundle) -> bool,
) -> Option<(&'a Partner, Pay, bool)> {
    partners
        .iter()
        .filter_map(|p| {
            let pay = p.pay(get);
            if pay == Pay::Cannot
                || (pay == Pay::Maybe && !p.yields_all(get))
                || p.declined_already(give, get)
            {
                return None;
            }
            let welcome = welcome(p, give, get);
            let makes_given = give.iter().any(|(r, _)| p.yields[r.index()] > 0);
            let asked_yield: u32 = get.iter().map(|(r, _)| p.yields[r.index()]).sum();
            Some((
                (
                    !welcome,
                    p.asked > 0,
                    pay,
                    makes_given,
                    std::cmp::Reverse(asked_yield),
                    p.player,
                ),
                p,
                pay,
                welcome,
            ))
        })
        .min_by_key(|(key, ..)| *key)
        .map(|(_, p, pay, welcome)| (p, pay, welcome))
}

/// Ideas for offers, best first, at most [`IDEAS_SHOWN`].
///
/// For every goal in `goals` (the ones the proposer can pursue, most
/// valuable first) that `hand` is one or two cards short of, each of
/// [`candidates`] that raises the proposer's [`progress`] (so it never
/// gives away a nearer goal for a farther one) is matched with its best
/// partner (see `best_partner`):
/// `welcome` says whether a partner may accept an offer as far as the
/// table can tell. Ideas a partner may welcome come first, then by goal,
/// then those whose partner surely holds what is asked, smaller offers,
/// and offers that give away fewer cards other goals need. An offer is
/// suggested once, for its most valuable goal.
#[must_use]
pub fn ideas(
    hand: &Bundle,
    goals: &[Goal],
    partners: &[Partner],
    welcome: &dyn Fn(&Partner, &Bundle, &Bundle) -> bool,
) -> Vec<Idea> {
    let mut found = Vec::new();
    let now = progress(hand, goals);
    for (rank, &goal) in goals.iter().enumerate() {
        let target = goal.cost();
        if !(1..=2).contains(&missing(hand, &target)) {
            continue;
        }
        for (order, (give, get)) in candidates(hand, &target).into_iter().enumerate() {
            let Some(after) = hand.checked_sub(&give).and_then(|h| h.checked_add(&get)) else {
                continue;
            };
            if progress(&after, goals) <= now {
                continue;
            }
            let Some((p, pay, welcome)) = best_partner(partners, &give, &get, welcome) else {
                continue;
            };
            let hurts = goals
                .iter()
                .filter(|g| covered(&after, &g.cost()) < covered(hand, &g.cost()))
                .count();
            let holds = match pay {
                Pay::Surely => format!("{} surely holds {}", p.name, text::bundle(&get)),
                _ => format!(
                    "{} may hold {}; their buildings yield it",
                    p.name,
                    get.iter()
                        .map(|(r, _)| r.name())
                        .collect::<Vec<_>>()
                        .join(" and ")
                ),
            };
            let doubt = if welcome {
                ""
            } else {
                " · they may well decline"
            };
            let key = (!welcome, rank, pay, give.total(), hurts, order);
            found.push((
                key,
                Idea {
                    goal,
                    with: p.player,
                    give,
                    get,
                    pay,
                    welcome,
                    reason: format!("for {} · {holds}{doubt}", goal.named()),
                },
            ));
        }
    }
    found.sort_by_key(|(key, _)| *key);
    let mut out: Vec<Idea> = Vec::new();
    for (_, idea) in found {
        if out.len() == IDEAS_SHOWN {
            break;
        }
        if !out.iter().any(|o| o.give == idea.give && o.get == idea.get) {
            out.push(idea);
        }
    }
    out
}

/// How a line of the preview reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Good news for the proposer.
    Good,
    /// A warning.
    Bad,
    /// Neither.
    Plain,
}

/// One line of the preview of an offer being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// How it reads.
    pub tone: Tone,
    /// The words.
    pub text: String,
}

impl Note {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
        }
    }
}

/// What giving `give` for `get` does for a proposer holding `hand`.
///
/// The notes say, of the proposer's `goals`, which one the offer pays for
/// ("Then you can build an outpost.") or else which it brings nearest
/// ("Brings a charter within 1 card."), the most valuable goal whose cards
/// it gives away ("Gives away the clay your causeway needs."), whether
/// `partner` surely, maybe or cannot pay, and, when `welcome` is
/// `Some(false)`, that they would decline as far as the table can tell.
#[must_use]
pub fn preview(
    hand: &Bundle,
    goals: &[Goal],
    give: &Bundle,
    get: &Bundle,
    partner: Option<&Partner>,
    welcome: Option<bool>,
) -> Vec<Note> {
    let mut notes = Vec::new();
    if give.is_empty() && get.is_empty() {
        return notes;
    }
    let after = Bundle(Resource::ALL.map(|r| hand[r].saturating_sub(give[r]) + get[r]));
    let short = |h: &Bundle, g: Goal| missing(h, &g.cost());
    if let Some(g) = goals
        .iter()
        .find(|&&g| short(hand, g) > 0 && short(&after, g) == 0)
    {
        notes.push(Note::new(Tone::Good, format!("Then you can {}.", g.deed())));
    } else if let Some(g) = goals
        .iter()
        .filter(|&&g| short(&after, g) < short(hand, g))
        .min_by_key(|&&g| short(&after, g))
    {
        notes.push(Note::new(
            Tone::Good,
            format!("Brings {} within {}.", g.named(), cards(short(&after, *g))),
        ));
    }
    if let Some((g, lost)) = goals.iter().find_map(|&g| {
        let c = g.cost();
        let lost: Vec<&str> = give
            .iter()
            .filter(|&(r, _)| after[r] < c[r] && hand[r] > after[r])
            .map(|(r, _)| r.name())
            .collect();
        (!lost.is_empty()).then_some((g, lost))
    }) {
        notes.push(Note::new(
            Tone::Bad,
            format!(
                "Gives away the {} your {} needs.",
                lost.join(" and "),
                g.name()
            ),
        ));
    }
    if notes.is_empty() && !give.is_empty() && !get.is_empty() {
        notes.push(Note::new(Tone::Plain, "Brings none of your builds closer."));
    }
    let Some(p) = partner.filter(|_| !get.is_empty()) else {
        return notes;
    };
    match p.pay(get) {
        Pay::Surely => notes.push(Note::new(
            Tone::Good,
            format!("{} surely holds {}.", p.name, text::bundle(get)),
        )),
        Pay::Maybe => {
            let ranges: Vec<String> = get
                .iter()
                .map(|(r, _)| {
                    let (low, high) = p.known.bounds(r);
                    if low == high {
                        format!("{low} {r}")
                    } else {
                        format!("{low}–{high} {r}")
                    }
                })
                .collect();
            notes.push(Note::new(
                Tone::Plain,
                format!(
                    "{} may hold it: the table knows they hold {}.",
                    p.name,
                    ranges.join(" and ")
                ),
            ));
        }
        Pay::Cannot => {
            if let Some(why) = p.cannot_pay(get) {
                notes.push(Note::new(Tone::Bad, why));
            }
        }
    }
    if welcome == Some(false) && p.pay(get) != Pay::Cannot {
        notes.push(Note::new(
            Tone::Bad,
            format!(
                "As far as the table can tell, {} would decline this offer.",
                p.name
            ),
        ));
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use Resource::{Clay, Copper, Grain, Salt, Timber};

    const ROOK: PlayerId = PlayerId(1);
    const WREN: PlayerId = PlayerId(2);

    fn b(pairs: &[(Resource, u32)]) -> Bundle {
        Bundle::from_pairs(pairs)
    }

    /// Rook: the table saw 2 grain and 1 clay of 4 cards, and Rook's
    /// buildings yield grain and timber.
    fn rook() -> Partner {
        Partner {
            known: Knowledge {
                low: b(&[(Grain, 2), (Clay, 1)]),
                high: b(&[(Grain, 3), (Clay, 2), (Timber, 1), (Salt, 1)]),
            },
            yields: [5, 0, 0, 4, 0],
            ..Partner::unseen(ROOK, "Rook", 4)
        }
    }

    /// Wren: three cards the table never saw; her buildings yield salt and
    /// grain.
    fn wren() -> Partner {
        Partner {
            yields: [0, 0, 3, 6, 0],
            ..Partner::unseen(WREN, "Wren", 3)
        }
    }

    fn anyone(_: &Partner, _: &Bundle, _: &Bundle) -> bool {
        true
    }

    /// An outpost lacks one grain; two copper are spare.
    fn outpost_hand() -> Bundle {
        b(&[(Timber, 1), (Clay, 1), (Salt, 1), (Copper, 2)])
    }

    #[test]
    fn goals_read_as_words_and_cost_what_the_rules_say() {
        assert_eq!(Goal::Outpost.named(), "an outpost");
        assert_eq!(Goal::Citadel.deed(), "build a citadel");
        assert_eq!(Goal::Charter.deed(), "buy a charter");
        assert_eq!(Goal::Causeway.name(), "causeway");
        assert_eq!(Goal::Citadel.cost(), cost::CITADEL);
        assert_eq!(Goal::Charter.cost(), cost::CHARTER);
        assert_eq!(missing(&outpost_hand(), &cost::OUTPOST), 1);
        assert_eq!(missing(&Bundle::EMPTY, &cost::CITADEL), 5);
    }

    #[test]
    fn candidates_ask_for_what_is_lacking_and_give_what_is_spare() {
        let hand = b(&[(Grain, 1), (Copper, 3), (Clay, 2)]);
        let c = candidates(&hand, &cost::CITADEL);
        // Lacks one grain; spare: two clay (copper is all needed).
        assert_eq!(
            c,
            vec![
                (b(&[(Clay, 1)]), b(&[(Grain, 1)])),
                (b(&[(Clay, 2)]), b(&[(Grain, 1)])),
            ]
        );
        let two_short = b(&[(Timber, 1), (Salt, 1), (Copper, 1)]);
        let c = candidates(&two_short, &cost::OUTPOST);
        assert_eq!(c[0], (b(&[(Copper, 1)]), b(&[(Clay, 1)])));
        assert!(c.contains(&(b(&[(Copper, 1)]), b(&[(Clay, 1)]))));
        assert!(c.contains(&(b(&[(Copper, 1)]), b(&[(Grain, 1)]))));
        assert!(
            !c.iter().any(|(give, _)| give[Timber] > 0 || give[Salt] > 0),
            "never gives what the outpost needs"
        );
        assert_eq!(candidates(&Bundle::EMPTY, &cost::OUTPOST), Vec::new());
        assert_eq!(candidates(&cost::OUTPOST, &cost::OUTPOST), Vec::new());
    }

    #[test]
    fn when_two_cards_are_lacking_both_are_asked_for_two_spare_cards() {
        let hand = b(&[(Timber, 1), (Clay, 1), (Copper, 2)]);
        let c = candidates(&hand, &cost::OUTPOST);
        assert_eq!(
            c.last(),
            Some(&(b(&[(Copper, 2)]), b(&[(Salt, 1), (Grain, 1)])))
        );
        let one_short = candidates(&outpost_hand(), &cost::OUTPOST);
        assert!(one_short.iter().all(|(_, get)| get.total() == 1));
    }

    #[test]
    fn an_idea_asks_a_partner_who_surely_holds_the_card() {
        let ideas = ideas(
            &outpost_hand(),
            &[Goal::Outpost],
            &[rook(), wren()],
            &anyone,
        );
        let first = &ideas[0];
        assert_eq!(
            (first.with, first.give, first.get, first.pay),
            (ROOK, b(&[(Copper, 1)]), b(&[(Grain, 1)]), Pay::Surely)
        );
        assert_eq!(first.goal, Goal::Outpost);
        assert_eq!(first.reason, "for an outpost · Rook surely holds 1 grain");
        assert_eq!(first.terms("Rook"), "1 copper for 1 grain from Rook");
        assert_eq!(ideas[1].give, b(&[(Copper, 2)]), "then two for one");
    }

    #[test]
    fn a_partner_who_may_hold_the_card_is_asked_only_if_they_produce_it() {
        // Rook surely holds no copper; Wren may, but builds none of it.
        let hand = b(&[(Grain, 2), (Copper, 2), (Timber, 2)]);
        let none = ideas(&hand, &[Goal::Citadel], &[rook(), wren()], &anyone);
        assert!(none.is_empty(), "{none:?}");
        let copper_wren = Partner {
            yields: [0, 0, 0, 0, 4],
            ..wren()
        };
        let some = ideas(&hand, &[Goal::Citadel], &[rook(), copper_wren], &anyone);
        assert_eq!(some[0].with, WREN);
        assert_eq!(some[0].pay, Pay::Maybe);
        assert_eq!(
            some[0].reason,
            "for a citadel · Wren may hold copper; their buildings yield it"
        );
    }

    #[test]
    fn a_partner_the_table_knows_lacks_the_card_is_never_asked() {
        let broke = Partner {
            known: Knowledge::exact(b(&[(Salt, 3)])),
            yields: [0, 0, 0, 9, 0],
            ..Partner::unseen(ROOK, "Rook", 3)
        };
        assert_eq!(
            ideas(
                &outpost_hand(),
                &[Goal::Outpost],
                std::slice::from_ref(&broke),
                &anyone
            ),
            Vec::new()
        );
        assert_eq!(broke.pay(&b(&[(Grain, 1)])), Pay::Cannot);
        assert_eq!(
            broke.cannot_pay(&b(&[(Grain, 1)])).as_deref(),
            Some("Rook cannot pay 1 grain: the table knows they hold no grain.")
        );
        let two = Partner::unseen(WREN, "Wren", 1);
        assert_eq!(
            two.cannot_pay(&b(&[(Grain, 2)])).as_deref(),
            Some("Wren holds only 1 card, so cannot pay 2 grain.")
        );
        assert_eq!(rook().cannot_pay(&b(&[(Grain, 1)])), None);
        assert_eq!(
            rook().cannot_pay(&b(&[(Clay, 3)])).as_deref(),
            Some("Rook cannot pay 3 clay: the table knows they hold at most 2 clay.")
        );
    }

    #[test]
    fn ideas_a_bot_may_welcome_come_first_and_the_rest_are_marked() {
        let hand = outpost_hand();
        let only_wren = |p: &Partner, _: &Bundle, _: &Bundle| p.player == WREN;
        let grain_wren = Partner {
            known: Knowledge {
                low: b(&[(Grain, 1)]),
                high: Bundle([3; 5]),
            },
            ..wren()
        };
        let list = ideas(&hand, &[Goal::Outpost], &[rook(), grain_wren], &only_wren);
        assert_eq!(list[0].with, WREN, "Rook would decline");
        assert!(list[0].welcome);
        let nobody = |_: &Partner, _: &Bundle, _: &Bundle| false;
        let doubtful = ideas(&hand, &[Goal::Outpost], &[rook()], &nobody);
        assert!(!doubtful[0].welcome);
        assert!(
            doubtful[0].reason.ends_with(" · they may well decline"),
            "{}",
            doubtful[0].reason
        );
    }

    #[test]
    fn ideas_never_repeat_an_offer_declined_this_turn() {
        let hand = outpost_hand();
        let declined = Partner {
            asked: 1,
            declined: vec![(b(&[(Copper, 1)]), b(&[(Grain, 1)]))],
            ..rook()
        };
        assert!(declined.declined_already(&b(&[(Copper, 1)]), &b(&[(Grain, 1)])));
        assert!(
            !declined.declined_already(&b(&[(Copper, 2)]), &b(&[(Grain, 1)])),
            "two copper is a better offer for them"
        );
        let list = ideas(
            &hand,
            &[Goal::Outpost],
            std::slice::from_ref(&declined),
            &anyone,
        );
        assert_eq!(
            (list[0].give, list[0].get),
            (b(&[(Copper, 2)]), b(&[(Grain, 1)]))
        );
        // With a partner not asked yet, the declined offer goes to them.
        let grain_wren = Partner {
            known: Knowledge {
                low: b(&[(Grain, 1)]),
                high: Bundle([3; 5]),
            },
            ..wren()
        };
        let list = ideas(&hand, &[Goal::Outpost], &[declined, grain_wren], &anyone);
        assert_eq!(
            (list[0].with, list[0].give),
            (WREN, b(&[(Copper, 1)])),
            "partners not asked yet come first"
        );
    }

    #[test]
    fn ideas_follow_the_goals_most_valuable_first_and_are_capped() {
        // A citadel lacks one copper and a charter one salt; timber and
        // clay are spare for both.
        let hand = b(&[(Grain, 2), (Copper, 2), (Timber, 2), (Clay, 2)]);
        let rich = Partner {
            known: Knowledge::exact(b(&[(Copper, 2), (Salt, 2)])),
            ..Partner::unseen(ROOK, "Rook", 4)
        };
        let list = ideas(
            &hand,
            &[Goal::Citadel, Goal::Outpost, Goal::Charter, Goal::Causeway],
            &[rich],
            &anyone,
        );
        assert_eq!(list.len(), IDEAS_SHOWN);
        assert_eq!(list[0].goal, Goal::Citadel);
        assert_eq!(list[0].get, b(&[(Copper, 1)]));
        assert!(list.iter().all(|i| i.give.total() <= 2));
        let terms: std::collections::BTreeSet<_> =
            list.iter().map(|i| (i.give.0, i.get.0)).collect();
        assert_eq!(terms.len(), list.len(), "no offer twice");
        assert_eq!(ideas(&hand, &[], &[rook()], &anyone), Vec::new());
        assert_eq!(ideas(&hand, &[Goal::Citadel], &[], &anyone), Vec::new());
    }

    #[test]
    fn progress_prefers_finishing_a_goal_and_weighs_the_valuable_ones_more() {
        let goals = [Goal::Outpost, Goal::Causeway];
        assert_eq!(progress(&Bundle::EMPTY, &goals), 0);
        // A causeway paid for: 100 for its cards and 100 for completing it;
        // half an outpost: 3 * 100 / 4.
        assert_eq!(progress(&b(&[(Timber, 1), (Clay, 1)]), &goals), 75 + 200);
        assert!(
            progress(&cost::CITADEL, &[Goal::Citadel]) > progress(&cost::OUTPOST, &[Goal::Outpost])
        );
    }

    #[test]
    fn no_idea_robs_a_nearer_goal_for_a_farther_one() {
        // One grain from an outpost, with a causeway paid for: trading
        // the timber or clay away for a charter's copper sets the hand
        // back, so it is never suggested (though both charter cards are
        // missing and timber and clay are spare for a charter).
        let hand = b(&[(Timber, 1), (Clay, 1), (Salt, 1)]);
        let goals = [Goal::Outpost, Goal::Charter, Goal::Causeway];
        let rich = Partner {
            known: Knowledge::exact(b(&[(Copper, 2), (Grain, 2)])),
            ..Partner::unseen(ROOK, "Rook", 4)
        };
        let list = ideas(&hand, &goals, std::slice::from_ref(&rich), &anyone);
        assert!(
            list.iter().all(|i| progress(
                &hand
                    .checked_sub(&i.give)
                    .unwrap()
                    .checked_add(&i.get)
                    .unwrap(),
                &goals
            ) > progress(&hand, &goals)),
            "{list:?}"
        );
        assert!(!list.iter().any(|i| i.get == b(&[(Copper, 1)])), "{list:?}");
    }

    #[test]
    fn the_knowledge_line_says_what_is_sure_and_what_may_be() {
        assert_eq!(
            rook().knowledge_line(),
            "surely 1 clay, 2 grain; may hold timber, more clay, salt, more grain"
        );
        assert_eq!(
            wren().knowledge_line(),
            "nothing seen for sure; may hold any resource"
        );
        let known = Partner {
            known: Knowledge::exact(b(&[(Salt, 2)])),
            ..Partner::unseen(ROOK, "Rook", 2)
        };
        assert_eq!(known.knowledge_line(), "known card for card: 2 salt");
        assert_eq!(
            Partner::unseen(ROOK, "Rook", 0).knowledge_line(),
            "no cards"
        );
    }

    #[test]
    fn the_turn_line_marks_who_was_asked_and_what_they_declined() {
        assert_eq!(rook().turn_line(), None);
        let asked = Partner { asked: 1, ..rook() };
        assert_eq!(asked.turn_line().as_deref(), Some("asked once this turn"));
        let declined = Partner {
            asked: 2,
            declined: vec![(b(&[(Clay, 1)]), b(&[(Grain, 1)]))],
            ..rook()
        };
        assert_eq!(
            declined.turn_line().as_deref(),
            Some("asked 2 times this turn · declined 1 clay for 1 grain")
        );
    }

    fn texts(notes: &[Note]) -> Vec<(Tone, &str)> {
        notes.iter().map(|n| (n.tone, n.text.as_str())).collect()
    }

    #[test]
    fn the_preview_says_what_the_offer_builds_and_whether_they_can_pay() {
        let notes = preview(
            &outpost_hand(),
            &[Goal::Outpost, Goal::Causeway],
            &b(&[(Copper, 1)]),
            &b(&[(Grain, 1)]),
            Some(&rook()),
            Some(true),
        );
        assert_eq!(
            texts(&notes),
            [
                (Tone::Good, "Then you can build an outpost."),
                (Tone::Good, "Rook surely holds 1 grain."),
            ]
        );
        let notes = preview(
            &outpost_hand(),
            &[Goal::Outpost],
            &b(&[(Copper, 1)]),
            &b(&[(Grain, 1)]),
            Some(&wren()),
            Some(false),
        );
        assert_eq!(
            texts(&notes)[1..],
            [
                (
                    Tone::Plain,
                    "Wren may hold it: the table knows they hold 0–3 grain."
                ),
                (
                    Tone::Bad,
                    "As far as the table can tell, Wren would decline this offer."
                ),
            ]
        );
    }

    #[test]
    fn the_preview_warns_of_cards_a_goal_needs_and_of_partners_who_cannot_pay() {
        let hand = b(&[(Timber, 1), (Clay, 1), (Copper, 1)]);
        let notes = preview(
            &hand,
            &[Goal::Citadel, Goal::Causeway],
            &b(&[(Clay, 1)]),
            &b(&[(Copper, 1)]),
            Some(&rook()),
            None,
        );
        assert_eq!(
            texts(&notes),
            [
                (Tone::Good, "Brings a citadel within 3 cards."),
                (Tone::Bad, "Gives away the clay your causeway needs."),
                (
                    Tone::Bad,
                    "Rook cannot pay 1 copper: the table knows they hold no copper."
                ),
            ]
        );
        let idle = preview(
            &hand,
            &[Goal::Causeway],
            &b(&[(Copper, 1)]),
            &b(&[(Salt, 1)]),
            None,
            None,
        );
        assert_eq!(
            texts(&idle),
            [(Tone::Plain, "Brings none of your builds closer.")]
        );
        // Of the goals it brings closer, the nearest is named.
        let near = preview(
            &b(&[(Timber, 1), (Clay, 1), (Salt, 3)]),
            &[Goal::Citadel, Goal::Charter],
            &b(&[(Salt, 1)]),
            &b(&[(Copper, 1)]),
            None,
            None,
        );
        assert_eq!(
            texts(&near),
            [(Tone::Good, "Brings a charter within 1 card.")]
        );
        assert_eq!(
            preview(&hand, &[], &Bundle::EMPTY, &Bundle::EMPTY, None, None),
            Vec::new()
        );
        let exact = Partner {
            known: Knowledge::exact(b(&[(Salt, 1), (Grain, 1)])),
            ..Partner::unseen(ROOK, "Rook", 2)
        };
        let ask_only = preview(
            &hand,
            &[],
            &Bundle::EMPTY,
            &b(&[(Salt, 1)]),
            Some(&exact),
            None,
        );
        assert_eq!(
            texts(&ask_only),
            [(Tone::Good, "Rook surely holds 1 salt.")]
        );
    }
}
