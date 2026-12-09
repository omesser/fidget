//! A possessed sprite and the keys the Shell feeds it.
use super::*;
use crate::possession::{Charge, Intent, Key, Possession, Walk};
use std::collections::BTreeSet;

const FRAME_MS: u32 = 16;

/// The charge a Space held for `held_ms` releases with.
fn released_after(held_ms: u32) -> Charge {
    let mut keys = Possession::default();
    keys.key(Key::Space, true);
    keys.tick(held_ms);
    keys.key(Key::Space, false);
    keys.tick(FRAME_MS).launch.expect("a keyup launches")
}

fn holding(walk: Walk) -> Intent {
    Intent {
        walk: Some(walk),
        ..Intent::default()
    }
}

fn launching(charge: Charge) -> Intent {
    Intent {
        launch: Some(charge),
        ..Intent::default()
    }
}

fn playing(digit: u8) -> Intent {
    Intent {
        play: Some(digit),
        ..Intent::default()
    }
}

fn on(display: Rect) -> WorldSnapshot {
    WorldSnapshot {
        displays: vec![display],
        elapsed_ms: FRAME_MS,
        ..WorldSnapshot::default()
    }
}

fn with_possession(intent: Intent, world: &WorldSnapshot) -> WorldSnapshot {
    WorldSnapshot {
        possession: intent,
        ..world.clone()
    }
}

/// Standing at `x` on `world`'s floor, its landing played out.
fn resting_at(x: f64, world: &WorldSnapshot) -> Engine {
    let mut engine = a_character_at(Point { x, y: 0.0 });
    settle(
        &mut engine,
        &WorldSnapshot {
            elapsed_ms: 100,
            ..world.clone()
        },
    );
    engine
}

fn possessed_at(x: f64, world: &WorldSnapshot) -> Engine {
    let mut engine = resting_at(x, world);
    engine.set_possessed(true);
    engine
}

/// Ticks with nothing held until the sprite stands again, and the
/// frames on the way, the landing last.
fn flight(engine: &mut Engine, world: &WorldSnapshot) -> Vec<Frame> {
    let mut frames = Vec::new();
    for _ in 0..400 {
        let frame = engine.tick(world);
        let landed = matches!(frame.state, State::Grounded | State::Perched);
        frames.push(frame);
        if landed {
            return frames;
        }
    }
    panic!("the jump never came down: {:?}", frames.last());
}

fn peak(frames: &[Frame]) -> f64 {
    frames
        .iter()
        .map(|frame| frame.position.y)
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_held_arrow_walks_a_possessed_sprite_and_letting_go_stops_it() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);

    let walking = engine.tick(&with_possession(holding(Walk::Left), &world));
    assert_eq!(
        walking.velocity.x, -180.0,
        "half again the idle walk: {walking:?}"
    );
    assert_eq!(walking.facing, -1.0);
    assert_eq!(walking.animation, "walk");
    assert!(walking.position.x < 500.0, "it moved: {walking:?}");

    let stopped = engine.tick(&world);
    assert_eq!(stopped.velocity.x, 0.0, "{stopped:?}");
    assert_eq!(stopped.facing, -1.0, "it keeps the heading it walked");
    let there = stopped.position.x;
    assert_eq!(engine.tick(&world).position.x, there, "and stays put");
}

/// What the Shell remembers in `recent:` is `Frame::behavior`, so a
/// drive that plays none leaves the Behavior history as it was.
#[test]
fn a_drive_hands_the_director_no_behavior_to_remember() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let mut played = Vec::new();
    for lap in 0..20 {
        let walk = [Walk::Left, Walk::Right][lap % 2];
        for intent in [holding(walk), launching(released_after(0))] {
            played.extend(engine.tick(&with_possession(intent, &world)).behavior);
        }
        played.extend(
            flight(&mut engine, &world)
                .into_iter()
                .filter_map(|f| f.behavior),
        );
    }
    assert_eq!(played, Vec::<String>::new());
}

#[test]
fn possession_moves_nothing_until_the_sprite_is_possessed() {
    let world = on(one_display());
    let mut engine = resting_at(500.0, &world);
    let resting = engine.tick(&world);

    let frame = engine.tick(&with_possession(holding(Walk::Right), &world));
    assert_eq!(frame.position, resting.position, "{frame:?}");
    assert_eq!(frame.charge, None);
}

#[test]
fn the_frame_carries_the_charge_while_space_is_held() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let mut keys = Possession::default();
    keys.key(Key::Space, true);

    let charging = engine.tick(&with_possession(keys.tick(250), &world));
    assert_eq!(charging.charge, Some(0.25), "{charging:?}");
    assert_eq!(charging.state, State::Grounded, "charging is not jumping");

    keys.key(Key::Space, false);
    let launched = engine.tick(&with_possession(keys.tick(FRAME_MS), &world));
    assert_eq!(launched.charge, None, "the bar empties on release");
}

/// A full bar is the display's height wherever the feet stand, not
/// the room left above them: from a window Perch halfway up it
/// launches as hard as from the floor, and the ceiling still stops it.
#[test]
fn a_full_bar_from_a_high_perch_launches_as_hard_as_from_the_floor() {
    let ledge = window(
        1,
        Rect {
            x: 300.0,
            y: 400.0,
            width: 400.0,
            height: 200.0,
        },
    );
    let floor = on(one_display());
    let perch = WorldSnapshot {
        windows: vec![ledge],
        ..floor.clone()
    };
    // The display is 800 tall. The bar asks for that whole height.
    let half_step = GRAVITY * f64::from(FRAME_MS) / 1000.0 / 2.0;
    let full_speed =
        half_step + (half_step * half_step + 2.0 * GRAVITY * one_display().height).sqrt();

    for (world, feet) in [(&floor, 800.0), (&perch, 400.0)] {
        let mut engine = possessed_at(500.0, world);
        assert_eq!(engine.position.y, feet, "standing where expected");

        let launched = engine.tick(&with_possession(launching(released_after(1_000)), world));
        assert!(
            (-launched.velocity.y - full_speed).abs() < 0.01,
            "from {feet}: {launched:?}"
        );
        let frames = flight(&mut engine, world);
        assert!(
            (peak(&frames) - 128.0).abs() < 1.0,
            "from {feet} the usable top stops it: peak {}",
            peak(&frames)
        );
    }
}

