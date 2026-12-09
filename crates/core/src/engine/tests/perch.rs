//! Perching on window tops, the Dock and narrow displays, and riding a Perch.
use super::*;

/// The Dock is drawn in front of the sprite, so its side is a wall to a
/// floor walk: the walk turns half a sprite out from it, and never climbs
/// it onto the top.
#[test]
fn a_walk_into_the_dock_turns_at_its_side() {
    let dock = dock();
    let wall = dock.x - EDGE_CLEARANCE;
    let mut engine = a_character_at(Point { x: 300.0, y: 0.0 });
    settle(&mut engine, &dock_snapshot(100));
    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..dock_snapshot(16)
    });

    for _ in 0..400 {
        let frame = engine.tick(&dock_snapshot(16));
        assert_eq!(frame.state, State::Grounded, "{frame:?}");
        assert!(frame.position.x <= wall, "behind the Dock: {frame:?}");
        if frame.velocity.x < 0.0 {
            assert_eq!(frame.position.x, wall, "turned at the side: {frame:?}");
            assert_eq!(frame.facing, -1.0, "{frame:?}");
            return;
        }
    }
    panic!("the walk never turned at the Dock");
}

/// The wall is the floor's. A walk along a window whose top is lower than
/// the Dock's goes on past the line a floor walk turns at.
#[test]
fn a_perched_walk_below_the_dock_top_goes_past_its_side() {
    let low = Rect {
        x: 100.0,
        y: 750.0,
        width: 600.0,
        height: 50.0,
    };
    let world = |elapsed_ms| WorldSnapshot {
        windows: vec![window(DOCK_PERCH_ID, dock()), window(1, low)],
        ..snapshot(elapsed_ms)
    };
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    let landed = settle(&mut engine, &world(100));
    assert_eq!((landed.state, landed.position.y), (State::Perched, low.y));
    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..world(16)
    });

    for _ in 0..400 {
        let frame = engine.tick(&world(16));
        assert!(frame.velocity.x >= 0.0, "turned on the window: {frame:?}");
        if frame.state == State::Perched && frame.position.x > dock().x - EDGE_CLEARANCE {
            return;
        }
    }
    panic!("the walk never went past the Dock's side");
}

/// Standing on the Dock's top is standing above its side, not behind it.
#[test]
fn a_walk_along_the_dock_top_meets_no_wall() {
    let mut engine = a_character_at(Point { x: 500.0, y: 0.0 });
    let landed = settle(&mut engine, &dock_snapshot(100));
    assert_eq!(
        (landed.state, landed.position.y),
        (State::Perched, dock().y)
    );
    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..dock_snapshot(16)
    });

    for _ in 0..20 {
        let frame = engine.tick(&dock_snapshot(16));
        assert_ne!(frame.state, State::Climbing, "{frame:?}");
        assert_eq!(frame.position.y, dock().y, "{frame:?}");
    }
}

/// Let go over the Dock below its top, the sprite falls behind it. Once it
/// comes to rest there it stands on the Dock's top at the same x, where it
/// can be seen and grabbed, rather than being pulled out sideways.
#[test]
fn a_sprite_let_go_behind_the_dock_comes_to_rest_on_its_top() {
    let mut engine = a_character_at(Point { x: 300.0, y: 0.0 });
    settle(&mut engine, &dock_snapshot(100));
    carry(
        &mut engine,
        Point { x: 480.0, y: 760.0 },
        &dock_snapshot(16),
    );

    let frame = settle(&mut engine, &dock_snapshot(16));
    assert_eq!(frame.state, State::Perched, "{frame:?}");
    assert_eq!(
        frame.position,
        Point {
            x: 480.0,
            y: dock().y
        }
    );
}

/// An autohidden Dock slides out around whatever stands there, asleep
/// included. The sprite now behind it ends up on its top, awake or not.
#[test]
fn a_dock_that_slides_out_around_a_sleeping_sprite_puts_it_on_the_top() {
    let mut engine = Engine::new(Point { x: 450.0, y: 0.0 })
        .with_behaviors(declared_behaviors())
        .with_sleep_after_s((1, 1))
        .with_sleep_for_s((30, 30));
    settle(&mut engine, &snapshot(100));
    let asleep = engine.tick(&snapshot(1_000));
    assert_eq!(asleep.state, State::Asleep, "{asleep:?}");

    let frame = settle(&mut engine, &dock_snapshot(16));
    assert!(
        matches!(frame.state, State::Perched | State::Asleep),
        "{frame:?}"
    );
    assert_eq!(
        frame.position,
        Point {
            x: 450.0,
            y: dock().y
        }
    );
}

/// Behind the Dock means on the Dock's own display. A display stacked below
/// shares its x-range, and a sprite on that floor is behind none of it.
#[test]
fn a_sprite_on_a_display_below_the_docks_is_not_behind_the_dock() {
    let below = Rect {
        x: 0.0,
        y: 800.0,
        width: 1000.0,
        height: 800.0,
    };
    let stacked = WorldSnapshot {
        displays: vec![one_display(), below],
        ..dock_snapshot(16)
    };
    let standing = Point {
        x: 500.0,
        y: below.bottom(),
    };

    let mut engine = a_character_at(standing);
    for _ in 0..80 {
        let frame = engine.tick(&stacked);
        assert_eq!(frame.state, State::Grounded, "{frame:?}");
        assert_eq!(frame.position, standing, "{frame:?}");
    }
}

/// Walking away from the Dock is not walking into it. From the gap beside
/// it the walk reaches the display edge and climbs it past the Dock's top,
/// with nothing pulling it back or stepping it onto the Dock.
#[test]
fn a_walk_from_beside_the_dock_reaches_the_display_edge() {
    for (world, start, heading, edge) in docks_near_an_edge() {
        let dock = dock_in(&world).unwrap();
        let mut engine = a_character_at(Point { x: start, y: 0.0 });
        let landed = settle(
            &mut engine,
            &WorldSnapshot {
                elapsed_ms: 100,
                ..world.clone()
            },
        );
        assert_eq!(landed.state, State::Grounded, "{landed:?}");
        engine.tick(&WorldSnapshot {
            proposal: Some(BehaviorProposal {
                behavior: "walk".to_string(),
                dialogue: None,
                direction: Some(heading),
                source: AnimationSource::LocalDirector,
            }),
            ..world.clone()
        });

        let mut climbed_past_the_top = false;
        for _ in 0..400 {
            let frame = engine.tick(&world);
            assert_ne!(frame.state, State::Perched, "on the Dock: {frame:?}");
            if frame.state == State::Climbing {
                assert_eq!(frame.position.x, edge, "{frame:?}");
                climbed_past_the_top |= frame.position.y < dock.y;
            }
            if climbed_past_the_top {
                break;
            }
        }
        assert!(climbed_past_the_top, "never climbed the edge past the Dock");
    }
}

