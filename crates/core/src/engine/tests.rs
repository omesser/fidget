//! Shared fixtures for the Engine tests, and the properties every Frame keeps.
use super::*;
use crate::character::{animation_of, DEFAULT_WEIGHT};
use crate::visibility::Desktop;
use crate::window_source::DOCK_PERCH_ID;
use std::collections::BTreeSet;

mod idle;
mod landing;
mod motion;
mod perch;
mod playback;
mod possession;
mod source;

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

fn a_throw() -> Vec<Verb> {
    vec![Verb::Throw {
        velocity: Point {
            x: 100.0,
            y: -200.0,
        },
    }]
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

fn monitor(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}