#[test]
fn a_tap_hops_and_a_half_bar_rises_halfway_to_the_full_height() {
    let world = on(one_display());
    let height = |held_ms| {
        let mut engine = possessed_at(500.0, &world);
        let floor = engine.position.y;
        engine.tick(&with_possession(launching(released_after(held_ms)), &world));
        floor - peak(&flight(&mut engine, &world))
    };
    let hop = JUMP_SPEED * JUMP_SPEED / (2.0 * GRAVITY);
    let full = one_display().height;

    assert!((height(0) - hop).abs() < 1.0, "a tap is the hop");
    assert!(
        (height(500) - (hop + full) / 2.0).abs() < 1.0,
        "linear in the bar: half {} between {hop} and {full}",
        height(500)
    );
}

/// The jump goes through the one landing path a proposed Jump uses.
#[test]
fn a_possessed_jump_rises_as_jump_falls_as_fall_and_lands_with_the_drop_cue() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let floor = engine.position.y;

    let launched = engine.tick(&with_possession(launching(released_after(500)), &world));
    assert_eq!(launched.state, State::Falling, "{launched:?}");
    assert!(launched.velocity.y < 0.0, "going up: {launched:?}");
    assert_eq!(launched.animation, "jump");
    assert_eq!(launched.velocity.x, 0.0, "no arrow, straight up");

    let frames = flight(&mut engine, &world);
    let (landing, air) = frames.split_last().unwrap();
    let step = GRAVITY * f64::from(FRAME_MS) / 1000.0;
    for frame in air {
        if frame.velocity.y < -step {
            assert_eq!(frame.animation, "jump", "rising: {frame:?}");
        } else if frame.velocity.y > step {
            assert_eq!(frame.animation, "fall", "past the apex: {frame:?}");
        }
        assert_eq!(frame.cue, None, "no cue in the air: {frame:?}");
    }
    assert_eq!(landing.position, Point { x: 500.0, y: floor });
    assert_eq!(landing.animation, "land", "{landing:?}");
    assert_eq!(landing.cue, Some(Cue::Drop), "{landing:?}");
}

#[test]
fn a_held_arrow_steers_a_jump_and_letting_go_stops_the_drift() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    engine.tick(&with_possession(launching(released_after(1_000)), &world));

    let steered = engine.tick(&with_possession(holding(Walk::Right), &world));
    assert_eq!(steered.state, State::Falling);
    assert_eq!(steered.velocity.x, POSSESSED_WALK_SPEED, "{steered:?}");
    assert_eq!(steered.facing, 1.0);

    let let_go = engine.tick(&world);
    assert_eq!(let_go.state, State::Falling);
    assert_eq!(let_go.velocity.x, 0.0, "the drift stops: {let_go:?}");
    let x = let_go.position.x;
    let landed = flight(&mut engine, &world);
    assert_eq!(landed.last().unwrap().position.x, x, "straight down");
}

#[test]
fn an_arrow_held_at_launch_jumps_forward() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let launched = engine.tick(&with_possession(
        Intent {
            walk: Some(Walk::Left),
            launch: Some(released_after(0)),
            ..Intent::default()
        },
        &world,
    ));
    assert_eq!(launched.velocity.x, -POSSESSED_WALK_SPEED, "{launched:?}");
    assert!(launched.velocity.y < 0.0, "{launched:?}");
}

/// A jump faces the way the sprite last went: the walk before it, or an
/// arrow held mid-flight.
#[test]
fn a_jump_keeps_the_last_heading_through_the_flight() {
    let world = on(one_display());
    for (walk, turn, heading) in [
        (Walk::Right, Walk::Left, 1.0),
        (Walk::Left, Walk::Right, -1.0),
    ] {
        let mut engine = possessed_at(500.0, &world);
        for _ in 0..5 {
            engine.tick(&with_possession(holding(walk), &world));
        }
        engine.tick(&world);
        engine.tick(&with_possession(launching(released_after(500)), &world));
        for frame in flight(&mut engine, &world) {
            assert_eq!(frame.facing, heading, "walked {walk:?}: {frame:?}");
        }

        engine.tick(&with_possession(launching(released_after(500)), &world));
        engine.tick(&with_possession(holding(turn), &world));
        for frame in flight(&mut engine, &world) {
            assert_eq!(frame.facing, -heading, "turned {turn:?}: {frame:?}");
        }
    }
}

/// A Grab wins: the keys move nothing in hand, the release falls and
/// lands as usual, and the sprite is still possessed after.
#[test]
fn a_grab_while_possessed_wins_and_the_release_lands_as_usual() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    engine.tick(&with_possession(holding(Walk::Right), &world));

    let feet = engine.feet();
    let grabbed = engine.tick(&WorldSnapshot {
        cursor: feet,
        verbs: vec![Verb::Grab],
        ..with_possession(holding(Walk::Right), &world)
    });
    assert_eq!(grabbed.state, State::Dragged);
    let held = engine.tick(&WorldSnapshot {
        cursor: Point { x: 300.0, y: 300.0 },
        verbs: vec![Verb::Grab],
        ..with_possession(
            Intent {
                walk: Some(Walk::Right),
                launch: Some(released_after(1_000)),
                ..Intent::default()
            },
            &world,
        )
    });
    assert_eq!(held.state, State::Dragged, "{held:?}");
    assert_eq!(held.velocity, Point::default(), "{held:?}");
    let in_hand = held.position;

    let released = engine.tick(&WorldSnapshot {
        cursor: Point { x: 300.0, y: 300.0 },
        ..world.clone()
    });
    assert_eq!(released.state, State::Falling);
    let frames = flight(&mut engine, &world);
    let landing = frames.last().unwrap();
    assert_eq!(landing.position.x, in_hand.x, "dropped straight down");
    assert_eq!(landing.cue, Some(Cue::Drop), "{landing:?}");
    assert!(engine.possessed(), "the Grab did not end the possession");
}

#[test]
fn a_thrown_possessed_sprite_flies_as_thrown() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    carry(&mut engine, Point { x: 500.0, y: 300.0 }, &world);
    let thrown = engine.tick(&WorldSnapshot {
        cursor: Point { x: 500.0, y: 300.0 },
        verbs: vec![Verb::Throw {
            velocity: Point { x: 400.0, y: 0.0 },
        }],
        ..world.clone()
    });
    assert_eq!(thrown.velocity.x, 400.0, "{thrown:?}");
    let flying = engine.tick(&world);
    assert_eq!(
        flying.velocity.x, 400.0,
        "no arrow held does not stop a throw: {flying:?}"
    );
}