/// Let go beside the Dock, in the gap, in the half sprite just out from
/// its side, or level with the side itself, the sprite lands where it was
/// let go and stays there.
#[test]
fn a_sprite_let_go_beside_the_dock_stays_where_it_lands() {
    for (world, start, ..) in docks_near_an_edge() {
        let dock = dock_in(&world).unwrap();
        let side = if start > dock.x {
            dock.x + dock.width
        } else {
            dock.x
        };
        let margin = side + (start - side).signum() * 10.0;
        for x in [start, margin, side] {
            let mut engine = a_character_at(Point { x: 500.0, y: 0.0 });
            settle(&mut engine, &world);
            carry(&mut engine, Point { x, y: 770.0 }, &world);

            let frame = settle(&mut engine, &world);
            assert_eq!(frame.state, State::Grounded, "{frame:?}");
            assert_eq!(frame.position, Point { x, y: 800.0 }, "{frame:?}");
        }
    }
}

/// A move sent behind the Dock arrives where a walk would turn, half a
/// sprite out from its side, as it would at a display edge.
#[test]
fn a_move_to_behind_the_dock_stops_at_its_side() {
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    settle(&mut engine, &dock_snapshot(100));
    engine
        .start_move(
            MoveRequest::To(GlobalX::new(500.0).unwrap()),
            AnimationSource::AiMcp,
        )
        .expect("a grounded sprite takes a move");

    let frame = settle(&mut engine, &dock_snapshot(100));
    assert_eq!(frame.state, State::Grounded, "{frame:?}");
    let wall = dock().x - EDGE_CLEARANCE;
    assert!(
        (wall - ARRIVAL_THRESHOLD..=wall).contains(&frame.position.x),
        "arrived short of the side: {frame:?}"
    );
    assert_eq!(frame.velocity.x, 0.0, "{frame:?}");
}

/// A wake is not an arrival only because the sprite is put straight back
/// on the footing it fell asleep on. Woken with that footing gone, it is
/// in the air, and the landing at the end of the fall is a real one.
#[test]
fn a_sprite_woken_with_its_perch_gone_still_lands() {
    let perch = window(
        2,
        Rect {
            x: 0.0,
            y: 400.0,
            width: 1000.0,
            height: 200.0,
        },
    );
    let resting = WorldSnapshot {
        windows: vec![perch],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });
    assert_eq!(settle(&mut engine, &resting).state, State::Perched);
    engine.set_sleep_after_s((1, 1));
    engine.set_sleep_for_s((600, 600));
    assert_eq!(
        engine
            .tick(&WorldSnapshot {
                elapsed_ms: 1_000,
                ..resting
            })
            .state,
        State::Asleep
    );

    // Woken by a Summon in the tick the window it stood on goes.
    let woken = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Summon],
        ..snapshot(100)
    });
    assert_eq!(woken.state, State::Falling, "there is nothing under it");
    assert_ne!(woken.animation, "land", "it has not arrived anywhere yet");

    let arrived = (0..40)
        .map(|_| engine.tick(&snapshot(100)))
        .find(|frame| frame.state == State::Grounded)
        .expect("it reaches the floor");
    assert_eq!(
        arrived.animation, "land",
        "and the floor it reaches is an arrival like any other"
    );
}

/// The dead zone is the Character's own height, not the tallest one
/// anybody ships. A 64-point character needs 32 above its feet, so a title
/// bar at y=80 holds it.
#[test]
fn a_short_character_perches_where_a_tall_one_may_not() {
    let world = perch_at_height(80.0);

    let (short_state, short_y) = dropped_onto(
        Engine::new(Point { x: 500.0, y: 0.0 }).with_sprite_height(64.0),
        &world,
    );
    let (tall_state, _) = dropped_onto(
        Engine::new(Point { x: 500.0, y: 0.0 }).with_sprite_height(300.0),
        &world,
    );

    assert_eq!(
        short_state,
        State::Perched,
        "64-point art needs 32 above it"
    );
    assert_eq!(short_y, 80.0, "it should be standing on the title bar");
    assert_eq!(
        tall_state,
        State::Grounded,
        "300-point art needs 150 above it, which y=80 does not leave"
    );
}

/// Both ends, because a walk that only ever goes one way would leave the
/// other end untested. Which way it goes is the way it was already
/// heading, so the throw that puts it on the Perch also aims the walk.
#[test]
fn the_sprite_walks_off_either_end_of_a_perch() {
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    settle(&mut engine, &a_long_perch());

    let off_the_right = walked_off(&mut engine);
    assert!(
        off_the_right.position.x > 900.0,
        "past the window's right edge: {off_the_right:?}"
    );
    assert_eq!(off_the_right.state, State::Grounded);
    assert_eq!(off_the_right.position.y, 800.0, "down on the floor");

    // Thrown back onto the Perch leftwards, so it walks off the other end.
    let mut engine = a_character_at(Point { x: 800.0, y: 100.0 });
    engine.tick(&WorldSnapshot {
        cursor: Point { x: 800.0, y: 100.0 },
        verbs: vec![Verb::Grab],
        ..a_long_perch()
    });
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point { x: -300.0, y: 0.0 },
        }],
        ..a_long_perch()
    });
    let perched = settle(&mut engine, &a_long_perch());
    assert_eq!(perched.state, State::Perched, "back on it: {perched:?}");

    let off_the_left = walked_off(&mut engine);
    assert!(
        off_the_left.position.x < 100.0,
        "past the window's left edge: {off_the_left:?}"
    );
    assert_eq!(off_the_left.state, State::Grounded);
    assert_eq!(off_the_left.position.y, 800.0);
}

/// The other half of what makes a window the sprite's footing: it has to
/// have come to contain it. A window floating clear above the Perch is not
/// something the sprite is inside, so not something to be lifted onto.
#[test]
fn a_window_floating_above_the_perch_is_not_footing() {
    let world = || WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 1000.0,
                    height: 150.0,
                },
            ),
            window(
                2,
                Rect {
                    x: 0.0,
                    y: 400.0,
                    width: 1000.0,
                    height: 200.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 300.0 });

    let perched = settle(&mut engine, &world());
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0, "the edge below it");

    let frames: Vec<Frame> = (0..10).map(|_| engine.tick(&world())).collect();
    assert!(
        frames.iter().all(|frame| frame.position.y == 400.0),
        "and it stays there rather than being hoisted to the one above: {frames:?}"
    );
}

#[test]
fn the_sprite_perches_on_a_window_top_edge_and_falls_when_the_window_goes() {
    let window = WorldSnapshot {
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
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });

    let perched = settle(&mut engine, &window);
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0, "the window's top edge");

    let dropped = engine.tick(&snapshot(100));
    assert_eq!(dropped.state, State::Falling);

    let landed = settle(&mut engine, &snapshot(100));
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(landed.position.y, 800.0);
}

