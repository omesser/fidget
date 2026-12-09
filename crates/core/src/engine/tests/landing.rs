//! Bringing Character Instances to a display and off a fullscreen one.
use super::*;

/// Landing is not a State: the sprite is standing the moment it arrives,
/// so the end of a fall is played as a Primitive over the standing.
#[test]
fn a_fall_ends_in_the_landing_animation_before_the_sprite_idles() {
    let mut engine = Engine::new(Point { x: 100.0, y: 0.0 });

    let landed = (0..40)
        .map(|_| engine.tick(&snapshot(100)))
        .find(|frame| frame.state == State::Grounded)
        .expect("a sprite dropped over a display lands on it");
    assert_eq!(landed.animation, "land");

    assert_eq!(
        played(&mut engine, 10),
        [("land", 5), ("idle", 5)],
        "and the landing gives way to idling rather than holding"
    );
}

/// There is no drop verb, so letting go is the edge out of `Dragged`;
/// but the cue is the arrival. It sounds once, on the tick the sprite
/// lands, and a throw is the harder of the two.
#[test]
fn a_release_cues_on_landing_on_the_floor_not_on_letting_go() {
    for (release, cue) in [(Vec::new(), Cue::Drop), (a_throw(), Cue::Throw)] {
        let mut engine = Engine::new(Point { x: 300.0, y: 0.0 });
        settle(&mut engine, &snapshot(100));
        let (released, cues) = released_from(
            engine,
            Point { x: 300.0, y: 200.0 },
            release.clone(),
            &snapshot(100),
        );
        assert_eq!(released.state, State::Falling);
        assert_eq!(released.cue, None, "nothing on letting go with {release:?}");
        assert_eq!(
            released.addressed,
            cue == Cue::Throw,
            "only a Throw addresses"
        );
        assert_eq!(
            cues,
            vec![(cue, State::Grounded)],
            "once, on landing, with {release:?}"
        );
    }
}

#[test]
fn a_drop_onto_a_perch_cues_on_landing_there() {
    let mut engine = a_character_at(Point { x: 500.0, y: 0.0 });
    settle(&mut engine, &a_long_perch());
    let (_, cues) = released_from(
        engine,
        Point { x: 500.0, y: 200.0 },
        Vec::new(),
        &a_long_perch(),
    );
    assert_eq!(cues, vec![(Cue::Drop, State::Perched)]);
}

/// A floor and a Perch both face up, so the ripple lies under the feet.
#[test]
fn a_landing_on_the_floor_or_a_perch_touches_under_the_feet_facing_up() {
    for (world, feet, landed) in [
        (snapshot(100), Point { x: 300.0, y: 800.0 }, State::Grounded),
        (a_long_perch(), Point { x: 500.0, y: 400.0 }, State::Perched),
    ] {
        let mut engine = Engine::new(Point { x: feet.x, y: 0.0 });
        settle(&mut engine, &world);
        let at = Point {
            x: feet.x,
            y: 200.0,
        };
        carry(&mut engine, at, &world);
        let mut frames = vec![engine.tick(&WorldSnapshot {
            cursor: at,
            ..world.clone()
        })];
        frames.extend((0..60).map(|_| engine.tick(&world)));
        let touched: Vec<_> = frames
            .iter()
            .filter_map(|f| f.contact.map(|c| (c, f.state)))
            .collect();
        assert_eq!(
            touched,
            vec![(
                RippleContact {
                    point: feet,
                    normal: Point { x: 0.0, y: -1.0 },
                },
                landed
            )],
            "once, on landing"
        );
    }
}

/// A fall with no prior release, such as the startup fall or any fall
/// before the first grab, plays Drop on landing.
#[test]
fn a_startup_fall_plays_drop_on_landing() {
    let mut engine = Engine::new(Point { x: 300.0, y: 200.0 });
    let frames = (0..200)
        .map(|_| engine.tick(&snapshot(100)))
        .collect::<Vec<_>>();
    assert!(
        frames.iter().any(|f| f.state == State::Grounded),
        "it landed"
    );
    let cues: Vec<Cue> = frames.iter().filter_map(|f| f.cue).collect();
    assert_eq!(cues, vec![Cue::Drop], "startup fall plays Drop");
}

