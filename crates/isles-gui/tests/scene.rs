//! What the board shows, checked on the shapes before anything is painted.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::{Config, Game, Phase, PlayerId, Seat, Terrain};
use isles_gui::geometry::Spot;
use isles_gui::palette;
use isles_gui::scene::{MIN_TEXT, Paint, Role, Scene, Shape, terrain_label};
use isles_gui::table::{Options, Snapshot, Table};
use relvar::InMemoryEngine;

fn table() -> Table<InMemoryEngine> {
    let game = Game::new_in_memory(&Config {
        seed: 9,
        seats: vec![Seat::human("You"), Seat::bot("Rook")],
    })
    .unwrap();
    Table::new(game, Options::default()).unwrap()
}

fn draw(s: &Snapshot, hover: Option<Spot>) -> Scene {
    Scene::draw(s, 1000.0, 900.0, hover)
}

fn texts(scene: &Scene, role: Role) -> Vec<(String, Paint, bool)> {
    scene
        .with_role(role)
        .filter_map(|shape| match shape {
            Shape::Text {
                text, paint, bold, ..
            } => Some((text.clone(), *paint, *bold)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_hex_is_drawn_in_its_terrain_colour_with_its_token() {
    let s = table().snapshot().unwrap();
    let scene = draw(&s, None);
    for hex in &s.board.hexes {
        let fills: Vec<Paint> = scene
            .with_role(Role::Hex(hex.id))
            .filter_map(|shape| match shape {
                Shape::Polygon { fill, points, .. } => {
                    assert_eq!(points.len(), 6);
                    *fill
                }
                _ => None,
            })
            .collect();
        assert_eq!(fills, vec![Paint::solid(palette::terrain(hex.terrain))]);
        let token = texts(&scene, Role::Token(hex.id));
        match hex.token {
            None => assert!(token.is_empty(), "the dunes have no token"),
            Some(n) => {
                let (text, paint, bold) = &token[0];
                assert_eq!(text, &n.to_string());
                let hot = n == 6 || n == 8;
                assert_eq!(*bold, hot);
                assert_eq!(paint.rgb == palette::HOT, hot, "6 and 8 are red");
                let pips = scene
                    .with_role(Role::Token(hex.id))
                    .filter(|shape| matches!(shape, Shape::Circle { outline: None, .. }))
                    .count();
                assert_eq!(pips as u32, isles::board::pips(n));
            }
        }
    }
}

#[test]
fn the_storm_and_the_harbors_are_labelled() {
    let s = table().snapshot().unwrap();
    let scene = draw(&s, None);
    let storm = s.board.storm.unwrap();
    assert_eq!(texts(&scene, Role::Storm(storm))[0].0, "STORM");
    let dunes = s
        .board
        .hexes
        .iter()
        .find(|h| h.terrain == Terrain::Dunes)
        .unwrap();
    assert_eq!(dunes.id, storm, "the storm starts on the dunes");
    let labels = texts(&scene, Role::Harbor);
    assert_eq!(labels.len(), 2 * s.board.harbors.len());
    let any = labels.iter().filter(|(t, _, _)| t == "3:1").count();
    let special = labels.iter().filter(|(t, _, _)| t == "2:1").count();
    assert_eq!(any + special, s.board.harbors.len());
    assert!(any > 0 && special > 0);
    for t in Terrain::ALL {
        assert_ne!(terrain_label(t), "");
    }
}

#[test]
fn highlights_appear_only_where_the_player_may_click() {
    let mut t = table();
    let s = t.snapshot().unwrap();
    let scene = draw(&s, None);
    let highlighted: Vec<Spot> = scene
        .shapes
        .iter()
        .filter_map(|shape| match shape.role() {
            Role::Highlight(spot) => Some(spot),
            _ => None,
        })
        .collect();
    assert_eq!(highlighted.len(), s.clickable.len());
    assert!(highlighted.iter().all(|spot| s.clickable.contains(*spot)));
    // The corner under the mouse is drawn larger.
    let corner = *s.clickable.corners.first().unwrap();
    let radius = |scene: &Scene| {
        scene
            .with_role(Role::Highlight(Spot::Corner(corner)))
            .find_map(|shape| match shape {
                Shape::Circle { radius, .. } => Some(*radius),
                _ => None,
            })
            .unwrap()
    };
    assert!(radius(&draw(&s, Some(Spot::Corner(corner)))) > radius(&scene));
    // After placing the outpost, its sides are highlighted instead.
    t.click(Spot::Corner(corner)).unwrap();
    let s = t.snapshot().unwrap();
    let side = *s.clickable.sides.first().unwrap();
    let hovered = draw(&s, Some(Spot::Side(side)));
    let width = |scene: &Scene| {
        scene
            .with_role(Role::Highlight(Spot::Side(side)))
            .find_map(|shape| match shape {
                Shape::Line { width, .. } => Some(*width),
                _ => None,
            })
            .unwrap()
    };
    assert!(width(&hovered) > width(&draw(&s, None)));
    assert_eq!(
        hovered
            .shapes
            .iter()
            .filter(|shape| matches!(shape.role(), Role::Highlight(Spot::Corner(_))))
            .count(),
        0
    );
}

#[test]
fn pieces_are_drawn_in_their_owners_colours() {
    let mut t = table();
    loop {
        while t.step_bot().unwrap() {}
        let s = t.snapshot().unwrap();
        let spot = match s.phase {
            Phase::SetupOutpost => Spot::Corner(*s.clickable.corners.first().unwrap()),
            Phase::SetupCauseway => Spot::Side(*s.clickable.sides.first().unwrap()),
            _ => break,
        };
        t.click(spot).unwrap();
    }
    let s = t.snapshot().unwrap();
    let scene = draw(&s, None);
    for p in [PlayerId(0), PlayerId(1)] {
        let colours: Vec<u32> = scene
            .with_role(Role::Piece(p))
            .filter_map(|shape| match shape {
                Shape::Polygon { fill: Some(f), .. } => Some(f.rgb),
                Shape::Line { paint, .. } if paint.rgb != palette::OUTLINE => Some(paint.rgb),
                _ => None,
            })
            .collect();
        // Two outposts and two causeways each after the setup.
        assert_eq!(colours.len(), 4, "{p:?}");
        assert!(colours.iter().all(|c| *c == palette::player(p)));
    }
}

#[test]
fn paints_pack_their_opacity() {
    assert_eq!(Paint::solid(0x12_34_56).rgba(), 0x12_34_56_ff);
    assert_eq!(Paint::faded(0x12_34_56, 0.0).rgba(), 0x12_34_56_00);
    assert_eq!(Paint::faded(0xff_ff_ff, 2.0).rgba(), 0xff_ff_ff_ff);
}

/// Regression: in a small window the harbor words shrank to about 4 px.
#[test]
fn every_label_stays_readable_in_a_small_window() {
    let s = table().snapshot().unwrap();
    let scene = Scene::draw(&s, 420.0, 600.0, None);
    let sizes: Vec<f32> = [Role::Harbor, Role::Scenery]
        .into_iter()
        .chain(s.board.hexes.iter().map(|h| Role::Token(h.id)))
        .flat_map(|role| {
            scene
                .with_role(role)
                .filter_map(|shape| match shape {
                    Shape::Text { size, .. } => Some(*size),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert_ne!(sizes.len(), 0, "no labels drawn");
    assert!(sizes.iter().all(|&size| size >= MIN_TEXT), "{sizes:?}");
}