/// The sibling of the window closing: the window is still there, it has
/// simply been yanked elsewhere in one poll. A slow drag is ridden, so
/// what drops the sprite here is the speed, not the move.
#[test]
fn a_perch_yanked_out_from_under_the_sprite_drops_it() {
    let window = |x: f64| WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x,
                y: 400.0,
                width: 300.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });

    let perched = settle(&mut engine, &window(50.0));
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0);

    // The same window, yanked out from under it rather than closed.
    let dropped = engine.tick(&window(600.0));
    assert_eq!(dropped.state, State::Falling);

    let landed = settle(&mut engine, &window(600.0));
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(landed.position.y, 800.0, "down to the floor it left");
}

/// A Perch dragged slowly is still underfoot. The sprite keeps the
/// place it had on the edge rather than falling through the window that
/// now contains it.
#[test]
fn the_sprite_rides_a_slowly_dragged_perch() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    let perched = settle(&mut engine, &perch(50.0, 400.0));
    assert_eq!(perched.state, State::Perched);
    let offset_x = perched.position.x - 50.0;

    let up = engine.tick(&perch(50.0, 380.0));
    assert_eq!(up.state, State::Perched, "up with the window: {up:?}");
    assert_eq!(
        up.position,
        Point {
            x: perched.position.x,
            y: 380.0
        }
    );
    assert_eq!(up.animation, "hold");
    assert!(up.riding, "the Shell polls fast only while this is set");
    assert_eq!(
        up.velocity,
        Point::default(),
        "#85 sub-decision 2: the ride is a position offset, so flinging a \
         window must not launch the sprite ballistically"
    );

    let across = engine.tick(&perch(70.0, 380.0));
    assert_eq!(across.state, State::Perched, "sideways: {across:?}");
    assert_eq!(
        across.position,
        Point {
            x: 70.0 + offset_x,
            y: 380.0
        }
    );
    assert_eq!(across.animation, "hold");
    assert_eq!(across.velocity, Point::default());

    let down = engine.tick(&perch(70.0, 400.0));
    assert_eq!(down.state, State::Perched, "down with the window: {down:?}");
    assert_eq!(
        down.position,
        Point {
            x: 70.0 + offset_x,
            y: 400.0
        }
    );
    assert_eq!(down.animation, "hold");
    assert_eq!(down.velocity, Point::default());
}

/// Window geometry is reused between polls. The sprite has to keep
/// the last Perch velocity on those ticks, or it hitch-steps at the poll
/// rate while the window itself slides every frame.
#[test]
fn the_sprite_coasts_with_the_perch_between_polls() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    let mut moving = perch(50.0, 380.0);
    moving.poll_generation = 1;
    let caught_up = engine.tick(&moving);
    assert_eq!(caught_up.position.y, 380.0);
    assert_eq!(caught_up.animation, "hold");

    // Same rectangle, same generation: the assembler has not read again.
    // 20 points in 100 ms is 200 points/s, so 16 ms is 3.2 points further.
    moving.elapsed_ms = 16;
    let coasting = engine.tick(&moving);
    assert_eq!(coasting.state, State::Perched, "{coasting:?}");
    assert_eq!(coasting.animation, "hold");
    assert!(
        (coasting.position.y - 376.8).abs() < 1e-9,
        "it continues at the Perch's last speed, not waiting for the next poll: {coasting:?}"
    );
}

/// A Perch that is speeding up is not at constant velocity between
/// polls. Coasting with the last acceleration keeps the sprite on the
/// window instead of hitching every time a new sample snaps it back.
#[test]
fn the_sprite_coasts_with_the_perch_acceleration_between_polls() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    let mut first = perch(50.0, 390.0);
    first.poll_generation = 1;
    assert_eq!(engine.tick(&first).position.y, 390.0);

    // 10 points, then 20: -100 points/s, then -200. Acceleration is
    // -1000 points/s² — under the yank gate, so it still rides.
    let mut faster = perch(50.0, 370.0);
    faster.poll_generation = 2;
    assert_eq!(engine.tick(&faster).position.y, 370.0);

    faster.elapsed_ms = 16;
    let coasting = engine.tick(&faster);
    assert_eq!(coasting.state, State::Perched, "{coasting:?}");
    assert_eq!(coasting.animation, "hold");
    // v Δt + ½ a Δt² = -200·0.016 + ½·(-1000)·0.016² = -3.328
    assert!(
        (coasting.position.y - 366.672).abs() < 1e-9,
        "it continues at the last speed and acceleration: {coasting:?}"
    );
}

/// The ride ends when the Perch is still. Holding on is the motion,
/// not a new way to sit.
#[test]
fn a_still_perch_returns_the_sprite_to_sitting() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));
    assert_eq!(engine.tick(&perch(50.0, 380.0)).animation, "hold");

    let still = engine.tick(&perch(50.0, 380.0));
    assert_eq!(still.state, State::Perched);
    assert_eq!(still.position.y, 380.0);
    assert_eq!(still.animation, "sit");
    assert!(!still.riding);
}

/// A sprite that rests quietly on a Perch for a while idles in
/// place rather than staying in sit. Still Perched, same edge, but idle
/// art and idle life can run.
#[test]
fn a_perched_sprite_idles_after_resting_quietly() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    // Fresh perch rest: a Poke resets the timer. Wait for the reaction
    // to finish, then the sprite sits.
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..perch(50.0, 400.0)
    });
    engine.tick(&WorldSnapshot {
        elapsed_ms: PRIMITIVE_MS,
        ..perch(50.0, 400.0)
    });
    let fresh_rest = engine.tick(&perch(50.0, 400.0));
    assert_eq!(fresh_rest.animation, "sit", "sit after reset");

    // Accumulate time in one large tick, just under the threshold.
    let nearly_idle = engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS - 101,
        ..perch(50.0, 400.0)
    });
    assert_eq!(nearly_idle.state, State::Perched);
    assert_eq!(nearly_idle.animation, "sit", "not idle yet");

    // One more tick crosses the threshold.
    let idling = engine.tick(&WorldSnapshot {
        elapsed_ms: 100,
        ..perch(50.0, 400.0)
    });
    assert_eq!(idling.state, State::Perched, "still Perched");
    assert_eq!(idling.animation, "idle", "now idle after the timer");
}

