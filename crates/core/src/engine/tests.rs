use super::*;
use crate::character::DEFAULT_WEIGHT;
use crate::window_source::DOCK_PERCH_ID;

mod idle;
mod landing;
mod motion;
mod perch;
mod playback;

fn footprints(feet: &[Point], widths: &[f64]) -> Vec<SpriteFootprint> {
    assert_eq!(feet.len(), widths.len());
    feet.iter()
        .zip(widths)
        .map(|(&feet, &width)| SpriteFootprint { feet, width })
        .collect()
}

fn one_display() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 800.0,
    }
}

/// A window in a snapshot. Ids only have to differ, except in the tests
/// that are about identity, which say so.
fn window(id: WindowId, rect: Rect) -> Window {
    Window { id, rect }
}

fn snapshot(elapsed_ms: u32) -> WorldSnapshot {
    WorldSnapshot {
        displays: vec![one_display()],
        elapsed_ms,
        ..WorldSnapshot::default()
    }
}

/// Ticks long enough for anything in flight over an 800-point display to
/// come to rest, and returns the last frame.
fn settle(engine: &mut Engine, snapshot: &WorldSnapshot) -> Frame {
    (0..40).map(|_| engine.tick(snapshot)).last().unwrap()
}

/// Press where the feet are, then move the cursor to `at`. The press
/// keeps the feet put; the next tick is what carries them there.
fn carry(engine: &mut Engine, at: Point, world: &WorldSnapshot) -> Frame {
    let feet = engine.feet();
    engine.tick(&WorldSnapshot {
        cursor: feet,
        verbs: vec![Verb::Grab],
        ..world.clone()
    });
    engine.tick(&WorldSnapshot {
        cursor: at,
        verbs: vec![Verb::Grab],
        ..world.clone()
    })
}

/// Asked of a point rather than of a resting place.
fn covered(position: Point, snapshot: &WorldSnapshot) -> bool {
    snapshot.displays.iter().any(|display| {
        display.spans_x(position.x) && position.y >= display.y && position.y <= display.bottom()
    })
}

/// A Perch on a second display too short to hold it, `x` points along.
/// Nothing covers x 1000..2000 outside y 300..500, or past x 2000, so a
/// window dragged right runs its edge off the displays under the sprite.
fn strip_perch(x: f64) -> WorldSnapshot {
    WorldSnapshot {
        displays: vec![
            one_display(),
            Rect {
                x: 1000.0,
                y: 300.0,
                width: 1000.0,
                height: 200.0,
            },
        ],
        windows: vec![window(
            1,
            Rect {
                x,
                y: 450.0,
                width: 600.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    }
}

/// A day in the life, as snapshots: the sprite falls onto a window, the
/// window closes, it lands on the floor, dozes off, is poked awake, is
/// carried, dropped, then flung at the screen edge, which it climbs.
fn a_day_in_the_life() -> Vec<WorldSnapshot> {
    let on_a_window = WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 50.0,
                y: 400.0,
                width: 300.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    };

    let mut script: Vec<WorldSnapshot> = (0..40).map(|_| on_a_window.clone()).collect();
    script.extend((0..40).map(|_| snapshot(100)));
    script.push(snapshot(60_000));
    script.push(WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..snapshot(100)
    });
    // Rested at (100, 800). The press is there; the next tick carries it.
    script.push(WorldSnapshot {
        cursor: Point { x: 100.0, y: 800.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(100)
    });
    script.push(WorldSnapshot {
        cursor: Point { x: 500.0, y: 100.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(100)
    });
    script.extend((0..10).map(|_| snapshot(100)));
    // Landed at (500, 800); the throw leaves from (500, 100).
    script.push(WorldSnapshot {
        cursor: Point { x: 500.0, y: 800.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(100)
    });
    script.push(WorldSnapshot {
        cursor: Point { x: 500.0, y: 100.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(100)
    });
    script.push(WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point {
                x: 2000.0,
                y: -400.0,
            },
        }],
        ..snapshot(100)
    });
    script.extend((0..60).map(|_| snapshot(100)));
    script
}

fn play(script: &[WorldSnapshot]) -> Vec<Frame> {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 })
        .with_sleep_after_s((1, 1))
        .with_sleep_for_s((600, 600));
    script.iter().map(|s| engine.tick(s)).collect()
}