/// A frozen bubble or a quick message holds an autonomous walk, not a
/// possessed walk.
#[test]
fn a_possessed_walk_strides_through_frozen_locomotion() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);

    for frozen in [
        WorldSnapshot {
            speaking_for: Some(AnimationSource::AiRequested),
            ..world.clone()
        },
        WorldSnapshot {
            composing: true,
            ..world.clone()
        },
    ] {
        let frame = engine.tick(&with_possession(holding(Walk::Right), &frozen));
        assert_eq!(frame.velocity.x, POSSESSED_WALK_SPEED, "{frame:?}");
        assert_eq!(frame.animation, "walk", "{frame:?}");
    }
}

#[test]
fn a_possessed_sprite_refuses_proposals_but_shows_their_speech() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);

    let frame = engine.tick(&WorldSnapshot {
        proposal: Some(BehaviorProposal {
            behavior: "walk".to_string(),
            dialogue: Some("hands off the wheel".to_string()),
            direction: None,
            source: AnimationSource::LocalDirector,
        }),
        ..world.clone()
    });
    assert_eq!(frame.behavior, None, "{frame:?}");
    assert_eq!(
        frame.playing_primitive,
        Some(Primitive::Possessed),
        "the start's own moment, not the walk: {frame:?}"
    );
    assert_eq!(
        frame.dialogue.as_ref().map(|line| line.text.as_str()),
        Some("hands off the wheel")
    );
    assert_eq!(engine.tick(&world).velocity.x, 0.0, "no walk follows");
}

/// Possessed, with digits for `react`, `sleep`, and a four-frame
/// `wave` at 8 fps: half a second a pass. `greet` still plays
/// react and then talk, and follows with `settle`.
fn possessed_with_digits(x: f64, world: &WorldSnapshot) -> Engine {
    let clip = |name: &str, frames| IdleMember {
        name: name.to_string(),
        weight: DEFAULT_WEIGHT,
        frames,
        fps: 8,
    };
    let mut engine = possessed_at(x, world);
    engine.set_idle_plan(IdlePlan {
        loops: Vec::new(),
        gestures: Vec::new(),
        digits: vec![clip("react", 1), clip("sleep", 1), clip("wave", 4)],
        react: None,
        possessed: None,
        idle_gesture_every_s: DEFAULT_IDLE_GESTURE_EVERY_S,
        sleep_after_s: DEFAULT_SLEEP_AFTER_S,
        sleep_for_s: DEFAULT_SLEEP_FOR_S,
    });
    engine
}

#[test]
fn a_digit_plays_one_pass_of_its_animation_then_idles() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    engine.set_do_not_disturb(true);

    let played = engine.tick(&with_possession(playing(3), &world));
    assert_eq!(
        played.playing_gesture.as_deref(),
        Some("wave"),
        "{played:?}"
    );
    assert_eq!(played.digit, Some(DigitAnimation::Played("wave".into())));
    assert_eq!(played.refused, None);

    let mid = engine.tick(&WorldSnapshot {
        elapsed_ms: 400,
        ..world.clone()
    });
    assert_eq!(mid.playing_gesture.as_deref(), Some("wave"), "{mid:?}");
    let over = engine.tick(&WorldSnapshot {
        elapsed_ms: 200,
        ..world.clone()
    });
    assert_eq!(over.playing_gesture, None, "{over:?}");
    assert_eq!(over.animation, "idle");
}

/// The engine plays the Animation alone: `react` is not `greet`,
/// so no talk joins it and no `settle` follows.
#[test]
fn a_digit_plays_its_animation_and_no_behavior_chain() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    engine.set_do_not_disturb(true);

    let played = engine.tick(&with_possession(playing(1), &world));
    assert_eq!(played.art_name(), "react", "{played:?}");
    assert_eq!(played.digit, Some(DigitAnimation::Played("react".into())));
    assert_eq!(played.playing_behavior, None, "no Behavior to continue");
    assert_eq!(played.playing_primitive, None, "react alone, no talk");
    assert_eq!(played.state, State::Grounded, "{played:?}");

    for _ in 0..20 {
        let after = engine.tick(&WorldSnapshot {
            elapsed_ms: 100,
            ..world.clone()
        });
        assert!(
            !["talk", "sit", "sleep"].contains(&after.art_name()),
            "nothing chains after the digit: {after:?}"
        );
    }
}

/// A `sleep` digit is one pass of the clip, not a nap: the sprite
/// never falls Asleep and is back to idle once the pass is done.
#[test]
fn a_sleep_digit_plays_one_pass_and_never_falls_asleep() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    engine.set_do_not_disturb(true);

    let played = engine.tick(&with_possession(playing(2), &world));
    assert_eq!(played.art_name(), "sleep", "{played:?}");
    assert_eq!(played.digit, Some(DigitAnimation::Played("sleep".into())));
    assert_eq!(played.playing_behavior, None, "no Behavior plays it");
    assert_ne!(played.state, State::Asleep);

    let mut last = played;
    for _ in 0..20 {
        last = engine.tick(&WorldSnapshot {
            elapsed_ms: 100,
            ..world.clone()
        });
        assert_ne!(last.state, State::Asleep, "{last:?}");
    }
    assert_eq!(last.playing_gesture, None, "{last:?}");
    assert_eq!(last.animation, "idle");
}