/// The timer resets when the sprite walks, so a stroll interrupted
/// by rest briefly shows sit again before idling.
#[test]
fn perched_idle_timer_resets_when_walking() {
    let mut engine = a_character_at(Point { x: 200.0, y: 0.0 });
    settle(&mut engine, &a_long_perch());

    engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..a_long_perch()
    });
    assert_eq!(
        engine.tick(&a_long_perch()).animation,
        "idle",
        "idling after rest"
    );

    let proposing_walk = engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..a_long_perch()
    });
    assert_eq!(proposing_walk.animation, "walk");

    let walking_tick = engine.tick(&a_long_perch());
    assert_eq!(walking_tick.animation, "walk", "walking continues");

    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..a_long_perch()
    });
    engine.tick(&WorldSnapshot {
        elapsed_ms: PRIMITIVE_MS,
        ..a_long_perch()
    });
    let resting = engine.tick(&a_long_perch());
    assert_eq!(resting.animation, "sit", "back to sit after walk stops");

    engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..a_long_perch()
    });
    let idling_again = engine.tick(&a_long_perch());
    assert_eq!(idling_again.animation, "idle", "idle after rest again");
}

/// A moving perch under an asleep sprite does not wake it. Sleep
/// countdown keeps running; window motion is not a user interaction.
#[test]
fn asleep_sprite_stays_asleep_while_its_perch_moves() {
    let mut engine = a_resting_sprite()
        .with_sleep_after_s((1, 1))
        .with_sleep_for_s((30, 30));
    settle(&mut engine, &perch(50.0, 400.0));
    let asleep = engine.tick(&WorldSnapshot {
        elapsed_ms: 1_000,
        ..perch(50.0, 400.0)
    });
    assert_eq!(asleep.state, State::Asleep, "asleep first: {asleep:?}");
    let riding = engine.tick(&WorldSnapshot {
        elapsed_ms: 100,
        poll_generation: 1,
        ..perch(90.0, 400.0)
    });
    assert_eq!(
        riding.state,
        State::Asleep,
        "window motion must not wake: {riding:?}"
    );
    assert_ne!(riding.animation, "hold", "no Hold over sleep: {riding:?}");
}

/// The timer resets when riding a moving Perch, so a sprite that
/// lands from a ride shows sit first.
#[test]
fn perched_idle_timer_resets_when_riding() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..perch(50.0, 400.0)
    });
    assert_eq!(
        engine.tick(&perch(50.0, 400.0)).animation,
        "idle",
        "idling after rest"
    );

    let riding = engine.tick(&perch(50.0, 380.0));
    assert_eq!(riding.animation, "hold", "holding the moving Perch");

    let still = engine.tick(&perch(50.0, 380.0));
    assert_eq!(still.animation, "sit", "back to sit after ride ends");
}

/// The sprite sits briefly after a reaction before idling again.
#[test]
fn perched_idle_timer_resets_when_a_behavior_plays() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..perch(50.0, 400.0)
    });
    assert_eq!(
        engine.tick(&perch(50.0, 400.0)).animation,
        "idle",
        "idling after rest"
    );

    let reacting = engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Poke],
        ..perch(50.0, 400.0)
    });
    assert_eq!(reacting.animation, "react");

    engine.tick(&WorldSnapshot {
        elapsed_ms: PRIMITIVE_MS,
        ..perch(50.0, 400.0)
    });
    let resting = engine.tick(&perch(50.0, 400.0));
    assert_eq!(resting.animation, "sit", "back to sit after reaction");
}

/// Landing back on the same edge shows sit first.
#[test]
fn perched_idle_timer_resets_when_leaving_perched() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..perch(50.0, 400.0)
    });
    assert_eq!(
        engine.tick(&perch(50.0, 400.0)).animation,
        "idle",
        "idling after rest"
    );

    let dragged = carry(
        &mut engine,
        Point { x: 100.0, y: 350.0 },
        &perch(50.0, 400.0),
    );
    assert_eq!(dragged.state, State::Dragged);

    settle(&mut engine, &perch(50.0, 400.0));
    let landed = engine.tick(&perch(50.0, 400.0));
    assert_eq!(landed.state, State::Perched);
    assert_eq!(landed.animation, "sit", "sit first after landing");
}

/// The idle timer is much shorter than sleep, so a sprite idles first
/// and sleeps later.
#[test]
fn a_perched_sprite_idles_then_sleeps_if_left_alone() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 }).with_sleep_after_s((10, 10));
    settle(&mut engine, &perch(50.0, 400.0));

    let idling = engine.tick(&WorldSnapshot {
        elapsed_ms: PERCHED_IDLE_AFTER_MS,
        ..perch(50.0, 400.0)
    });
    assert_eq!(idling.state, State::Perched);
    assert_eq!(idling.animation, "idle", "idle before sleep");

    let asleep = engine.tick(&WorldSnapshot {
        elapsed_ms: 10_000,
        ..perch(50.0, 400.0)
    });
    assert_eq!(asleep.state, State::Asleep, "then sleep");
    assert_eq!(asleep.animation, "sleep");
}

/// Matching by size and displacement would take a nearby same-size window
/// and slide the sprite onto it. The ids differ, so the Perch is gone and
/// the sprite falls.
#[test]
fn a_perch_that_closes_is_not_the_same_window_as_one_of_its_size_nearby() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    assert_eq!(
        settle(&mut engine, &perch(50.0, 400.0)).state,
        State::Perched
    );

    let twin = WorldSnapshot {
        windows: vec![window(
            2,
            Rect {
                x: 70.0,
                y: 380.0,
                width: 300.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    };

    let dropped = engine.tick(&twin);
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    assert_eq!(
        settle(&mut engine, &twin).position.y,
        800.0,
        "and down to the floor, not carried onto a window it never stood on"
    );
}

/// Matching the Perch by id carries the sprite on a resized window still
/// under it, and the grip gate still governs how fast the edge may go.
#[test]
fn a_perch_resized_from_its_top_edge_is_ridden_like_one_that_moved() {
    let sized = |y: f64, height: f64| WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 50.0,
                y,
                width: 300.0,
                height,
            },
        )],
        ..snapshot(100)
    };

    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    let perched = settle(&mut engine, &sized(400.0, 200.0));
    assert_eq!(perched.position.y, 400.0);

    // The top border dragged up 20 points: the window grows, the edge
    // moves, and the sprite goes with it.
    let taller = engine.tick(&sized(380.0, 220.0));
    assert_eq!(taller.state, State::Perched, "{taller:?}");
    assert_eq!(taller.position.y, 380.0);
    assert!(taller.riding);

    // The same border yanked 200 points: over the grip, so the sprite is
    // left behind rather than snapped onto the new edge.
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &sized(400.0, 200.0));
    let yanked = engine.tick(&sized(200.0, 400.0));
    assert_eq!(yanked.state, State::Falling, "{yanked:?}");
    assert_eq!(yanked.position.y, 400.0, "left where it stood");
}