#[test]
fn every_state_is_reached_and_every_state_is_left_again() {
    let states: Vec<State> = play(&a_day_in_the_life())
        .iter()
        .map(|frame| frame.state)
        .collect();

    for state in [
        State::Grounded,
        State::Falling,
        State::Dragged,
        State::Perched,
        State::Climbing,
        State::Asleep,
    ] {
        assert!(states.contains(&state), "{state:?} is never reached");
        assert!(
            states
                .windows(2)
                .any(|pair| pair[0] == state && pair[1] != state),
            "{state:?} is a dead end"
        );
    }
}

#[test]
fn the_same_snapshots_twice_produce_the_same_frames() {
    let script = a_day_in_the_life();

    assert_eq!(play(&script), play(&script));
}

fn declared_behaviors() -> BTreeMap<String, Behavior> {
    BTreeMap::from([
        (
            "walk".to_string(),
            Behavior {
                primitives: vec![Primitive::Walk],
                animation: None,
                then: None,
                weight: DEFAULT_WEIGHT,
                trigger: None,
                not_in_manifest: false,
                idle_type: false,
            },
        ),
        (
            "greet".to_string(),
            Behavior {
                primitives: vec![Primitive::React, Primitive::Talk],
                animation: None,
                then: Some("settle".to_string()),
                weight: DEFAULT_WEIGHT,
                trigger: None,
                not_in_manifest: false,
                idle_type: false,
            },
        ),
        (
            "settle".to_string(),
            Behavior {
                primitives: vec![Primitive::Sit, Primitive::Sleep],
                animation: None,
                then: None,
                weight: DEFAULT_WEIGHT,
                trigger: None,
                not_in_manifest: false,
                idle_type: false,
            },
        ),
        (
            "jump".to_string(),
            Behavior {
                primitives: vec![Primitive::Jump],
                animation: None,
                then: None,
                weight: DEFAULT_WEIGHT,
                trigger: None,
                not_in_manifest: false,
                idle_type: false,
            },
        ),
    ])
}

fn a_character_at(position: Point) -> Engine {
    Engine::new(position).with_behaviors(declared_behaviors())
}

/// The Dock on `one_display`, as the snapshot assembler adds it: frontmost,
/// wearing the reserved id, reaching down to the floor.
fn dock() -> Rect {
    Rect {
        x: 400.0,
        y: 700.0,
        width: 200.0,
        height: 100.0,
    }
}

fn dock_snapshot(elapsed_ms: u32) -> WorldSnapshot {
    WorldSnapshot {
        windows: vec![window(DOCK_PERCH_ID, dock())],
        ..snapshot(elapsed_ms)
    }
}

/// A Dock whose side is less than a sprite from a display edge, either
/// side, and a sprite in the gap between them.
fn docks_near_an_edge() -> [(WorldSnapshot, f64, Direction, f64); 2] {
    let near = |x: f64| WorldSnapshot {
        windows: vec![window(
            DOCK_PERCH_ID,
            Rect {
                x,
                y: 740.0,
                width: 220.0,
                height: 60.0,
            },
        )],
        ..snapshot(16)
    };
    [
        (near(700.0), 960.0, Direction::Right, 1000.0),
        (near(80.0), 40.0, Direction::Left, 0.0),
    ]
}

fn a_resting_sprite() -> Engine {
    let mut engine = a_character_at(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &snapshot(100));
    engine
}