/// A `sit` digit is one pass of the clip, not a perch: the sprite
/// stays Grounded and is back to idle once the pass is done.
#[test]
fn a_sit_digit_plays_one_pass_while_grounded_and_never_perches() {
    let world = on(one_display());
    let clip = |name: &str, frames| IdleMember {
        name: name.to_string(),
        weight: DEFAULT_WEIGHT,
        frames,
        fps: 8,
    };
    let mut engine = possessed_at(500.0, &world);
    engine.set_idle_plan(IdlePlan {
        loops: Vec::new(),
        gestures: Vec::new(),
        digits: vec![clip("sit", 1)],
        react: None,
        possessed: None,
        idle_gesture_every_s: DEFAULT_IDLE_GESTURE_EVERY_S,
        sleep_after_s: DEFAULT_SLEEP_AFTER_S,
        sleep_for_s: DEFAULT_SLEEP_FOR_S,
    });
    engine.set_do_not_disturb(true);

    let played = engine.tick(&with_possession(playing(1), &world));
    assert_eq!(played.art_name(), "sit", "{played:?}");
    assert_eq!(played.digit, Some(DigitAnimation::Played("sit".into())));
    assert_eq!(played.playing_behavior, None, "no Behavior plays it");
    assert_eq!(played.state, State::Grounded, "{played:?}");

    let mut last = played;
    for _ in 0..20 {
        last = engine.tick(&WorldSnapshot {
            elapsed_ms: 100,
            ..world.clone()
        });
        assert_eq!(last.state, State::Grounded, "{last:?}");
    }
    assert_eq!(last.playing_gesture, None, "{last:?}");
    assert_eq!(last.animation, "idle");
}

/// A `talk` digit is one pass of the clip, not a line: no Dialogue
/// is spoken, the sprite stays Grounded, and it idles once the pass
/// is done.
#[test]
fn a_talk_digit_plays_one_pass_and_never_opens_dialogue() {
    let world = on(one_display());
    let clip = |name: &str, frames| IdleMember {
        name: name.to_string(),
        weight: DEFAULT_WEIGHT,
        frames,
        fps: 8,
    };
    let mut engine = possessed_at(500.0, &world);
    engine.set_idle_plan(IdlePlan {
        loops: Vec::new(),
        gestures: Vec::new(),
        digits: vec![clip("talk", 1)],
        react: None,
        possessed: None,
        idle_gesture_every_s: DEFAULT_IDLE_GESTURE_EVERY_S,
        sleep_after_s: DEFAULT_SLEEP_AFTER_S,
        sleep_for_s: DEFAULT_SLEEP_FOR_S,
    });
    engine.set_do_not_disturb(true);

    let played = engine.tick(&with_possession(playing(1), &world));
    assert_eq!(played.art_name(), "talk", "{played:?}");
    assert_eq!(played.digit, Some(DigitAnimation::Played("talk".into())));
    assert_eq!(played.playing_behavior, None, "no Behavior plays it");
    assert_eq!(played.dialogue, None, "a digit speaks no line");
    assert_eq!(played.state, State::Grounded, "{played:?}");

    let mut last = played;
    for _ in 0..20 {
        last = engine.tick(&WorldSnapshot {
            elapsed_ms: 100,
            ..world.clone()
        });
        assert_eq!(last.state, State::Grounded, "{last:?}");
        assert_eq!(last.dialogue, None, "{last:?}");
    }
    assert_eq!(last.playing_gesture, None, "{last:?}");
    assert_eq!(last.animation, "idle");
}

/// The Shell remembers `Frame::behavior` in `recent:`, a list of
/// Behaviors the Director may propose. A digit names an Animation,
/// so `wave` from a key leaves a Behavior called `wave` free, and
/// three presses push no real Behavior out of the memory.
#[test]
fn a_digit_hands_the_director_no_behavior_to_remember() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    let mut remembered = Vec::new();
    let mut played = Vec::new();
    for digit in [3, 1, 3] {
        let frame = engine.tick(&with_possession(playing(digit), &world));
        remembered.extend(frame.behavior);
        played.extend(frame.digit);
        for _ in 0..20 {
            let frame = engine.tick(&WorldSnapshot {
                elapsed_ms: 100,
                ..world.clone()
            });
            remembered.extend(frame.behavior);
        }
    }
    assert_eq!(remembered, Vec::<String>::new());
    assert_eq!(
        played,
        ["wave", "react", "wave"].map(|name| DigitAnimation::Played(name.into()))
    );
}

#[test]
fn a_digit_past_the_list_does_nothing() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    let unbound = engine.tick(&with_possession(playing(4), &world));
    assert_eq!(unbound.behavior, None, "{unbound:?}");
    assert_eq!(unbound.digit, None, "{unbound:?}");
    assert_eq!(
        unbound.refused, None,
        "a digit past the list is not a proposal that missed: {unbound:?}"
    );
    assert_eq!(unbound.playing_primitive, Some(Primitive::Possessed));
}

/// The Poke takes the tick, so the pending possession edge slips one.
#[test]
fn a_digit_that_starts_its_animation_cues_a_poke() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);

    let cues: Vec<Option<Cue>> = [playing(1), Intent::default()]
        .into_iter()
        .map(|intent| engine.tick(&with_possession(intent, &world)).cue)
        .collect();
    assert_eq!(cues, vec![Some(Cue::Poke), Some(Cue::Possess)]);
}

#[test]
fn a_digit_the_state_forbids_is_refused_like_a_proposal() {
    let world = on(one_display());
    let mut engine = possessed_with_digits(500.0, &world);
    let launched = engine.tick(&with_possession(launching(released_after(0)), &world));
    assert_eq!(launched.state, State::Falling, "{launched:?}");

    let refused = engine.tick(&with_possession(playing(2), &world));
    assert_eq!(refused.behavior, None, "{refused:?}");
    assert_eq!(refused.digit, Some(DigitAnimation::Refused("sleep".into())));
    assert_eq!(refused.refused, None, "no Behavior was proposed");
    assert_eq!(refused.cue, None, "a refusal plays no Poke");
    assert_eq!(
        refused.animation, "jump",
        "the refusal does not replace the flight"
    );
}

/// Every variant of `$enum`. The match has no wildcard, so a new
/// variant fails to compile until it is added to this same list,
/// which is also the array the test walks.
macro_rules! every_variant {
    ($enum:ident, $($variant:ident),+ $(,)?) => {{
        let _: fn($enum) = |value| match value {
            $($enum::$variant => {})+
        };
        [$($enum::$variant),+]
    }};
}

fn every_state() -> [State; 6] {
    every_variant!(State, Grounded, Falling, Dragged, Perched, Climbing, Asleep)
}

fn every_primitive() -> [Primitive; 11] {
    every_variant!(
        Primitive, Idle, Walk, Land, Sit, Sleep, React, Talk, Hold, Chase, Jump, Possessed
    )
}

