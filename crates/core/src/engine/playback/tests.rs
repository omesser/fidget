//! Chases started through playback's own `play`, and the animation
//! `animation_for` picks.
use super::*;
use crate::engine::destination::{Distance, Extent, MoveRequest};
use crate::engine::tests::*;
use crate::engine::{Direction, Frame, Verb, ARRIVAL_THRESHOLD, CHASE_TIMEOUT_MS, WALK_SPEED};

/// Menu during a chase behaves like Poke during a walk: the chase is
/// interrupted (aborted), but the sprite's current velocity persists.
#[test]
fn a_menu_during_a_chase_aborts_the_chase() {
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    settle(&mut engine, &a_long_perch());
    engine.play(&[Primitive::Chase], AnimationSource::LocalDirector);

    let chasing = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: 500.0,
            y: engine.position.y,
        },
        ..a_long_perch()
    });
    assert_eq!(chasing.animation, "walk", "chase is under way");
    assert!(
        chasing.velocity.x.abs() > 0.0,
        "sprite is moving toward cursor"
    );

    let menu_opened = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: 500.0,
            y: engine.position.y,
        },
        verbs: vec![Verb::Menu],
        ..a_long_perch()
    });
    assert!(
        engine.on_screen() != Some(Primitive::Chase),
        "chase is aborted by Menu"
    );
    assert!(
        menu_opened.velocity.x.abs() > 0.0,
        "but velocity persists like during walk interrupt"
    );
}

#[test]
fn a_move_ends_the_chase_it_interrupts() {
    let mut engine = a_resting_sprite();
    let sprite_x = engine.position.x;
    engine.play(&[Primitive::Chase], AnimationSource::LocalDirector);
    engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x + 300.0,
            y: engine.position.y,
        },
        ..snapshot(100)
    });

    let heading = Extent::Distance(Distance::new(200.0).unwrap());
    engine
        .start_move(
            MoveRequest::Along {
                heading: Direction::Left,
                extent: heading,
            },
            AnimationSource::AiMcp,
        )
        .expect("a grounded sprite takes a move");

    assert!(engine.playing.is_empty(), "{:?}", engine.playing);
}

#[test]
fn chase_times_out_if_cursor_escapes() {
    let mut engine = a_resting_sprite();
    let sprite_x = engine.position.x;

    engine.play(&[Primitive::Chase], AnimationSource::LocalDirector);

    // Chase a cursor that keeps escaping (moving away).
    let mut cursor_x = sprite_x + 300.0;
    let mut ticks = 0;
    while ticks < (CHASE_TIMEOUT_MS / 100) + 5 {
        let _frame = engine.tick(&WorldSnapshot {
            cursor: Point {
                x: cursor_x,
                y: engine.position.y,
            },
            ..snapshot(100)
        });
        // Stays ahead so arrival never fires: the timeout is under test.
        cursor_x += 50.0;
        ticks += 1;

        if ticks > (CHASE_TIMEOUT_MS / 100) && engine.on_screen() != Some(Primitive::Chase) {
            return;
        }
    }
    panic!("Chase did not time out as expected");
}

#[test]
fn chase_aborts_on_any_verb() {
    let mut engine = a_resting_sprite();
    engine.play(&[Primitive::Chase], AnimationSource::LocalDirector);

    let poked = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        cursor: Point {
            x: engine.position.x + 200.0,
            y: engine.position.y,
        },
        ..snapshot(16)
    });

    assert_eq!(
        poked.animation, "react",
        "Poke aborts chase and plays react"
    );
    assert!(
        engine.on_screen() != Some(Primitive::Chase),
        "chase is no longer playing"
    );
}

/// A Poke stops the stroll. Reacting while carrying on walking read as
/// something that happened to the animation rather than to the character,
/// so the sprite stands for a beat and only then may move.
#[test]
fn a_poke_mid_stroll_stops_the_walk_for_a_beat() {
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    settle(&mut engine, &a_long_perch());
    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..a_long_perch()
    });
    let under_way = engine.tick(&a_long_perch());
    assert_eq!(under_way.velocity.x, WALK_SPEED);

    let poked = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..a_long_perch()
    });
    assert_eq!(poked.animation, "react");
    assert_eq!(poked.velocity.x, 0.0, "the click stops the feet");

    let held: Vec<Frame> = (0..24).map(|_| engine.tick(&a_long_perch())).collect();
    assert!(
        held.iter()
            .all(|frame| frame.position.x == poked.position.x),
        "it stays put through the cooldown: {held:?}"
    );
    assert_eq!(
        held.last().unwrap().animation,
        animation_for(State::Perched),
        "and rests the way a perched sprite does once the reaction is over"
    );
}

#[test]
fn chase_walks_toward_cursor_and_swats_on_arrival() {
    let mut engine = a_resting_sprite();
    let sprite_x = engine.position.x;

    // Start chase with cursor close by (just outside arrival threshold), so
    // the first tick is pursuit and not a swat.
    engine.play(&[Primitive::Chase], AnimationSource::LocalDirector);

    let chasing = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x + ARRIVAL_THRESHOLD + 10.0,
            y: engine.position.y,
        },
        ..snapshot(100)
    });
    assert_eq!(chasing.animation, "walk", "chase uses walk art");
    assert_eq!(chasing.facing, 1.0, "faces toward cursor");

    for _ in 0..20 {
        let frame = engine.tick(&WorldSnapshot {
            cursor: Point {
                x: sprite_x + 50.0, // Fixed target within walking distance
                y: engine.position.y,
            },
            ..snapshot(100)
        });

        if frame.animation == "react" {
            return;
        }
    }

    panic!(
        "Chase did not swat on arrival. Sprite position: {}, cursor at: {}",
        engine.position.x,
        sprite_x + 50.0
    );
}

/// The swat ends a Chase, so it is that Chase's: the source is captured
/// before the stop drops the owner. A timeout swats nothing.
#[test]
fn a_chase_that_arrives_swats_for_whoever_started_it_and_a_timeout_does_not() {
    for source in [AnimationSource::AiMcp, AnimationSource::LocalDirector] {
        let mut engine = a_resting_sprite();
        let feet = engine.feet();
        engine.play(&[Primitive::Chase], source);
        let arrived = engine.tick(&WorldSnapshot {
            cursor: feet,
            ..snapshot(100)
        });
        assert_eq!(
            (arrived.animation, arrived.animation_source),
            ("react", source)
        );
    }

    let mut engine = a_resting_sprite();
    let feet = engine.feet();
    engine.play(&[Primitive::Chase], AnimationSource::AiMcp);
    let away = WorldSnapshot {
        cursor: Point {
            x: feet.x + 600.0,
            y: feet.y,
        },
        elapsed_ms: CHASE_TIMEOUT_MS,
        ..snapshot(100)
    };
    let gave_up = engine.tick(&away);
    assert_ne!(gave_up.animation, "react", "{gave_up:?}");
}

#[test]
fn a_verb_that_interrupts_a_chase_swats_for_nobody() {
    let mut engine = a_resting_sprite();
    let feet = engine.feet();
    engine.play(&[Primitive::Chase], AnimationSource::AiMcp);
    let poked = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        cursor: Point {
            x: feet.x + 400.0,
            y: feet.y,
        },
        ..snapshot(100)
    });
    assert_eq!(
        (poked.animation, poked.animation_source),
        ("react", AnimationSource::UserInvoked)
    );
}