/// Maximizing moves the top edge a long way in one step, a yank. The new
/// edge is perfectly good to stand on, so a naive implementation snaps the
/// sprite up to it.
#[test]
fn a_maximized_perch_leaves_the_sprite_behind_rather_than_snapping_it_up() {
    let world = |rect: Rect| WorldSnapshot {
        windows: vec![window(1, rect)],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    assert_eq!(
        settle(
            &mut engine,
            &world(Rect {
                x: 50.0,
                y: 400.0,
                width: 300.0,
                height: 200.0,
            })
        )
        .position
        .y,
        400.0
    );

    // Zoomed to fill the usable frame: the edge lands clear of the
    // ceiling clearance, so it would be a Perch if the sprite could reach.
    let maximized = engine.tick(&world(Rect {
        x: 0.0,
        y: 130.0,
        width: 1000.0,
        height: 670.0,
    }));
    assert_eq!(maximized.state, State::Falling, "{maximized:?}");
    assert_eq!(
        maximized.position.y, 400.0,
        "not snapped onto the new edge at 130"
    );
}

/// A minimized window leaves the window server's on-screen list, so the
/// Engine sees a close. `CGWindowListCopyWindowInfo(.optionOnScreenOnly)`
/// lists the window, and drops it while miniaturized.
#[test]
fn a_minimized_perch_drops_the_sprite_as_a_closed_one_does() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    assert_eq!(
        settle(&mut engine, &perch(50.0, 400.0)).state,
        State::Perched
    );

    let dropped = engine.tick(&snapshot(100));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    assert_eq!(dropped.position.y, 400.0, "left where it stood");
    assert_eq!(settle(&mut engine, &snapshot(100)).position.y, 800.0);
}

/// With its Perch gone the sprite is in the air. A window that comes over
/// it in that same tick is not a rescue: stepping up onto a window is a
/// step up from something.
#[test]
fn a_perch_that_moves_drops_the_sprite_even_as_a_window_arrives_over_it() {
    // Frontmost first: the window that arrives is in front of the Perch.
    let world = |cover_x: f64, perch_x: f64| WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: cover_x,
                    y: 100.0,
                    width: 900.0,
                    height: 500.0,
                },
            ),
            window(
                2,
                Rect {
                    x: perch_x,
                    y: 400.0,
                    width: 300.0,
                    height: 200.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 100.0, y: 150.0 });

    let perched = settle(&mut engine, &world(-1000.0, 50.0));
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0);

    // In one poll: the Perch is dragged away and the other window arrives
    // over where the sprite was standing.
    let dropped = engine.tick(&world(0.0, 600.0));
    assert_eq!(
        dropped.state,
        State::Falling,
        "and not lifted onto the newcomer: {dropped:?}"
    );

    let landed = settle(&mut engine, &world(0.0, 600.0));
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(landed.position.y, 800.0, "down to the floor it left");
}

/// A window only swallows the sprite when it is drawn in front of the Perch
/// the sprite stands on. This one is dragged behind that Perch, so the edge
/// under the sprite stays in plain sight.
#[test]
fn a_window_behind_the_perch_does_not_swallow_the_sprite() {
    let perch = window(
        2,
        Rect {
            x: 200.0,
            y: 400.0,
            width: 400.0,
            height: 200.0,
        },
    );
    // Frontmost first: the Perch is in front, the dragged window behind it.
    let world = |x: f64| WorldSnapshot {
        windows: vec![
            perch,
            window(
                1,
                Rect {
                    x,
                    y: 100.0,
                    width: 900.0,
                    height: 500.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 400.0, y: 150.0 });

    let perched = settle(&mut engine, &world(-1000.0));
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0);

    // Dragged in from the left, under the sprite and over its Perch.
    let covered = engine.tick(&world(0.0));
    assert_eq!(
        covered.position.y, 400.0,
        "still on the edge in front of it: {covered:?}"
    );
    assert_eq!(covered.state, State::Perched);
}

/// A Perch you cannot see is gone: alt-tab puts another window in front and
/// the edge under the sprite disappears. It falls, and is not hoisted onto
/// the raised window's top edge, which already contained it.
#[test]
fn a_window_raised_over_the_perch_drops_the_sprite() {
    let maximized = window(
        1,
        Rect {
            // Its top edge under the menu bar, its bottom on the usable
            // floor.
            x: 0.0,
            y: 30.0,
            width: 1000.0,
            height: 770.0,
        },
    );
    let perch = window(
        2,
        Rect {
            x: 200.0,
            y: 400.0,
            width: 400.0,
            height: 200.0,
        },
    );
    // Frontmost first, so the sprite lands on the Perch in front of the
    // maximized window and is inside that window from the moment it does.
    let world = |windows: Vec<Window>| WorldSnapshot {
        windows,
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 400.0, y: 150.0 });

    let perched = settle(&mut engine, &world(vec![perch, maximized]));
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position.y, 400.0, "the window it fell onto");

    // The user clicks the maximized window, which comes to the front.
    let raised = world(vec![maximized, perch]);
    let frames: Vec<Frame> = (0..40).map(|_| engine.tick(&raised)).collect();
    assert!(
        frames.iter().any(|frame| frame.state == State::Falling),
        "the hidden edge is gone, so it falls: {frames:?}"
    );
    assert!(
        frames.iter().all(|frame| frame.position.y > 30.0),
        "and is not hoisted under the menu bar: {frames:?}"
    );
    let landed = frames.last().expect("forty ticks produce forty frames");
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(landed.position.y, 800.0, "down to the floor: {landed:?}");
}

/// Two edges under one sprite is the arrangement that would have it
/// flicking between them, one per tick, while both windows are open.
#[test]
fn overlapping_windows_resolve_to_one_perch_without_jitter() {
    let mut engine = Engine::new(Point { x: 400.0, y: 0.0 });
    let falling: Vec<Frame> = (0..40)
        .map(|_| engine.tick(&overlapping_windows()))
        .collect();
    let landed = falling.last().expect("forty ticks produce forty frames");

    assert_eq!(landed.state, State::Perched);
    assert_eq!(landed.position.y, 300.0, "the upper of the two edges");
    assert!(
        falling.iter().all(|frame| frame.position.y <= 300.0),
        "and it never fell past that edge to the lower one: {falling:?}"
    );

    let settled: Vec<(Point, State)> = (0..20)
        .map(|_| {
            let frame = engine.tick(&overlapping_windows());
            (frame.position, frame.state)
        })
        .collect();
    assert!(
        settled
            .iter()
            .all(|resting| *resting == (landed.position, landed.state)),
        "it sits still rather than flicking between them: {settled:?}"
    );
}

#[test]
fn an_edge_hidden_behind_the_window_in_front_of_it_is_not_a_perch() {
    // Frontmost first, and the second window's top edge falls inside the
    // first: only its lower half is anywhere on screen.
    let covered = WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 100.0,
                    y: 300.0,
                    width: 800.0,
                    height: 500.0,
                },
            ),
            window(
                2,
                Rect {
                    x: 100.0,
                    y: 600.0,
                    width: 800.0,
                    height: 200.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 400.0 });

    let landed = settle(&mut engine, &covered);
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(
        landed.position.y, 800.0,
        "past the hidden edge and down to the floor: {landed:?}"
    );
}

