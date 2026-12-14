//! Engine hot paths: the production query, listing the main phase's moves,
//! applying one move, and a stretch of random play.
//!
//! Setup (building games and positions) runs in `iter_batched`'s setup
//! closure, so only the operation itself is measured.

// Benchmarks are test code: a failed setup should stop the run loudly.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[path = "../tests/rules_support/mod.rs"]
mod rules_support;

use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use isles::Action;
use isles::rng::Rng;
use rules_support::{G, Geo, P0, P1, Scenario, new_game, play_setup, plenty};

const SEED: u64 = 7;

/// A mid-game position: three players with outposts, citadels, causeways
/// and cards, player 0 in the main phase.
fn mid_game() -> Scenario {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let avoid = c.iter().copied().collect();
    let spots = geo.spread(6, &avoid);
    Scenario::new(SEED, 3)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..4])
        .citadel(spots[0], P0)
        .outpost(spots[1], P1)
        .citadel(spots[2], P1)
        .outpost(spots[3], rules_support::P2)
        .outpost(spots[4], rules_support::P2)
        .hand(P0, plenty(3))
        .hand(P1, plenty(2))
        .held(isles::CharterKind::Warden, P0, 1)
        .held(isles::CharterKind::Bounty, P0, 1)
}

fn after_setup() -> G {
    let mut game = new_game(SEED, 4);
    play_setup(&mut game);
    game
}

fn production(c: &mut Criterion) {
    let game = after_setup();
    c.bench_function("production query (all rolls)", |b| {
        b.iter_batched(
            || (),
            |()| {
                for sum in (2..=12).filter(|&s| s != 7) {
                    black_box(game.production(black_box(sum)).unwrap());
                }
            },
            BatchSize::SmallInput,
        );
    });
}

fn legal_actions_main(c: &mut Criterion) {
    let game = mid_game().build();
    c.bench_function("legal_actions in the main phase", |b| {
        b.iter_batched(
            || (),
            |()| black_box(game.legal_actions(P0).unwrap()),
            BatchSize::SmallInput,
        );
    });
}

fn apply_move(c: &mut Criterion) {
    let geo = Geo::new(SEED);
    let corners = geo.centre().corners;
    let causeway = Action::BuildCauseway(geo.edge(corners[3], corners[4]));
    c.bench_function("apply a causeway", |b| {
        b.iter_batched(
            || mid_game().build(),
            |mut game| {
                black_box(game.apply(P0, &causeway).unwrap());
                game
            },
            BatchSize::LargeInput,
        );
    });
    c.bench_function("apply an outpost", |b| {
        b.iter_batched(
            || mid_game().build(),
            |mut game| {
                black_box(game.apply(P0, &Action::BuildOutpost(corners[2])).unwrap());
                game
            },
            BatchSize::LargeInput,
        );
    });
}

const MOVES: usize = 200;

fn random_game(c: &mut Criterion) {
    let mut group = c.benchmark_group("random play");
    group.sample_size(10);
    group.bench_function(format!("{MOVES} moves, 4 seats"), |b| {
        b.iter_batched(
            || (new_game(SEED, 4), Rng::new(SEED)),
            |(mut game, mut rng)| {
                for _ in 0..MOVES {
                    let Some(&p) = game.awaiting().unwrap().first() else {
                        break;
                    };
                    let actions = game.legal_actions(p).unwrap();
                    let a = &actions[rng.below(actions.len() as u64) as usize];
                    game.apply(p, a).unwrap();
                }
                game
            },
            BatchSize::PerIteration,
        );
    });
    group.finish();
}

criterion_group!(
    benches,
    production,
    legal_actions_main,
    apply_move,
    random_game
);
criterion_main!(benches);