fn proposing(behavior: &str) -> WorldSnapshot {
    WorldSnapshot {
        proposal: Some(BehaviorProposal {
            behavior: behavior.to_string(),
            dialogue: None,
            direction: None,
            source: AnimationSource::LocalDirector,
        }),
        ..snapshot(100)
    }
}

fn played(engine: &mut Engine, ticks: usize) -> Vec<(&'static str, usize)> {
    let mut run: Vec<(&'static str, usize)> = Vec::new();
    for _ in 0..ticks {
        let animation = engine.tick(&snapshot(100)).animation;
        match run.last_mut() {
            Some((last, count)) if *last == animation => *count += 1,
            _ => run.push((animation, 1)),
        }
    }
    run
}

/// An Engine whose `react` art is `pass`, and nothing else in its plan.
fn reacting_in(pass: OnePass) -> Engine {
    let mut engine = Engine::new(Point { x: 500.0, y: 100.0 });
    engine.set_idle_plan(IdlePlan {
        loops: Vec::new(),
        gestures: Vec::new(),
        digits: Vec::new(),
        react: Some(pass),
        possessed: None,
        idle_gesture_every_s: DEFAULT_IDLE_GESTURE_EVERY_S,
        sleep_after_s: DEFAULT_SLEEP_AFTER_S,
        sleep_for_s: DEFAULT_SLEEP_FOR_S,
    });
    settle(&mut engine, &snapshot(100));
    engine
}

/// How long `react` holds the screen after a Poke, in 100ms ticks.
fn reaction_ms(engine: &mut Engine) -> u32 {
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..snapshot(100)
    });
    let ticks = (0..100)
        .take_while(|_| engine.tick(&snapshot(100)).animation == "react")
        .count() as u32;
    (ticks + 1) * 100
}

/// Release from `at` with `verbs`, then tick until the sprite rests.
/// Returns every cue in order, each with the State its tick ended in.
fn released_from(
    mut engine: Engine,
    at: Point,
    verbs: Vec<Verb>,
    world: &WorldSnapshot,
) -> (Frame, Vec<(Cue, State)>) {
    carry(&mut engine, at, world);
    let released = engine.tick(&WorldSnapshot {
        cursor: at,
        verbs,
        ..world.clone()
    });
    let mut cues: Vec<(Cue, State)> = released
        .cue
        .map(|c| (c, released.state))
        .into_iter()
        .collect();
    for _ in 0..60 {
        let frame = engine.tick(world);
        cues.extend(frame.cue.map(|c| (c, frame.state)));
    }
    (released, cues)
}

fn wall_ripples(frames: &[Frame]) -> Vec<RippleContact> {
    frames
        .iter()
        .filter_map(|f| f.contact)
        .filter(|c| c.normal.y == 0.0)
        .collect()
}

fn a_throw() -> Vec<Verb> {
    vec![Verb::Throw {
        velocity: Point {
            x: 100.0,
            y: -200.0,
        },
    }]
}

/// A Throw at the right edge of `one_display`, then one tick up the wall
/// from y 400.
fn climbing_engine() -> (Engine, Frame) {
    let mut engine = Engine::new(Point { x: 900.0, y: 400.0 });
    engine.tick(&WorldSnapshot {
        cursor: Point { x: 900.0, y: 400.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(100)
    });
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point { x: 2000.0, y: 0.0 },
        }],
        ..snapshot(100)
    });
    let climbing = engine.tick(&snapshot(100));
    (engine, climbing)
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

fn perch_at_height(y: f64) -> WorldSnapshot {
    WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 100.0,
                y,
                width: 800.0,
                height: 200.0,
            },
        )],
        displays: vec![one_display()],
        elapsed_ms: 16,
        ..WorldSnapshot::default()
    }
}

/// Falls onto the window from above it and reports where it came to rest.
/// Longer than `settle`: a sprite the window refuses falls the whole
/// display, which takes more ticks than one that lands part way down.
fn dropped_onto(mut engine: Engine, world: &WorldSnapshot) -> (State, f64) {
    let frame = (0..120).map(|_| engine.tick(world)).last().unwrap();
    (frame.state, frame.position.y)
}