/// Whether possession's controls drive this State. No `_` arm: a new
/// State fails to compile here until it picks a side.
fn state_driven(state: State) -> bool {
    match state {
        // The rest between keys, a fall, a drag, a Perch, Up at a wall.
        State::Grounded | State::Falling | State::Dragged | State::Perched | State::Climbing => {
            true
        }
        // The sprite's own, and possession wakes it.
        State::Asleep => false,
    }
}

/// Whether a control plays this Primitive. No `_` arm, as in
/// `state_driven`.
fn primitive_driven(primitive: Primitive) -> bool {
    match primitive {
        // Idle between keys; Left, Right and Chase; Space and Land;
        // a moving Perch; taking control.
        Primitive::Idle
        | Primitive::Walk
        | Primitive::Chase
        | Primitive::Jump
        | Primitive::Land
        | Primitive::Hold
        | Primitive::Possessed => true,
        // A Behavior composes Sit and Sleep; React and Talk answer a
        // poke and a line, not a key.
        Primitive::Sit | Primitive::Sleep | Primitive::React | Primitive::Talk => false,
    }
}

/// Every Animation a driven State or a control's Primitive draws is
/// in `DRIVEN_ANIMATIONS`, and digits drop each of those except the
/// ones also in `DIGIT_PLAYABLE_ENGINE_ANIMATIONS`. Today that
/// overlap is only `sit`: a Perch draws it, and a digit still plays
/// one pass. `react`, `sleep` and `talk` are playable too, but no
/// control draws them.
#[test]
fn digits_drop_every_animation_the_controls_draw() {
    use crate::possession::{DIGIT_PLAYABLE_ENGINE_ANIMATIONS, DRIVEN_ANIMATIONS};

    let drawn: BTreeSet<&str> = every_state()
        .into_iter()
        .filter(|state| state_driven(*state))
        .map(animation_for)
        .chain(
            every_primitive()
                .into_iter()
                .filter(|primitive| primitive_driven(*primitive))
                .map(animation_of),
        )
        .collect();
    assert_eq!(drawn, BTreeSet::from(DRIVEN_ANIMATIONS));
    let playable_driven: BTreeSet<&str> = drawn
        .intersection(&BTreeSet::from(DIGIT_PLAYABLE_ENGINE_ANIMATIONS))
        .copied()
        .collect();
    assert_eq!(playable_driven, BTreeSet::from(["sit"]));
}

#[test]
fn a_possessed_sprite_never_falls_asleep() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world).with_sleep_after_s((1, 1));

    let frame = engine.tick(&WorldSnapshot {
        elapsed_ms: 5_000,
        ..world.clone()
    });
    assert_eq!(frame.state, State::Grounded, "{frame:?}");
    let frame = engine.tick(&world);
    assert_ne!(frame.state, State::Asleep, "{frame:?}");
}

#[test]
fn possessing_a_sleeping_sprite_wakes_it() {
    let world = on(one_display());
    let mut engine = resting_at(500.0, &world).with_sleep_after_s((1, 1));
    let asleep = engine.tick(&WorldSnapshot {
        elapsed_ms: 1_000,
        ..world.clone()
    });
    assert_eq!(asleep.state, State::Asleep);

    engine.set_possessed(true);
    settle(&mut engine, &world);
    let walking = engine.tick(&with_possession(holding(Walk::Left), &world));
    assert_eq!(walking.velocity.x, -POSSESSED_WALK_SPEED, "{walking:?}");
}

/// The screen edge and the Dock's side stop a possessed walk; neither is
/// climbed while the user steers. The Dock's side stops it half a
/// sprite out, before any of the sprite is behind the Dock.
#[test]
fn a_possessed_walk_into_a_wall_stops_rather_than_climbs() {
    let worlds = [
        (on(one_display()), None),
        (
            WorldSnapshot {
                windows: vec![window(
                    DOCK_PERCH_ID,
                    Rect {
                        x: 700.0,
                        y: 740.0,
                        width: 200.0,
                        height: 60.0,
                    },
                )],
                ..on(one_display())
            },
            Some(700.0 - EDGE_CLEARANCE),
        ),
    ];
    for (world, dock_wall) in worlds {
        let mut engine = possessed_at(500.0, &world);
        let mut last = None;
        for _ in 0..400 {
            let frame = engine.tick(&with_possession(holding(Walk::Right), &world));
            assert_ne!(frame.state, State::Climbing, "{frame:?}");
            assert_eq!(frame.state, State::Grounded, "{frame:?}");
            last = Some(frame);
        }
        let last = last.unwrap();
        assert_eq!(last.velocity.x, 0.0, "stopped at the wall: {last:?}");
        assert_eq!(last.animation, "idle", "standing, not striding: {last:?}");
        if let Some(x) = dock_wall {
            assert_eq!(last.position.x, x, "{last:?}");
        }
    }
}

/// Each edge cues once, on the next tick. A repeat of the same switch,
/// which the menu sends to every other Instance, cues nothing.
#[test]
fn possession_edges_cue_possess_and_unpossess_once() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let cues: Vec<Option<Cue>> = (0..2).map(|_| engine.tick(&world).cue).collect();
    assert_eq!(cues, vec![Some(Cue::Possess), None]);

    engine.set_possessed(true);
    assert_eq!(engine.tick(&world).cue, None, "already possessed");

    engine.set_possessed(false);
    engine.set_possessed(false);
    let cues: Vec<Option<Cue>> = (0..2).map(|_| engine.tick(&world).cue).collect();
    assert_eq!(cues, vec![Some(Cue::Unpossess), None]);
}

/// Possession start plays `possessed`, which a package without that art
/// draws as its `react`. Only the start plays it, not a repeat or the end.
#[test]
fn possession_start_plays_possessed_art_or_react() {
    use crate::character::tests::{declaring, load_manifest};
    use crate::character::REQUIRED_ANIMATIONS;

    let without = load_manifest(&declaring(&REQUIRED_ANIMATIONS)).expect("loads");
    let with = load_manifest(&format!(
        "{}[animations.possessed]\nframes = [\"idle-0.png\"]\n",
        declaring(&REQUIRED_ANIMATIONS)
    ))
    .expect("loads");

    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let started = engine.tick(&world);
    assert_eq!(started.animation, "possessed", "{started:?}");
    let drawn = |character: &crate::character::Character| {
        character
            .draw(started.animation, started.animation_ms, 0, 1.0)
            .expect("draws")
            .animation
            .to_string()
    };
    assert_eq!(drawn(&with), "possessed");
    assert_eq!(drawn(&without), "react");

    for _ in 0..60 {
        engine.tick(&world);
    }
    engine.set_possessed(true);
    let again = engine.tick(&world);
    assert_ne!(again.animation, "possessed", "already possessed: {again:?}");

    engine.set_possessed(false);
    let released = engine.tick(&world);
    assert_ne!(released.animation, "possessed", "{released:?}");
}

