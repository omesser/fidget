//! The own idle loop, gestures and sleep.
use super::*;

/// `react` plays its art through once, like an idle-gesture, rather than
/// for a fixed turn that cuts a long wave short. Art that loops forever
/// ends at its wrap, and a second Poke plays it again from frame 0.
#[test]
fn a_poke_plays_one_pass_of_the_react_art_then_idles() {
    let mut engine = reacting_in(OnePass { frames: 6, fps: 4 });
    assert_eq!(reaction_ms(&mut engine), 1_500, "six frames at 4 fps");
    assert_eq!(engine.tick(&snapshot(100)).animation, "idle");

    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..snapshot(100)
    });
    let again = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..snapshot(100)
    });
    assert_eq!((again.animation, again.animation_ms), ("react", 0));
}

/// `PRIMITIVE_MS` is the Primitive's turn, not the art's length, so the
/// clock runs across Idle turns instead of restarting on each. Landing
/// rests at 0, and the Engine's own idle after the Behavior rests again.
#[test]
fn a_behaviors_idle_keeps_one_clock_across_its_primitive_turns() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 }).with_behaviors(BTreeMap::from([(
        "ponder".to_string(),
        Behavior {
            primitives: vec![Primitive::Idle, Primitive::Idle, Primitive::Idle],
            animation: None,
            then: None,
            weight: DEFAULT_WEIGHT,
            trigger: None,
            not_in_manifest: false,
            idle_type: false,
        },
    )]));
    let base = settle(&mut engine, &snapshot(100)).animation_ms;
    assert!(base > 0, "the idle loop's clock runs, landed at {base}ms");

    let started = engine.tick(&proposing("ponder"));
    assert_eq!(started.behavior.as_deref(), Some("ponder"), "it plays");

    let mut clock = vec![started.animation_ms];
    for _ in 0..18 {
        let frame = engine.tick(&snapshot(100));
        assert_eq!(frame.animation, "idle", "and idles throughout");
        clock.push(frame.animation_ms);
    }

    assert_eq!(
        &clock[..18],
        (1..=18)
            .map(|tick| tick * 100)
            .collect::<Vec<_>>()
            .as_slice(),
        "three Primitive turns of the same Animation are one loop"
    );
    assert_eq!(
        clock[18], 100,
        "once the Behavior ends, the next idle loop starts its own clock"
    );
}

/// Summon opens chat and Menu opens the tray. Neither moves the sprite.
/// Summon wakes a sleeper. Menu does not. Both address the Director.
#[test]
fn a_summon_wakes_a_sleeper_and_a_menu_does_not() {
    for verb in [Verb::Summon, Verb::Menu] {
        let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
        let resting = settle(&mut engine, &snapshot(100));
        assert_eq!(resting.state, State::Grounded);
        engine.set_sleep_after_s((1, 1));
        engine.set_sleep_for_s((600, 600));

        assert_eq!(engine.tick(&snapshot(1_000)).state, State::Asleep);

        let addressed = engine.tick(&WorldSnapshot {
            cursor: Point { x: 900.0, y: 700.0 },
            verbs: vec![verb],
            ..snapshot(100)
        });

        let awake = verb == Verb::Summon;
        assert_eq!(addressed.state == State::Grounded, awake, "after {verb:?}");
        assert_eq!(
            addressed.position, resting.position,
            "{verb:?} does not walk the sprite to the cursor"
        );
        assert!(
            addressed.addressed,
            "{verb:?} is the user reaching for the sprite"
        );
    }
}

#[test]
fn idle_behaviors_do_not_start_and_the_buddy_settles_to_sleep() {
    let mut engine = a_resting_sprite().with_sleep_after_s((5, 5));
    engine.set_do_not_disturb(true);

    let quietening: Vec<Frame> = (0..20)
        .map(|_| {
            engine.tick(&WorldSnapshot {
                proposal: Some(BehaviorProposal {
                    behavior: "greet".to_string(),
                    dialogue: None,
                    direction: None,
                    source: AnimationSource::LocalDirector,
                }),
                ..snapshot(100)
            })
        })
        .collect();

    assert!(
        quietening.iter().all(|frame| frame.animation == "idle"),
        "proposals do not start Behaviors while Do Not Disturb is on"
    );

    let asleep = engine.tick(&snapshot(60_000));
    assert_eq!(
        asleep.state,
        State::Asleep,
        "the sprite settles to sleep without Director proposals waking it"
    );
}

#[test]
fn dwell_addresses_the_director() {
    let mut engine = a_resting_sprite();
    let sprite_x = engine.position.x;
    let sprite_y = engine.position.y;

    let on_sprite = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x,
            y: sprite_y,
        },
        ..snapshot(16)
    });
    assert!(!on_sprite.addressed, "not addressed yet");

    // Cursor rests for half the dwell threshold.
    let dwelling = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x,
            y: sprite_y,
        },
        elapsed_ms: DWELL_MS / 2,
        ..snapshot(16)
    });
    assert!(!dwelling.addressed, "still not addressed yet");

    let addressed = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x,
            y: sprite_y,
        },
        elapsed_ms: DWELL_MS / 2 + 1,
        ..snapshot(16)
    });
    assert!(addressed.addressed, "addressed after dwell threshold");
    assert_eq!(addressed.animation, "talk", "plays talk's first moment");

    let still_dwelling = engine.tick(&WorldSnapshot {
        cursor: Point {
            x: sprite_x,
            y: sprite_y,
        },
        ..snapshot(16)
    });
    assert!(
        !still_dwelling.addressed,
        "addressed only once per dwell session"
    );
}

#[test]
fn time_spent_in_the_air_is_not_time_spent_idling() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });

    // One enormous tick: a minute passes while the sprite is airborne.
    assert_eq!(engine.tick(&snapshot(60_000)).state, State::Grounded);

    assert_eq!(
        engine.tick(&snapshot(100)).state,
        State::Grounded,
        "it has only just landed, so it has not been idle a minute"
    );
}

#[test]
fn a_sprite_left_alone_falls_asleep_and_a_poke_wakes_it() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    assert_eq!(settle(&mut engine, &snapshot(100)).state, State::Grounded);
    engine.set_sleep_after_s((1, 1));

    let asleep = engine.tick(&snapshot(1_000));
    assert_eq!(asleep.state, State::Asleep);

    let woken = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..snapshot(100)
    });
    assert_eq!(woken.state, State::Grounded, "awake and back on its feet");
}
