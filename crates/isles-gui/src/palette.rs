//! The colours of the island, the players and the panels, as `0xRRGGBB`.

use isles::{PlayerId, Resource, Terrain};

use crate::assist::Tone;
use crate::table::TradeNews;

/// The sea around the island.
pub const SEA: u32 = 0x1d_4e_74;
/// A lighter band of shallow water along the coast.
pub const SHALLOWS: u32 = 0x2f_6f_96;
/// The side panel's background.
pub const PANEL: u32 = 0x1b_1f_27;
/// A card in the side panel.
pub const CARD: u32 = 0x25_2b_36;
/// A raised surface: buttons.
pub const BUTTON: u32 = 0x34_3d_4c;
/// A button under the mouse.
pub const BUTTON_HOVER: u32 = 0x47_53_67;
/// A selected or primary button.
pub const ACCENT: u32 = 0xd9_a4_41;
/// A button that cannot be pressed now.
pub const DISABLED: u32 = 0x2a_2f_38;
/// Body text.
pub const TEXT: u32 = 0xe6_e9_ef;
/// Secondary text.
pub const MUTED: u32 = 0x93_9c_ab;
/// Text on an accent background.
pub const ON_ACCENT: u32 = 0x1b_1f_27;
/// Errors.
pub const ERROR: u32 = 0xff_6b_6b;
/// Outlines of hexes and pieces.
pub const OUTLINE: u32 = 0x14_18_1f;
/// Number tokens.
pub const TOKEN: u32 = 0xf4_ea_d0;
/// The numbers rolled most often (6 and 8).
pub const HOT: u32 = 0xc0_23_23;
/// Ordinary token numbers.
pub const TOKEN_TEXT: u32 = 0x2b_2b_2b;
/// Where a player may click.
pub const HIGHLIGHT: u32 = 0xff_f1_76;
/// The storm.
pub const STORM: u32 = 0x2c_2f_3a;
/// Harbor labels.
pub const HARBOR: u32 = 0xf7_f3_e8;
/// Trades between players in the log.
pub const TRADE: u32 = 0x7f_d8_c4;
/// The background of a trade line in the log.
pub const TRADE_BG: u32 = 0x1f_3a_3a;
/// An accepted offer.
pub const ACCEPTED: u32 = 0x6f_cf_7f;

/// The colour of a piece of trade news: an offer waits (accent), was
/// accepted (green) or declined (red).
#[must_use]
pub const fn news(n: TradeNews) -> u32 {
    match n {
        TradeNews::Offered => ACCENT,
        TradeNews::Accepted => ACCEPTED,
        TradeNews::Declined => ERROR,
    }
}

/// The colour of a line of the trade assistant's preview: good news
/// (green), a warning (red) or neither (muted).
#[must_use]
pub const fn tone(t: Tone) -> u32 {
    match t {
        Tone::Good => ACCEPTED,
        Tone::Bad => ERROR,
        Tone::Plain => MUTED,
    }
}

/// The colour of a terrain.
#[must_use]
pub const fn terrain(t: Terrain) -> u32 {
    match t {
        Terrain::Forest => 0x2e_7d_3c,
        Terrain::ClayPit => 0xb0_4a_2f,
        Terrain::Saltmarsh => 0x8e_c3_b3,
        Terrain::Fields => 0xe0_c0_4f,
        Terrain::CopperHills => 0x7f_84_92,
        Terrain::Dunes => 0xe6_d3_a0,
    }
}

/// The colour of a resource (the colour of the terrain producing it).
#[must_use]
pub const fn resource(r: Resource) -> u32 {
    match r {
        Resource::Timber => terrain(Terrain::Forest),
        Resource::Clay => terrain(Terrain::ClayPit),
        Resource::Salt => terrain(Terrain::Saltmarsh),
        Resource::Grain => terrain(Terrain::Fields),
        Resource::Copper => 0xc8_7f_45,
    }
}

/// Text that reads well on a resource's colour.
#[must_use]
pub const fn on_resource(r: Resource) -> u32 {
    match r {
        Resource::Timber | Resource::Clay => TEXT,
        Resource::Salt | Resource::Grain | Resource::Copper => ON_ACCENT,
    }
}

const PLAYERS: [u32; 4] = [0xe0_3e_3e, 0x3f_7c_e8, 0xf2_8c_28, 0xf2_f2_f2];

/// The colour of seat `p` (red, blue, orange, white, as in the terminal game).
#[must_use]
pub const fn player(p: PlayerId) -> u32 {
    PLAYERS[p.0.unsigned_abs() as usize % PLAYERS.len()]
}

/// Mixes `colour` towards white by `amount` (0 to 1).
#[must_use]
pub fn lighten(colour: u32, amount: f32) -> u32 {
    mix(colour, 0xff_ff_ff, amount)
}

/// Mixes `colour` towards black by `amount` (0 to 1).
#[must_use]
pub fn darken(colour: u32, amount: f32) -> u32 {
    mix(colour, 0, amount)
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        ((y - x).mul_add(amount, x).round() as u32).min(0xff) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_terrain_and_seat_has_its_own_colour() {
        let mut seen: Vec<u32> = Terrain::ALL.iter().map(|&t| terrain(t)).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), Terrain::ALL.len());
        let mut unique: Vec<u32> = (0..4).map(|i| player(PlayerId(i))).collect();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 4);
        assert_eq!(player(PlayerId(4)), player(PlayerId(0)));
    }

    #[test]
    fn producing_terrains_share_their_resource_colour() {
        for t in Terrain::ALL {
            if let Some(r) = t.resource()
                && r != Resource::Copper
            {
                assert_eq!(resource(r), terrain(t));
            }
        }
        for r in Resource::ALL {
            assert_ne!(on_resource(r), resource(r));
        }
    }

    #[test]
    fn each_kind_of_trade_news_has_its_own_colour() {
        let all = [
            news(TradeNews::Offered),
            news(TradeNews::Accepted),
            news(TradeNews::Declined),
        ];
        assert!(all[0] != all[1] && all[1] != all[2] && all[0] != all[2]);
        assert_ne!(TRADE, TRADE_BG);
    }

    #[test]
    fn each_tone_of_the_trade_preview_has_its_own_colour() {
        let all = [tone(Tone::Good), tone(Tone::Bad), tone(Tone::Plain)];
        assert!(all[0] != all[1] && all[1] != all[2] && all[0] != all[2]);
    }

    #[test]
    fn mixing_moves_towards_white_or_black() {
        assert_eq!(lighten(0x00_00_00, 1.0), 0xff_ff_ff);
        assert_eq!(darken(0xff_ff_ff, 1.0), 0);
        assert_eq!(lighten(0x10_20_30, 0.0), 0x10_20_30);
        assert_eq!(darken(0x80_80_80, 0.5), 0x40_40_40);
        assert_eq!(lighten(0x12_34_56, 7.0), 0xff_ff_ff);
    }
}