/// Nothing held, spelled out because `Intent::default()` is not `const`.
const NO_KEYS: Intent = Intent {
    walk: None,
    climb: false,
    up: false,
    down: false,
    drop: false,
    charging: None,
    launch: None,
    end_possession: false,
    play: None,
};

/// The tick Up goes down.
const UP: Intent = Intent {
    climb: true,
    ..HELD_UP
};

/// The ticks Up stays down after its press.
const HELD_UP: Intent = Intent {
    up: true,
    ..NO_KEYS
};

/// The tick Down goes down.
const DOWN: Intent = Intent {
    drop: true,
    ..HELD_DOWN
};

/// The ticks Down stays down after its press.
const HELD_DOWN: Intent = Intent {
    down: true,
    ..NO_KEYS
};

/// Up climbs where a possessed walk stops: the screen edge, from the
/// floor or a Perch, and the outermost edge when a display above juts
/// out past it. From the gap beside a Dock near the edge, the climb is
/// the screen edge's and never steps onto the Dock's top.
#[test]
fn up_against_a_wall_climbs_it() {
    let dock = window(
        DOCK_PERCH_ID,
        Rect {
            x: 700.0,
            y: 740.0,
            width: 220.0,
            height: 60.0,
        },
    );
    let ledge = window(
        1,
        Rect {
            x: 300.0,
            y: 400.0,
            width: 700.0,
            height: 200.0,
        },
    );
    let jutting = Rect {
        x: 0.0,
        y: -600.0,
        width: 1020.0,
        height: 600.0,
    };
    let worlds = [
        (on(one_display()), 500.0, 1000.0),
        (
            WorldSnapshot {
                windows: vec![ledge],
                ..on(one_display())
            },
            500.0,
            1000.0,
        ),
        (
            WorldSnapshot {
                displays: vec![one_display(), jutting],
                ..on(one_display())
            },
            500.0,
            1020.0,
        ),
        (
            WorldSnapshot {
                windows: vec![dock],
                ..on(one_display())
            },
            960.0,
            1000.0,
        ),
    ];
    for (world, start, wall) in worlds {
        let mut engine = possessed_at(start, &world);
        for _ in 0..400 {
            engine.tick(&with_possession(holding(Walk::Right), &world));
        }
        let against = engine.tick(&world);
        assert_eq!(against.velocity.x, 0.0, "stopped: {against:?}");

        let climbing = engine.tick(&with_possession(UP, &world));
        assert_eq!(climbing.state, State::Climbing, "{climbing:?}");
        assert_eq!(climbing.position.x, wall, "{climbing:?}");
        assert_eq!(climbing.facing, 1.0, "it faces the wall: {climbing:?}");
        let mut below = climbing;
        for _ in 0..30 {
            let higher = engine.tick(&with_possession(HELD_UP, &world));
            assert_eq!(higher.state, State::Climbing, "{higher:?}");
            assert!(higher.position.y < below.position.y, "{higher:?}");
            below = higher;
        }
    }
}

/// A sprite standing at the left edge, still facing right, turns to the
/// wall it climbs.
#[test]
fn up_climbs_a_left_wall_facing_it() {
    let world = on(one_display());
    let mut engine = possessed_at(EDGE_CLEARANCE, &world);
    let standing = engine.tick(&world);
    assert_eq!(standing.facing, 1.0, "{standing:?}");

    let climbing = engine.tick(&with_possession(UP, &world));
    assert_eq!(climbing.state, State::Climbing, "{climbing:?}");
    assert_eq!(climbing.position.x, 0.0, "{climbing:?}");
    assert_eq!(climbing.facing, -1.0, "{climbing:?}");
}

/// Climbing the right wall, Left lets go and Space jumps off it. Both
/// carry the sprite away from the wall and land it on the floor.
#[test]
fn an_arrow_away_or_space_takes_a_climber_off_the_wall() {
    let world = on(one_display());
    let floor = one_display().bottom();
    let climbing = || {
        let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
        engine.tick(&world);
        let climbing = engine.tick(&with_possession(UP, &world));
        assert_eq!(climbing.state, State::Climbing, "{climbing:?}");
        for _ in 0..20 {
            engine.tick(&world);
        }
        engine
    };

    let mut engine = climbing();
    let into = engine.tick(&with_possession(holding(Walk::Right), &world));
    assert_eq!(into.state, State::Climbing, "into the wall: {into:?}");

    let mut engine = climbing();
    let let_go = engine.tick(&with_possession(holding(Walk::Left), &world));
    assert_eq!(let_go.state, State::Falling, "{let_go:?}");
    assert_eq!(let_go.facing, -1.0, "{let_go:?}");
    assert_eq!(let_go.velocity.x, -POSSESSED_WALK_SPEED, "{let_go:?}");
    let landed = flight(&mut engine, &world).pop().unwrap();
    assert_eq!(landed.position.y, floor, "{landed:?}");
    assert!(landed.position.x < 1000.0, "off the wall: {landed:?}");

    let mut engine = climbing();
    let jumped = engine.tick(&with_possession(launching(released_after(500)), &world));
    assert_eq!(jumped.state, State::Falling, "{jumped:?}");
    assert!(jumped.velocity.y < 0.0, "it jumps up: {jumped:?}");
    assert_eq!(jumped.facing, -1.0, "{jumped:?}");
    assert_eq!(jumped.velocity.x, -POSSESSED_WALK_SPEED, "{jumped:?}");
    let frames = flight(&mut engine, &world);
    assert!(peak(&frames) < jumped.position.y, "it rose: {jumped:?}");
    let landed = frames.last().unwrap();
    assert_eq!(landed.position.y, floor, "{landed:?}");
    assert!(
        landed.position.x < 1000.0 - POSSESSED_WALK_SPEED / 4.0,
        "{landed:?}"
    );
}