/// An Engine told nothing keeps the fixed clearance, which is what
/// every existing test in this file is written against.
#[test]
fn an_unknown_height_keeps_the_old_clearance() {
    let world = perch_at_height(80.0);

    let (state, _) = dropped_onto(Engine::new(Point { x: 500.0, y: 0.0 }), &world);

    assert_eq!(
        state,
        State::Grounded,
        "without a height the ceiling is 128, so y=80 is still refused"
    );
}

/// Art taller than the screen must not leave nowhere to stand: no display
/// gives up more than half its height.
#[test]
fn art_taller_than_the_display_still_leaves_somewhere_to_stand() {
    let world = perch_at_height(500.0);

    let (state, y) = dropped_onto(
        Engine::new(Point { x: 500.0, y: 0.0 }).with_sprite_height(4000.0),
        &world,
    );

    assert_eq!(state, State::Perched, "the clamp caps the ceiling at 400");
    assert_eq!(y, 500.0);
}

fn a_long_perch() -> WorldSnapshot {
    WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 100.0,
                y: 400.0,
                width: 800.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    }
}

/// The Director asking for a walk, by the name the Blip Character
/// declares for a Behavior of one `walk` Primitive.
fn walk() -> Option<BehaviorProposal> {
    Some(BehaviorProposal {
        behavior: "walk".to_string(),
        dialogue: None,
        direction: None,
        source: AnimationSource::LocalDirector,
    })
}

/// The cooldown's edge, pinned to the tick. A tick is 100 ms and the Poke
/// sets POKE_COOLDOWN_MS after that tick's decrement, so the cooldown is
/// exactly POKE_COOLDOWN_MS / 100 ticks after the Poke.
#[test]
fn the_cooldown_ends_on_the_tick_it_says_it_does() {
    let ticks = (POKE_COOLDOWN_MS / 100) as usize;
    let propose_after = |plain: usize| {
        let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
        settle(&mut engine, &a_long_perch());
        engine.tick(&WorldSnapshot {
            verbs: vec![Verb::Poke],
            ..a_long_perch()
        });
        for _ in 0..plain {
            engine.tick(&a_long_perch());
        }
        engine.tick(&WorldSnapshot {
            proposal: walk(),
            ..a_long_perch()
        });
        engine.tick(&a_long_perch()).velocity.x
    };

    assert_eq!(
        propose_after(ticks - 2),
        0.0,
        "one tick short, still settling"
    );
    assert_eq!(
        propose_after(ticks - 1),
        WALK_SPEED,
        "on the tick, taken up"
    );
}

fn walked_off(engine: &mut Engine) -> Frame {
    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..a_long_perch()
    });
    (0..200)
        .map(|_| engine.tick(&a_long_perch()))
        .last()
        .expect("two hundred ticks produce two hundred frames")
}

/// A window the sprite can stand on, moved without changing size.
fn perch(x: f64, y: f64) -> WorldSnapshot {
    WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x,
                y,
                width: 300.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    }
}

/// Ticks through the rest of `groom`'s one `grooming` pass (6 frames at
/// 6 fps), then asserts `behavior` starts on `primitive`, drawn as `drawn`, the
/// tick it ends.
fn groom_pass_then(
    engine: &mut Engine,
    mut ms: u32,
    behavior: &str,
    primitive: Primitive,
    drawn: &str,
    proposed: bool,
) {
    loop {
        let frame = engine.tick(&snapshot(100));
        if frame.playing_gesture.is_some() {
            ms += 100;
            assert_eq!(frame.playing_gesture.as_deref(), Some("grooming"));
            assert_eq!(frame.playing_behavior.as_deref(), Some("groom"));
            assert_eq!(frame.playing_primitive, None);
            assert_eq!(frame.art_name(), "grooming");
            assert_eq!(frame.animation_ms, ms, "one unbroken pass: {frame:?}");
            assert!(ms < 1_000, "the pass ends at 1000 ms: {frame:?}");
            continue;
        }
        assert_eq!(ms, 900, "the whole pass played first: {frame:?}");
        assert_eq!(frame.playing_behavior.as_deref(), Some(behavior));
        assert_eq!(frame.behavior.as_deref(), proposed.then_some(behavior));
        assert_eq!(frame.playing_primitive, Some(primitive));
        assert_eq!(frame.art_name(), drawn, "{frame:?}");
        assert_eq!(frame.animation_ms, 0, "{frame:?}");
        return;
    }
}