/// One window straddles two displays of different heights, and the sprite
/// is thrown out over the shorter one, where that edge hangs over nothing.
#[test]
fn an_edge_over_no_display_is_not_a_perch() {
    // Bottom-aligned displays of different heights, the ordinary
    // arrangement: nothing covers x 1000..2000 above y=300.
    let world = WorldSnapshot {
        displays: vec![
            one_display(),
            Rect {
                x: 1000.0,
                y: 300.0,
                width: 1000.0,
                height: 500.0,
            },
        ],
        windows: vec![window(
            1,
            Rect {
                x: 700.0,
                y: 100.0,
                width: 1000.0,
                height: 400.0,
            },
        )],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 900.0, y: 50.0 });
    engine.tick(&WorldSnapshot {
        cursor: Point { x: 900.0, y: 50.0 },
        verbs: vec![Verb::Grab],
        ..world.clone()
    });
    // Thrown right, hard enough to cross onto the shorter display before
    // gravity has taken it down to that display's top.
    engine.tick(&WorldSnapshot {
        verbs: vec![Verb::Throw {
            velocity: Point { x: 2000.0, y: 0.0 },
        }],
        ..world.clone()
    });

    let landed = settle(&mut engine, &world);
    assert_eq!(landed.state, State::Grounded);
    assert!(
        covered(landed.position, &world),
        "it came to rest somewhere a display covers: {landed:?}"
    );
}

/// Pressed at (130, 360) while perched at (100, 400). Carried to
/// (400, 200), the feet are at (370, 240).
#[test]
fn a_press_while_perched_keeps_the_point_off_the_feet() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    let perched = settle(&mut engine, &perch(50.0, 400.0));
    assert_eq!(perched.state, State::Perched);
    assert_eq!(perched.position, Point { x: 100.0, y: 400.0 });

    let grabbed = engine.tick(&WorldSnapshot {
        cursor: Point { x: 130.0, y: 360.0 },
        verbs: vec![Verb::Grab],
        ..perch(50.0, 400.0)
    });
    assert_eq!(grabbed.state, State::Dragged);
    assert_eq!(grabbed.position, Point { x: 100.0, y: 400.0 });

    let carried = engine.tick(&WorldSnapshot {
        cursor: Point { x: 400.0, y: 200.0 },
        verbs: vec![Verb::Grab],
        ..snapshot(16)
    });
    assert_eq!(carried.position, Point { x: 370.0, y: 240.0 });
}

/// Landing there leaves only the feet on screen, and often unclickable.
#[test]
fn a_window_flush_with_the_usable_top_is_not_a_perch() {
    let under_the_menu_bar = WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 0.0,
                y: 30.0,
                width: 1000.0,
                height: 770.0,
            },
        )],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });

    let landed = settle(&mut engine, &under_the_menu_bar);
    assert_eq!(
        landed.state,
        State::Grounded,
        "past the title bar: {landed:?}"
    );
    assert_eq!(landed.position.y, 800.0, "down to the floor: {landed:?}");
}

#[test]
fn a_perched_sprite_near_the_edge_is_not_shoved_off_its_ledge() {
    // Window near right edge that does NOT include the edge snap position.
    // Right edge snap would be at x=936. Window spans x=950 to x=990.
    let narrow_perch = WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 950.0,
                y: 200.0,
                width: 40.0,
                height: 100.0,
            },
        )],
        ..snapshot(100)
    };

    // Start away from edges, so no correction yet
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });
    settle(&mut engine, &snapshot(100));

    carry(&mut engine, Point { x: 970.0, y: 200.0 }, &narrow_perch);
    let placed = engine.tick(&WorldSnapshot {
        verbs: vec![],
        ..narrow_perch.clone()
    });

    assert_eq!(placed.state, State::Perched, "sprite is on the perch");
    assert!(
        placed.position.x >= 950.0 && placed.position.x <= 990.0,
        "sprite stays on perch span [950, 990], not moved to x=936"
    );
    assert_eq!(placed.facing, -1.0, "sprite faces away from right edge");
}

/// The sprite already walks off a window edge, so it may jump off one too.
#[test]
fn a_perched_sprite_may_jump_off_its_edge() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 }).with_behaviors(declared_behaviors());
    settle(&mut engine, &perch(50.0, 400.0));
    assert_eq!(engine.state, State::Perched, "perched to begin with");

    engine.tick(&WorldSnapshot {
        proposal: proposing("jump").proposal,
        ..perch(50.0, 400.0)
    });
    let rising = engine.tick(&perch(50.0, 400.0));

    assert_eq!(rising.refused, None, "Perched permits a jump");
    assert_eq!(rising.state, State::Falling, "{rising:?}");
    assert!(
        rising.velocity.y < 0.0,
        "leaves the edge upward: {rising:?}"
    );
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

/// The ride replays Hold for as long as the Perch keeps moving, and
/// nim's `hold` is a second of `loop = once`. A clock the replay restarted
/// would leave the grip it ends on unreachable.
#[test]
fn a_long_ride_holds_on_one_clock() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    let mut clock = Vec::new();
    for tick in 0..12 {
        let frame = engine.tick(&perch(50.0, 400.0 - f64::from(tick + 1) * 10.0));
        assert!(frame.riding, "the Perch is still moving on tick {tick}");
        assert_eq!(frame.animation, "hold");
        clock.push(frame.animation_ms);
    }

    assert_eq!(
        clock,
        (0..12).map(|tick| tick * 100).collect::<Vec<u32>>(),
        "one grip, held for the whole ride"
    );
}

/// DESIGN.md decision 7: the bad case is a sprite trapped inside an
/// occluded window, not a sprite on the ground in front of one. Windows
/// hang below the usable floor, so being within one is normal there.
#[test]
fn a_window_over_the_floor_leaves_the_sprite_standing_on_it() {
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });
    let grounded = settle(&mut engine, &snapshot(100));
    assert_eq!(grounded.state, State::Grounded);
    assert_eq!(grounded.position.y, 800.0, "the usable floor");

    // A window is dragged over it, hanging below the usable floor.
    let covered = WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x: 0.0,
                y: 100.0,
                width: 1000.0,
                height: 800.0,
            },
        )],
        ..snapshot(100)
    };
    let frames: Vec<Frame> = (0..10).map(|_| engine.tick(&covered)).collect();
    assert!(
        frames
            .iter()
            .all(|frame| frame.position == grounded.position && frame.state == State::Grounded),
        "it stays on the ground rather than flying up to the title bar: {frames:?}"
    );
}