/// A second fall after landing (with no new release) plays no cue.
#[test]
fn a_second_fall_after_landing_plays_no_cue() {
    let mut engine = Engine::new(Point { x: 300.0, y: 0.0 });
    let perch_world = WorldSnapshot {
        displays: vec![one_display()],
        windows: vec![window(
            1,
            Rect {
                x: 200.0,
                y: 400.0,
                width: 200.0,
                height: 100.0,
            },
        )],
        elapsed_ms: 100,
        ..WorldSnapshot::default()
    };
    settle(&mut engine, &perch_world);
    let at = Point { x: 300.0, y: 200.0 };
    carry(&mut engine, at, &perch_world);
    let mut first_fall = vec![engine.tick(&WorldSnapshot {
        cursor: at,
        verbs: vec![],
        ..perch_world.clone()
    })];
    first_fall.extend((0..200).map(|_| engine.tick(&perch_world)));
    let first_cues: Vec<Cue> = first_fall.iter().filter_map(|f| f.cue).collect();
    assert_eq!(first_cues.len(), 1, "first fall plays one cue");
    let no_perch_world = snapshot(100);
    let mut second_fall = vec![engine.tick(&no_perch_world)];
    second_fall.extend((0..200).map(|_| engine.tick(&no_perch_world)));
    assert!(
        second_fall.iter().any(|f| f.state == State::Grounded),
        "second fall landed"
    );
    let second_cues: Vec<Cue> = second_fall.iter().filter_map(|f| f.cue).collect();
    assert_eq!(second_cues, Vec::<Cue>::new(), "second fall plays no cue");
}

/// A jump arrives through the existing landing. No second physics and no
/// State of its own.
#[test]
fn a_jump_arcs_off_the_floor_and_lands_through_the_landing_path() {
    let mut engine = a_resting_sprite();
    let floor = engine.position.y;
    let launched_from = engine.position.x;

    let launch = engine.tick(&proposing("jump"));
    assert_eq!(launch.playing_primitive, Some(Primitive::Jump));

    // The tick after the proposal is the launch: a proposal is read after
    // the sprite has been moved. The launch sets a velocity and loses the
    // footing; the rise starts on the tick after that.
    let launched = engine.tick(&snapshot(100));
    assert_eq!(
        launched.state,
        State::Falling,
        "off the floor: {launched:?}"
    );
    assert!(launched.velocity.y < 0.0, "going up: {launched:?}");
    assert_eq!(
        launched.playing_primitive,
        Some(Primitive::Jump),
        "the Jump holds the screen for its turn, so its art can draw"
    );
    assert_eq!(launched.animation, "jump", "optional jump art, if drawn");

    let rising = engine.tick(&snapshot(100));
    assert!(rising.position.y < floor, "rising: {rising:?}");

    let mut peak = rising.position.y;
    let mut landed = None;
    for _ in 0..40 {
        let frame = engine.tick(&snapshot(100));
        peak = peak.min(frame.position.y);
        if frame.state == State::Grounded {
            landed = Some(frame);
            break;
        }
    }

    let landed = landed.expect("the arc comes down");
    assert!(
        floor - peak > 50.0,
        "clears more than 50 points: peak {peak}, floor {floor}"
    );
    assert_eq!(landed.position.y, floor, "back on the same floor");
    assert_ne!(landed.position.x, launched_from, "the flight travels in x");
    assert_eq!(
        landed.animation, "land",
        "arrives through the existing landing: {landed:?}"
    );
}

/// Two buddies on the primary, cursor on the second. Feet land on that
/// floor, 64 points in from a side, spaced by their width and centred
/// on the cursor. Left-to-right order follows where they stood.
#[test]
fn bring_landings_puts_every_sprite_on_the_cursor_display() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);
    let feet = [
        Point {
            x: 400.0,
            y: 1080.0,
        },
        Point {
            x: 100.0,
            y: 1080.0,
        },
    ];
    let cursor = Point {
        x: 2500.0,
        y: 400.0,
    };

    assert_eq!(
        bring_landings(
            &footprints(&feet, &[128.0, 128.0]),
            &[primary, second],
            &[primary, second],
            cursor
        ),
        Some(vec![
            Some(Point {
                x: 2564.0,
                y: 982.0
            }),
            Some(Point {
                x: 2436.0,
                y: 982.0
            }),
        ])
    );
}