/// Strictly inside: a top edge is a Perch to stand on, not somewhere the
/// sprite has been swallowed.
fn inside_a_window(position: Point, snapshot: &WorldSnapshot) -> bool {
    snapshot.windows.iter().any(|window| {
        position.x > window.rect.x
            && position.x < window.rect.x + window.rect.width
            && position.y > window.rect.y
            && position.y < window.rect.y + window.rect.height
    })
}

/// Two windows overlapping in x, the upper one hanging below the usable
/// floor as a window behind the Dock does.
fn overlapping_windows() -> WorldSnapshot {
    WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 0.0,
                    y: 300.0,
                    width: 600.0,
                    height: 600.0,
                },
            ),
            window(
                2,
                Rect {
                    x: 200.0,
                    y: 500.0,
                    width: 600.0,
                    height: 300.0,
                },
            ),
        ],
        ..snapshot(100)
    }
}

fn ticks_to_land(scale: GravityScale) -> usize {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 }).with_gravity_scale(scale);
    (1..=600)
        .find(|_| engine.tick(&snapshot(16)).state == State::Grounded)
        .expect("lands within ten seconds")
}

fn peak_of_a_throw(scale: GravityScale) -> f64 {
    let mut engine = Engine::new(Point { x: 500.0, y: 700.0 }).with_gravity_scale(scale);
    engine.tick(&WorldSnapshot {
        cursor: Point { x: 500.0, y: 700.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(16)
    });
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point { x: 0.0, y: -1000.0 },
        }],
        ..snapshot(16)
    });
    (0..300)
        .map(|_| engine.tick(&snapshot(16)).position.y)
        .min_by(f64::total_cmp)
        .unwrap()
}

/// Two displays with a gap between them: the union of visible display
/// frames, not their bounding rectangle. A sprite in the gap is over no
/// display: nothing holds it up, nothing draws it, nothing brings it back.
fn displays_with_a_gap() -> WorldSnapshot {
    WorldSnapshot {
        displays: vec![
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1000.0,
                height: 800.0,
            },
            Rect {
                x: 1500.0,
                y: 0.0,
                width: 1000.0,
                height: 800.0,
            },
        ],
        elapsed_ms: 100,
        ..WorldSnapshot::default()
    }
}

fn monitor(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// A fall in progress is dropped. The next ticks stay on the point,
/// including when a window on that display could be mistaken for a perch.
#[test]
fn standing_on_a_display_survives_the_next_tick() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    let there = Point {
        x: 2500.0,
        y: 800.0,
    };
    engine.stand_at(there);
    let world = WorldSnapshot {
        displays: vec![
            one_display(),
            Rect {
                x: 2000.0,
                y: 0.0,
                width: 1000.0,
                height: 800.0,
            },
        ],
        windows: vec![window(
            1,
            Rect {
                x: 2200.0,
                y: 400.0,
                width: 400.0,
                height: 300.0,
            },
        )],
        elapsed_ms: 16,
        ..WorldSnapshot::default()
    };

    let frame = engine.tick(&world);
    assert_eq!(frame.position, there);
    assert_eq!(frame.state, State::Grounded);
    assert_eq!(frame.velocity, Point::default());
    let again = engine.tick(&world);
    assert_eq!(again.position, there, "the next tick does not hop");
}

mod source;

mod possession;