/// A climb is steered as a walk is: it moves under a held key and
/// keeps its hold of the wall, still, under none or both.
#[test]
fn a_possessed_climber_moves_only_while_up_or_down_is_held() {
    let world = on(one_display());
    let both = Intent {
        up: true,
        ..HELD_DOWN
    };
    let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
    engine.tick(&world);
    let mut last = engine.tick(&with_possession(UP, &world));
    assert_eq!(last.state, State::Climbing, "{last:?}");

    let steps = [
        (HELD_UP, -1.0),
        (HELD_UP, -1.0),
        (Intent::default(), 0.0),
        (HELD_DOWN, 1.0),
        (both, 0.0),
        (HELD_UP, -1.0),
    ];
    for (keys, direction) in steps {
        for _ in 0..10 {
            let frame = engine.tick(&with_possession(keys, &world));
            assert_eq!(frame.state, State::Climbing, "{keys:?} {frame:?}");
            let moved = frame.position.y - last.position.y;
            let went = if moved == 0.0 { 0.0 } else { moved.signum() };
            assert_eq!(went, direction, "{keys:?} {frame:?}");
            last = frame;
        }
    }
}

/// Handed back mid-wall with nothing held, it climbs on by itself.
#[test]
fn a_climber_let_out_of_possession_climbs_on() {
    let world = on(one_display());
    let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
    engine.tick(&world);
    engine.tick(&with_possession(UP, &world));
    let held = engine.tick(&world);
    assert_eq!(engine.tick(&world).position, held.position, "possessed");
    engine.set_possessed(false);
    let mut below = held;
    for _ in 0..10 {
        let higher = engine.tick(&world);
        assert_eq!(higher.state, State::Climbing, "{higher:?}");
        assert!(higher.position.y < below.position.y, "{higher:?}");
        below = higher;
    }
}

/// The art holds its frame with the climber, as it does under a Poke.
#[test]
fn a_possessed_climber_holding_still_holds_its_frame() {
    let world = on(one_display());
    let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
    settle(&mut engine, &world);
    engine.tick(&with_possession(UP, &world));
    let moving = engine.tick(&with_possession(HELD_UP, &world));
    let still = engine.tick(&world);
    let stiller = engine.tick(&world);
    assert_eq!(moving.animation, "climb", "{moving:?}");
    assert_eq!(still.animation_ms, moving.animation_ms, "{still:?}");
    assert_eq!(stiller.animation_ms, moving.animation_ms, "{stiller:?}");
    let resumed = engine.tick(&with_possession(HELD_UP, &world));
    assert!(resumed.animation_ms > moving.animation_ms, "{resumed:?}");
}

/// Up held to the top of the display stops there, still on the wall:
/// letting go would drop the sprite to the floor under the user's key.
#[test]
fn a_possessed_climber_holds_at_the_top_of_the_display() {
    let world = on(one_display());
    let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
    engine.tick(&world);
    let start = engine.tick(&with_possession(UP, &world));
    let mut top = start.clone();
    for _ in 0..400 {
        top = engine.tick(&with_possession(HELD_UP, &world));
        assert_eq!(top.state, State::Climbing, "{top:?}");
    }
    assert!(top.position.y < start.position.y - 500.0, "{top:?}");
    let held = engine.tick(&with_possession(HELD_UP, &world));
    assert_eq!(held.position, top.position, "{held:?}");
    assert_eq!(held.animation_ms, top.animation_ms, "{held:?}");

    let mut above = held;
    for _ in 0..10 {
        let lower = engine.tick(&with_possession(HELD_DOWN, &world));
        assert_eq!(lower.state, State::Climbing, "{lower:?}");
        assert!(lower.position.y > above.position.y, "{lower:?}");
        above = lower;
    }
}

/// Possession that finds the sprite already climbing takes the climb
/// over: still under no key, and up under a held Up with no press.
#[test]
fn possessing_a_climber_holds_it_until_up_is_held() {
    let world = on(one_display());
    let mut engine = a_character_at(Point { x: 900.0, y: 400.0 });
    engine.tick(&WorldSnapshot {
        cursor: Point { x: 900.0, y: 400.0 },
        verbs: vec![Verb::Grab],
        ..world.clone()
    });
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point { x: 2000.0, y: 0.0 },
        }],
        ..world.clone()
    });
    let mut climbing = engine.tick(&world);
    while climbing.state == State::Falling {
        climbing = engine.tick(&world);
    }
    assert_eq!(climbing.state, State::Climbing, "{climbing:?}");

    engine.set_possessed(true);
    let held = engine.tick(&world);
    assert_eq!(held.state, State::Climbing, "{held:?}");
    assert_eq!(engine.tick(&world).position, held.position);
    let higher = engine.tick(&with_possession(HELD_UP, &world));
    assert_eq!(higher.state, State::Climbing, "{higher:?}");
    assert!(higher.position.y < held.position.y, "{higher:?}");
}

/// Down the wall ends on what is under it, the floor or a Perch, and a
/// Down still held there neither pushes on nor drops through.
#[test]
fn climbing_down_steps_onto_what_is_under_the_wall() {
    let ledge = window(
        1,
        Rect {
            x: 300.0,
            y: 400.0,
            width: 700.0,
            height: 200.0,
        },
    );
    let perched = WorldSnapshot {
        windows: vec![ledge],
        ..on(one_display())
    };
    let worlds = [
        (on(one_display()), State::Grounded, 800.0),
        (perched, State::Perched, 400.0),
    ];
    for (world, standing, y) in worlds {
        let mut engine = possessed_at(1000.0 - EDGE_CLEARANCE, &world);
        engine.tick(&world);
        engine.tick(&with_possession(UP, &world));
        for _ in 0..30 {
            engine.tick(&with_possession(HELD_UP, &world));
        }
        let mut frame = engine.tick(&with_possession(DOWN, &world));
        assert_eq!(frame.state, State::Climbing, "{frame:?}");
        for _ in 0..60 {
            frame = engine.tick(&with_possession(HELD_DOWN, &world));
        }
        assert_eq!(frame.state, standing, "{frame:?}");
        assert_eq!(frame.position.y, y, "{frame:?}");
    }
}