/// Geometry would take the nearer same-size window and put the sprite on
/// the wrong window at the wrong offset. The id picks the window it was
/// actually standing on.
#[test]
fn a_twin_window_nearer_the_old_origin_does_not_steal_the_ride() {
    // Frontmost first: the sprite lands on the Perch, and the twin behind
    // it is the same size and overlaps it.
    let twins = |perch_x: f64, twin_x: f64| WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: perch_x,
                    y: 400.0,
                    width: 300.0,
                    height: 200.0,
                },
            ),
            window(
                2,
                Rect {
                    x: twin_x,
                    y: 400.0,
                    width: 300.0,
                    height: 200.0,
                },
            ),
        ],
        ..snapshot(100)
    };

    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    let perched = settle(&mut engine, &twins(50.0, 60.0));
    assert_eq!(perched.position.y, 400.0);
    let offset_x = perched.position.x - 50.0;

    // Both are nudged right. The Perch moves 40 points, the twin 10, so
    // the twin is now the nearer match to where the Perch was.
    let ridden = engine.tick(&twins(90.0, 70.0));
    assert_eq!(ridden.state, State::Perched, "{ridden:?}");
    assert_eq!(
        ridden.position,
        Point {
            x: 90.0 + offset_x,
            y: 400.0
        },
        "carried by window 1, not snapped onto window 2"
    );
}

/// The fast descent leaves the sprite in the air; it re-lands on the
/// same edge, now below it.
#[test]
fn a_slow_descent_is_ridden_and_a_fast_one_leaves_the_sprite_behind() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));

    // 20 points in 100 ms: 200 pt/s, well under the gate.
    let ridden = engine.tick(&perch(50.0, 420.0));
    assert_eq!(ridden.state, State::Perched, "{ridden:?}");
    assert_eq!(ridden.position.y, 420.0);
    assert!(ridden.riding);

    // 200 points in the same poll, and the window is gone from under it.
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));
    let dropped = engine.tick(&perch(50.0, 600.0));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    assert_eq!(dropped.position.y, 400.0, "left in the air where it stood");

    let landed = settle(&mut engine, &perch(50.0, 600.0));
    assert_eq!(landed.state, State::Perched);
    assert_eq!(landed.position.y, 600.0, "onto the same edge, now below it");
}

/// A sideways yank with the edge still under the sprite. The visibility
/// re-check in `perch_carry` stays satisfied, so only the gate can drop
/// it — the two guards do not cover for each other.
#[test]
fn a_sideways_yank_leaves_the_sprite_standing_where_it_was() {
    let wide = |x: f64| WorldSnapshot {
        windows: vec![window(
            1,
            Rect {
                x,
                y: 400.0,
                width: 900.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });
    let perched = settle(&mut engine, &wide(50.0));
    assert_eq!(perched.position, Point { x: 500.0, y: 400.0 });

    // 150 points left in one poll, and the edge still runs under the
    // sprite: -100..800 spans 500. A ride would slide it to 350.
    let dropped = engine.tick(&wide(-100.0));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    assert_eq!(
        dropped.position,
        Point { x: 500.0, y: 400.0 },
        "left standing where it was, not carried along the edge"
    );

    let landed = settle(&mut engine, &wide(-100.0));
    assert_eq!(landed.state, State::Perched);
    assert_eq!(
        landed.position,
        Point { x: 500.0, y: 400.0 },
        "and drops straight back onto the edge under it"
    );
}

/// Two displays, the right one short. The Perch is dragged slowly down
/// until its edge is below the shorter usable floor, somewhere no display
/// covers. The sprite lets go rather than riding out behind the Dock.
#[test]
fn a_ride_never_carries_the_sprite_where_no_display_covers() {
    // Nothing covers x 1000..2000 outside y 300..500.
    let world = |y: f64| WorldSnapshot {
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
                x: 1000.0,
                y,
                width: 600.0,
                height: 200.0,
            },
        )],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point {
        x: 1200.0,
        y: 350.0,
    });
    assert_eq!(settle(&mut engine, &world(450.0)).position.y, 450.0);

    // 20 points a poll is 200 pt/s, well under the gate, so every step is
    // a ride, right up to the one that would leave the displays.
    for y in [470.0, 490.0] {
        let ridden = engine.tick(&world(y));
        assert_eq!(ridden.state, State::Perched, "{ridden:?}");
        assert_eq!(ridden.position.y, y);
    }

    let dropped = engine.tick(&world(510.0));
    assert_eq!(dropped.state, State::Falling, "{dropped:?}");
    assert_eq!(
        dropped.position.y, 490.0,
        "it let go rather than riding to a point no display covers"
    );

    let landed = settle(&mut engine, &world(510.0));
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(
        landed.position.y, 500.0,
        "down to the shorter display's floor"
    );
}

/// Sideways the sprite moves with the edge, so the x it is leaving is a
/// point the ride is about to abandon. Watch every tick rather than
/// settling: it has to be off the displays on the tick it is drawn there.
#[test]
fn a_sideways_ride_never_carries_the_sprite_where_no_display_covers() {
    let mut engine = Engine::new(Point {
        x: 1950.0,
        y: 350.0,
    });
    let perched = settle(&mut engine, &strip_perch(1400.0));
    assert_eq!(
        perched.position,
        Point {
            x: 1950.0,
            y: 450.0
        }
    );

    // 20 points a poll — 200 pt/s, well under the gate — dragged right
    // until the sprite's hold on the edge is past x 2000, which the third
    // step is: 1460 plus the 550 it holds at.
    for x in [1420.0, 1440.0, 1460.0, 1480.0] {
        let frame = engine.tick(&strip_perch(x));
        assert!(
            covered(frame.position, &strip_perch(x)),
            "carried off the displays with the window at {x}: {frame:?}"
        );
    }

    for _ in 0..40 {
        let frame = engine.tick(&strip_perch(1480.0));
        assert!(
            covered(frame.position, &strip_perch(1480.0)),
            "fell off the displays after letting go: {frame:?}"
        );
    }
}

/// Between polls the window list is stale and the sprite coasts on the last
/// Perch velocity, which no sample gets to approve, so a coast runs off the
/// displays for as many ticks as the poll is late rather than for one.
#[test]
fn a_coast_never_carries_the_sprite_where_no_display_covers() {
    let mut engine = Engine::new(Point {
        x: 1950.0,
        y: 350.0,
    });
    settle(&mut engine, &strip_perch(1400.0));

    // One fresh sample 20 points to the right: 200 pt/s of ride to coast
    // on, and 1990 is the last hold this side of the union's edge.
    let mut sample = strip_perch(1420.0);
    sample.poll_generation = 1;
    assert_eq!(engine.tick(&sample).position.x, 1970.0);

    // The same generation from here on: the assembler has not read again,
    // and 200 pt/s of coast crosses x 2000 on the second tick.
    for _ in 0..8 {
        let frame = engine.tick(&sample);
        assert!(
            covered(frame.position, &sample),
            "coasted off the displays: {frame:?}"
        );
    }
}

