//! The words the window shows: hints, scores, costs and charter texts.
//!
//! Event wording comes from the terminal game (`isles_cli::render`), so
//! both interfaces tell a game the same way ("You collect 1 clay", "Rook
//! raided a card from you").

use isles::{Award, Bundle, CharterKind, Phase, Resource, Score};

use crate::moves::Moves;

/// A bundle in words: "2 clay, 1 salt", or "nothing".
#[must_use]
pub fn bundle(b: &Bundle) -> String {
    if b.is_empty() {
        return "nothing".to_string();
    }
    b.iter()
        .map(|(r, k)| format!("{k} {r}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A cost in short form: "1 timber + 1 clay".
#[must_use]
pub fn cost(b: &Bundle) -> String {
    b.iter()
        .map(|(r, k)| format!("{k} {r}"))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The dice: "3 + 4 = 7", or "not rolled".
#[must_use]
pub fn dice(dice: Option<(u32, u32)>) -> String {
    dice.map_or_else(
        || "not rolled yet".to_string(),
        |(a, b)| format!("{a} + {b} = {}", a + b),
    )
}

/// A player's points as the viewer may see them.
///
/// The full total for the player at the keyboard (or when everything is
/// revealed), marked `*` when it includes monuments; otherwise the public
/// points and a `+`, as the player may hold hidden monuments.
#[must_use]
pub fn points(score: &Score, full: bool) -> String {
    if full {
        let mark = if score.monuments > 0 { "*" } else { "" };
        format!("{}{mark}", score.total_points())
    } else {
        format!("{}+", score.public_points())
    }
}

/// The game-over headline: the winner, in the second person for a player
/// called "You", and their final points, with any monuments named (not
/// marked with the scores table's `*`).
#[must_use]
pub fn winner_banner(name: &str, score: &Score) -> String {
    let verb = if name == "You" { "win" } else { "wins" };
    let monuments = match score.monuments {
        0 => String::new(),
        1 => ", 1 of them a monument".to_string(),
        m => format!(", {m} of them monuments"),
    };
    format!(
        "{name} {verb} with {} points{monuments}!",
        score.total_points()
    )
}

/// What an award is for.
#[must_use]
pub const fn award_rule(award: Award) -> &'static str {
    match award {
        Award::GrandCauseway => "longest causeway, at least 5",
        Award::WardensBanner => "most wardens played, at least 3",
    }
}

/// What a charter does.
#[must_use]
pub const fn charter_effect(kind: CharterKind) -> &'static str {
    match kind {
        CharterKind::Warden => "move the storm and raid",
        CharterKind::Surveyor => "two free causeways",
        CharterKind::Bounty => "take two resources from the bank",
        CharterKind::Decree => "everyone gives you all of one resource",
        CharterKind::Monument => "1 hidden point",
    }
}

/// A resource name with a capital letter, for buttons.
#[must_use]
pub fn title(r: Resource) -> String {
    sentence(r.name())
}

/// `text` with a capital first letter.
#[must_use]
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// What the player at the keyboard should do now.
#[must_use]
pub fn hint(phase: Phase, moves: &Moves, free_causeways: u32, charter_played: bool) -> String {
    match phase {
        Phase::SetupOutpost => "Place a free outpost: click a highlighted corner.".to_string(),
        Phase::SetupCauseway => {
            "Place a free causeway touching it: click a highlighted side.".to_string()
        }
        Phase::Roll
            if charter_played
                || (!moves.warden
                    && !moves.surveyor
                    && moves.bounties.is_empty()
                    && moves.decrees.is_empty()) =>
        {
            "Roll the dice.".to_string()
        }
        Phase::Roll => "Roll the dice, or play a charter first.".to_string(),
        Phase::Discard => format!(
            "A 7! You hold too many cards: pick {} to discard.",
            moves.discard_size()
        ),
        Phase::MoveStorm => {
            "Move the storm: click a highlighted hex (then pick whom to raid).".to_string()
        }
        Phase::Main => {
            "Build, buy, play a charter, trade with the bank or offer a player a trade, \
             then end your turn."
                .to_string()
        }
        Phase::FreeCauseways => format!(
            "Place {free_causeways} free causeway{}: click a highlighted side.",
            if free_causeways == 1 { "" } else { "s" }
        ),
        _ if moves.other.is_empty() => "Wait for the other players.".to_string(),
        _ => "Choose a move below.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use isles::{Action, PlayerId};

    fn score(monuments: u32) -> Score {
        Score {
            player: PlayerId(0),
            outposts: 2,
            citadels: 1,
            causeways: 4,
            monuments,
            awards: 0,
            wardens: 0,
            charters: monuments,
            cards: 3,
            longest_causeway: 2,
        }
    }

    #[test]
    fn bundles_costs_and_dice_read_naturally() {
        assert_eq!(bundle(&Bundle::EMPTY), "nothing");
        assert_eq!(
            bundle(&Bundle::from_pairs(&[
                (Resource::Clay, 2),
                (Resource::Salt, 1)
            ])),
            "2 clay, 1 salt"
        );
        assert_eq!(cost(&isles::cost::CAUSEWAY), "1 timber + 1 clay");
        assert_eq!(dice(None), "not rolled yet");
        assert_eq!(dice(Some((3, 4))), "3 + 4 = 7");
        assert_eq!(title(Resource::Copper), "Copper");
        assert_eq!(sentence("accept the offer"), "Accept the offer");
        assert_eq!(sentence(""), "");
    }

    #[test]
    fn hidden_points_are_marked() {
        assert_eq!(points(&score(1), true), "5*");
        assert_eq!(points(&score(0), true), "4");
        assert_eq!(points(&score(1), false), "4+");
    }

    /// Regression: the banner read "You wins with 10 points!" and leaked
    /// the scores table's `*` ("Finch wins with 10* points!").
    #[test]
    fn the_winner_banner_reads_as_a_sentence() {
        assert_eq!(winner_banner("You", &score(0)), "You win with 4 points!");
        assert_eq!(
            winner_banner("Finch", &score(1)),
            "Finch wins with 5 points, 1 of them a monument!"
        );
        assert_eq!(
            winner_banner("Finch", &score(2)),
            "Finch wins with 6 points, 2 of them monuments!"
        );
    }

    #[test]
    fn every_award_and_charter_is_explained() {
        for a in Award::ALL {
            assert_ne!(award_rule(a), "");
        }
        for k in CharterKind::ALL {
            assert_ne!(charter_effect(k), "");
        }
    }

    #[test]
    fn hints_follow_the_phase() {
        let none = Moves::default();
        let with_warden = Moves::sort(&[Action::Roll, Action::PlayWarden]);
        let discard = Moves::sort(&[Action::Discard(Bundle::of(Resource::Clay, 4))]);
        assert!(hint(Phase::SetupOutpost, &none, 0, false).contains("corner"));
        assert!(hint(Phase::SetupCauseway, &none, 0, false).contains("side"));
        assert_eq!(hint(Phase::Roll, &none, 0, false), "Roll the dice.");
        assert!(hint(Phase::Roll, &with_warden, 0, false).contains("charter"));
        assert_eq!(hint(Phase::Roll, &with_warden, 0, true), "Roll the dice.");
        assert!(hint(Phase::Discard, &discard, 0, false).contains("pick 4"));
        assert!(hint(Phase::MoveStorm, &none, 0, false).contains("storm"));
        assert!(hint(Phase::Main, &none, 0, false).contains("end your turn"));
        assert!(hint(Phase::Main, &none, 0, false).contains("offer a player a trade"));
        assert!(hint(Phase::FreeCauseways, &none, 1, false).contains("1 free causeway:"));
        assert!(hint(Phase::FreeCauseways, &none, 2, false).contains("2 free causeways"));
        assert!(hint(Phase::Over, &none, 0, false).contains("Wait"));
    }
}