#[test]
fn up_with_no_wall_beside_does_nothing() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    let standing = engine.tick(&world);
    let frame = engine.tick(&with_possession(UP, &world));
    assert_eq!(frame.state, State::Grounded, "{frame:?}");
    assert_eq!(frame.position, standing.position, "{frame:?}");
}

/// Down drops through the Perch underfoot, and the fall lands as any
/// fall does, on the floor below.
#[test]
fn down_on_a_perch_drops_through_it() {
    let world = WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 300.0,
                y: 400.0,
                width: 400.0,
                height: 200.0,
            },
        )],
        ..on(one_display())
    };
    let mut engine = possessed_at(500.0, &world);
    let perched = engine.tick(&world);
    assert_eq!(perched.state, State::Perched, "{perched:?}");

    let dropped = engine.tick(&with_possession(DOWN, &world));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    let landed = flight(&mut engine, &world).pop().unwrap();
    assert_eq!(landed.state, State::Grounded, "{landed:?}");
    assert_eq!(landed.position.y, one_display().height, "{landed:?}");
    assert_eq!(landed.animation, "land", "{landed:?}");
}

/// A Down held through the fall stops on the next Perch: only a press
/// drops, or one hold would go through every Perch to the floor.
#[test]
fn a_held_down_drops_through_one_perch_only() {
    let ledge = |id, y| {
        window(
            id,
            Rect {
                x: 300.0,
                y,
                width: 400.0,
                height: 100.0,
            },
        )
    };
    let world = WorldSnapshot {
        windows: vec![ledge(1, 300.0), ledge(2, 500.0)],
        ..on(one_display())
    };
    let mut engine = possessed_at(500.0, &world);
    let perched = engine.tick(&world);
    assert_eq!(perched.position.y, 300.0, "{perched:?}");

    let dropped = engine.tick(&with_possession(DOWN, &world));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    let held = with_possession(HELD_DOWN, &world);
    flight(&mut engine, &held);
    for _ in 0..30 {
        let frame = engine.tick(&held);
        assert_eq!(frame.state, State::Perched, "{frame:?}");
        assert_eq!(frame.position.y, 500.0, "{frame:?}");
    }
}

/// Down on the floor or the Dock does nothing: the Dock hides what
/// falls behind it.
#[test]
fn down_on_the_floor_or_the_dock_does_nothing() {
    let dock = WorldSnapshot {
        windows: vec![window(DOCK_PERCH_ID, dock())],
        ..on(one_display())
    };
    for world in [on(one_display()), dock] {
        let mut engine = possessed_at(500.0, &world);
        let standing = engine.tick(&world);
        let frame = engine.tick(&with_possession(DOWN, &world));
        assert_eq!(frame.state, standing.state, "{frame:?}");
        assert_eq!(frame.position, standing.position, "{frame:?}");
    }
}

#[test]
fn ending_the_possession_hands_the_sprite_back() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    engine.set_possessed(false);
    assert!(!engine.possessed());
    let frame = engine.tick(&with_possession(holding(Walk::Right), &world));
    assert_eq!(frame.velocity.x, 0.0, "keys move it no more: {frame:?}");
}

/// Ending the possession lets go of every key, so a possessed walk stops
/// where it is rather than striding on to the edge and climbing it.
#[test]
fn ending_the_possession_mid_walk_stands_the_sprite_still() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    for _ in 0..5 {
        engine.tick(&with_possession(holding(Walk::Right), &world));
    }
    engine.set_possessed(false);

    let x = engine.feet().x;
    for _ in 0..300 {
        let frame = engine.tick(&with_possession(holding(Walk::Right), &world));
        assert_eq!(frame.velocity.x, 0.0, "{frame:?}");
        assert_eq!(frame.position.x, x, "{frame:?}");
        assert_eq!(frame.state, State::Grounded, "{frame:?}");
        assert_ne!(frame.animation, "walk", "{frame:?}");
    }
}

/// Mid-air, the drift stops as letting go of the arrow stops it, and
/// the fall lands straight down.
#[test]
fn ending_the_possession_mid_jump_stops_the_drift() {
    let world = on(one_display());
    let mut engine = possessed_at(500.0, &world);
    engine.tick(&with_possession(launching(released_after(1_000)), &world));
    let steered = engine.tick(&with_possession(holding(Walk::Right), &world));
    assert_eq!(steered.velocity.x, POSSESSED_WALK_SPEED, "{steered:?}");
    engine.set_possessed(false);

    let x = engine.feet().x;
    let frames = flight(&mut engine, &world);
    let drifting = frames.iter().find(|frame| frame.velocity.x != 0.0);
    assert_eq!(drifting, None);
    assert_eq!(frames.last().unwrap().position.x, x, "straight down");
    assert_eq!(engine.tick(&world).velocity.x, 0.0);
}

/// A full bar aims at the height of the display under the feet. The
/// ceiling still stops them where a climb lets go.
#[test]
fn a_full_bar_reaches_the_usable_top_of_displays_of_two_heights() {
    let short = monitor(0.0, 0.0, 1000.0, 800.0);
    let tall = monitor(0.0, 0.0, 1000.0, 1600.0);
    let mut launch_speeds = Vec::new();
    let half_step = GRAVITY * f64::from(FRAME_MS) / 1000.0 / 2.0;
    let for_height =
        |height: f64| half_step + (half_step * half_step + 2.0 * GRAVITY * height).sqrt();

    for display in [short, tall] {
        let world = on(display);
        let mut engine = possessed_at(500.0, &world);
        let floor = engine.position.y;
        let usable_top =
            ceiling_over(500.0, &world, engine.ceiling_clearance()).expect("over a display");

        let launched = engine.tick(&with_possession(launching(released_after(1_000)), &world));
        launch_speeds.push(-launched.velocity.y);
        assert!(
            (-launched.velocity.y - for_height(display.height)).abs() < 0.01,
            "a full bar asks for the display height {}: {launched:?}",
            display.height
        );
        let frames = flight(&mut engine, &world);

        assert!(
            (peak(&frames) - usable_top).abs() < 1.0,
            "feet at {} reach the usable top {usable_top} from {floor}",
            peak(&frames)
        );
    }
    assert!(
        launch_speeds[1] > launch_speeds[0],
        "a taller display launches harder: {launch_speeds:?}"
    );
}