#[test]
fn bring_landings_keeps_each_width_with_its_sprite_after_sorting() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);
    let sprites = [
        SpriteFootprint {
            feet: Point {
                x: 400.0,
                y: 1080.0,
            },
            width: 80.0,
        },
        SpriteFootprint {
            feet: Point {
                x: 100.0,
                y: 1080.0,
            },
            width: 160.0,
        },
        SpriteFootprint {
            feet: Point {
                x: 250.0,
                y: 1080.0,
            },
            width: 120.0,
        },
    ];

    assert_eq!(
        bring_landings(
            &sprites,
            &[primary, second],
            &[primary, second],
            Point {
                x: 2500.0,
                y: 400.0
            },
        ),
        Some(vec![
            Some(Point {
                x: 2620.0,
                y: 982.0
            }),
            Some(Point {
                x: 2380.0,
                y: 982.0
            }),
            Some(Point {
                x: 2520.0,
                y: 982.0
            }),
        ])
    );
}

/// The cursor is on the buddy already here, which is where a right-click
/// lands. The one coming across stands beside them, not on top of them.
#[test]
fn bring_landings_does_not_drop_an_arrival_on_someone_already_there() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);
    let feet = [
        Point {
            x: 2500.0,
            y: 982.0,
        },
        Point {
            x: 100.0,
            y: 1080.0,
        },
    ];

    assert_eq!(
        bring_landings(
            &footprints(&feet, &[128.0, 128.0]),
            &[primary, second],
            &[primary, second],
            Point {
                x: 2500.0,
                y: 400.0
            },
        ),
        Some(vec![
            None,
            Some(Point {
                x: 2628.0,
                y: 982.0
            })
        ])
    );
}

/// Feet on the upper floor are the lower display's top edge. The art hangs
/// above them, so a click on the lower display still brings them down.
#[test]
fn bring_landings_brings_a_sprite_down_off_the_upper_floor() {
    let upper = monitor(0.0, 0.0, 1920.0, 1080.0);
    let lower = monitor(0.0, 1080.0, 1920.0, 1080.0);

    assert_eq!(
        bring_landings(
            &footprints(
                &[Point {
                    x: 400.0,
                    y: 1080.0
                }],
                &[128.0]
            ),
            &[upper, lower],
            &[upper, lower],
            Point {
                x: 500.0,
                y: 1500.0
            },
        ),
        Some(vec![Some(Point {
            x: 500.0,
            y: 2160.0
        })])
    );
}

/// Already standing there, including on the floor the display below
/// would claim. Moving them would be a jump the click did not ask for.
#[test]
fn bring_landings_leaves_a_sprite_already_on_that_display() {
    let upper = monitor(0.0, 0.0, 1920.0, 1080.0);
    let lower = monitor(0.0, 1080.0, 1920.0, 1080.0);
    let on_the_floor = [Point {
        x: 400.0,
        y: 1080.0,
    }];
    let perched = [Point {
        x: 2500.0,
        y: 400.0,
    }];
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);
    let cursor_on_second = Point {
        x: 2500.0,
        y: 400.0,
    };

    assert_eq!(
        bring_landings(
            &footprints(&on_the_floor, &[128.0]),
            &[upper, lower],
            &[upper, lower],
            Point { x: 500.0, y: 200.0 },
        ),
        Some(vec![None]),
        "the upper floor is still the upper display"
    );
    assert_eq!(
        bring_landings(
            &footprints(&perched, &[128.0]),
            &[upper, second],
            &[upper, second],
            cursor_on_second,
        ),
        Some(vec![None])
    );
}