/// The ride polls at 16 ms but the yank gate looks back ~100 ms: six
/// points in 16 ms after a 200 pt/s ride is 10_937 pt/s², over
/// `RIDE_ACCELERATION`. Only the fall decision stays low-pass.
#[test]
fn a_short_sample_wobble_does_not_yank() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    settle(&mut engine, &perch(50.0, 400.0));
    assert_eq!(engine.tick(&perch(50.0, 380.0)).state, State::Perched);

    let mut wobble = perch(50.0, 374.0);
    wobble.elapsed_ms = 16;
    let riding = engine.tick(&wobble);
    assert_eq!(riding.state, State::Perched, "{riding:?}");
    assert_eq!(riding.position.y, 374.0);
    assert_eq!(riding.animation, "hold");
}

/// A yank is a loss of footing even when the window moves up over the
/// sprite. Lifted is for a *different* window that has come to contain
/// it, not for the Perch it just lost.
#[test]
fn an_upward_yank_drops_the_sprite_rather_than_lifting_it() {
    // A second window below the Perch, clear of its bottom edge and so
    // plainly visible.
    let world = |y: f64| WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 50.0,
                    y,
                    width: 300.0,
                    height: 200.0,
                },
            ),
            window(
                2,
                Rect {
                    x: 50.0,
                    y: 650.0,
                    width: 300.0,
                    height: 150.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });
    assert_eq!(settle(&mut engine, &world(400.0)).position.y, 400.0);

    // Far enough to exceed the ride gate, near enough that the sprite is
    // still inside the rectangle.
    let yanked = engine.tick(&world(250.0));
    assert_eq!(yanked.state, State::Falling, "{yanked:?}");
    assert_eq!(
        yanked.position.y, 400.0,
        "it is not carried onto the new edge"
    );

    let landed = settle(&mut engine, &world(250.0));
    assert_eq!(landed.state, State::Perched, "{landed:?}");
    assert_eq!(
        landed.position.y, 650.0,
        "the window passed through it, and it fell to the next Perch below"
    );
}

/// The overlay is always on top, so a sprite standing inside a window is
/// not hidden by it: it is drawn floating in the middle, on nothing.
#[test]
fn a_window_dragged_over_the_sprite_lifts_it_onto_its_edge() {
    let perch = window(
        2,
        Rect {
            x: 0.0,
            y: 400.0,
            width: 1000.0,
            height: 200.0,
        },
    );
    let resting = WorldSnapshot {
        windows: vec![perch],
        ..snapshot(100)
    };
    let mut engine = Engine::new(Point { x: 500.0, y: 0.0 });
    assert_eq!(settle(&mut engine, &resting).position.y, 400.0);

    let covered = WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 200.0,
                    y: 200.0,
                    width: 800.0,
                    height: 400.0,
                },
            ),
            perch,
        ],
        ..snapshot(100)
    };
    let lifted = engine.tick(&covered);
    assert_eq!(
        lifted.position.y, 200.0,
        "up onto the new top edge: {lifted:?}"
    );
    assert_eq!(lifted.state, State::Perched);
    assert!(!inside_a_window(lifted.position, &covered));
}

/// And only onto an edge the sprite can stand on. The window dragged over
/// it here has its own top edge over no display, so the sprite drops to the
/// floor instead of being lifted off the screens.
#[test]
fn a_window_dragged_over_the_sprite_never_lifts_it_off_the_displays() {
    // Bottom-aligned displays of different heights: nothing covers
    // x 1000..2000 above y=300.
    let world = |windows: Vec<Window>| WorldSnapshot {
        displays: vec![
            one_display(),
            Rect {
                x: 1000.0,
                y: 300.0,
                width: 1000.0,
                height: 500.0,
            },
        ],
        windows,
        ..snapshot(100)
    };
    let perch = window(
        1,
        Rect {
            x: 1000.0,
            y: 500.0,
            width: 600.0,
            height: 200.0,
        },
    );
    let mut engine = Engine::new(Point {
        x: 1200.0,
        y: 350.0,
    });
    assert_eq!(settle(&mut engine, &world(vec![perch])).position.y, 500.0);

    // Dragged over the sprite, with its top edge up where only the taller
    // display reaches.
    let dragged = window(
        2,
        Rect {
            x: 1100.0,
            y: 100.0,
            width: 800.0,
            height: 500.0,
        },
    );
    let frames: Vec<Frame> = (0..40)
        .map(|_| engine.tick(&world(vec![dragged, perch])))
        .collect();
    assert!(
        frames.iter().all(|frame| frame.position.y >= 300.0),
        "it is never put where no display covers it: {frames:?}"
    );
    let landed = frames.last().expect("forty ticks produce forty frames");
    assert_eq!(landed.state, State::Grounded);
    assert_eq!(landed.position.y, 800.0, "down to the floor: {landed:?}");
}

/// The same rule met by walking rather than by a window moving: the sprite
/// strolls along one edge into the middle of a window that overlaps it.
#[test]
fn a_walk_under_an_overlapping_window_steps_up_onto_it() {
    let overlapping = || WorldSnapshot {
        windows: vec![
            window(
                1,
                Rect {
                    x: 500.0,
                    y: 250.0,
                    width: 500.0,
                    height: 400.0,
                },
            ),
            window(
                2,
                Rect {
                    x: 0.0,
                    y: 400.0,
                    width: 1000.0,
                    height: 200.0,
                },
            ),
        ],
        ..snapshot(100)
    };
    let mut engine = a_character_at(Point { x: 100.0, y: 0.0 });
    assert_eq!(settle(&mut engine, &overlapping()).position.y, 400.0);

    engine.tick(&WorldSnapshot {
        proposal: walk(),
        ..overlapping()
    });
    let walked: Vec<Frame> = (0..40).map(|_| engine.tick(&overlapping())).collect();

    assert!(
        walked.iter().any(|frame| frame.position.y == 250.0),
        "it steps up onto the window it walked under: {walked:?}"
    );
    assert!(
        walked
            .iter()
            .filter(|frame| matches!(
                frame.state,
                State::Grounded | State::Perched | State::Asleep
            ))
            .all(|frame| !inside_a_window(frame.position, &overlapping())),
        "and never comes to rest inside one: {walked:?}"
    );
}

/// An Engine told nothing keeps the fixed clearance, which is what
/// every other Engine test is written against.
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

/// Asked of a point rather than of a resting place.
fn covered(position: Point, snapshot: &WorldSnapshot) -> bool {
    snapshot.displays.iter().any(|display| {
        display.spans_x(position.x) && position.y >= display.y && position.y <= display.bottom()
    })
}