/// The usable frame stops above the Dock. Feet go on that floor, not
/// on the full frame's bottom edge behind it.
#[test]
fn bring_landings_uses_the_usable_floor() {
    let full = monitor(1920.0, 0.0, 1920.0, 1080.0);
    let usable = monitor(1920.0, 25.0, 1920.0, 980.0);
    let away = [Point { x: 100.0, y: 800.0 }];
    let home = monitor(0.0, 0.0, 1920.0, 1080.0);

    assert_eq!(
        bring_landings(
            &footprints(&away, &[128.0]),
            &[home, full],
            &[home, usable],
            Point {
                x: 2500.0,
                y: 100.0
            },
        ),
        Some(vec![Some(Point {
            x: 2500.0,
            y: 1005.0
        })])
    );
}

/// Nothing contains the cursor. The nearest display is the one it is
/// brought to, and the feet stay inside that display.
#[test]
fn bring_landings_uses_the_nearest_display_when_the_cursor_is_in_a_gap() {
    let left = monitor(0.0, 0.0, 1000.0, 800.0);
    let right = monitor(1200.0, 0.0, 1000.0, 800.0);
    let on_the_right = [Point {
        x: 1500.0,
        y: 800.0,
    }];

    assert_eq!(
        bring_landings(
            &footprints(&on_the_right, &[128.0]),
            &[left, right],
            &[left, right],
            Point {
                x: 1050.0,
                y: 400.0
            },
        ),
        Some(vec![Some(Point { x: 936.0, y: 800.0 })])
    );
}

#[test]
fn bring_landings_does_nothing_when_no_display_was_reported() {
    assert_eq!(
        bring_landings(
            &footprints(&[Point { x: 10.0, y: 10.0 }], &[128.0]),
            &[],
            &[],
            Point { x: 10.0, y: 10.0 },
        ),
        None
    );
}

/// Fullscreen on the second display. The sprite standing there goes to the
/// middle of the free primary floor; the one already on the primary, and
/// the one on a third display nobody took, stay where they are.
#[test]
fn bring_off_fullscreen_moves_only_the_sprites_on_a_fullscreen_display() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);
    let third = monitor(-1920.0, 0.0, 1920.0, 1080.0);
    let monitors = [primary, second, third];
    let feet = [
        Point {
            x: 2500.0,
            y: 982.0,
        },
        Point {
            x: 400.0,
            y: 1080.0,
        },
        Point {
            x: -1000.0,
            y: 1080.0,
        },
    ];

    assert_eq!(
        bring_off_fullscreen(
            &footprints(&feet, &[128.0, 128.0, 128.0]),
            &monitors,
            &monitors,
            &Desktop {
                fullscreen: vec![false, true, false],
            },
        ),
        vec![
            Some(Point {
                x: 960.0,
                y: 1080.0
            }),
            None,
            None,
        ]
    );
}

/// Nobody stands on the fullscreen display, so nobody moves. This is what
/// makes the shell's every-tick call settle after the first move.
#[test]
fn bring_off_fullscreen_leaves_a_sprite_already_on_a_free_display() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);

    assert_eq!(
        bring_off_fullscreen(
            &footprints(
                &[Point {
                    x: 960.0,
                    y: 1080.0,
                }],
                &[128.0]
            ),
            &[primary, second],
            &[primary, second],
            &Desktop {
                fullscreen: vec![false, true],
            },
        ),
        vec![None]
    );
}

/// Every display taken: there is nowhere to go, so nobody moves, and the
/// Character fades instead.
#[test]
fn bring_off_fullscreen_moves_nobody_when_every_display_is_taken() {
    let primary = monitor(0.0, 0.0, 1920.0, 1080.0);
    let second = monitor(1920.0, 0.0, 1512.0, 982.0);

    assert_eq!(
        bring_off_fullscreen(
            &footprints(
                &[Point {
                    x: 2500.0,
                    y: 982.0,
                }],
                &[128.0]
            ),
            &[primary, second],
            &[primary, second],
            &Desktop {
                fullscreen: vec![true, true],
            },
        ),
        vec![None]
    );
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

fn footprints(feet: &[Point], widths: &[f64]) -> Vec<SpriteFootprint> {
    assert_eq!(feet.len(), widths.len());
    feet.iter()
        .zip(widths)
        .map(|(&feet, &width)| SpriteFootprint { feet, width })
        .collect()
}
