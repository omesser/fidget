//! Movement under physics: falls, throws, climbs, walks and the perch carry.

use super::*;

impl Engine {
    /// Points per second up the wall, 0 while the climber stands still: through
    /// the post-Poke cooldown and held feet, as a walker does on the floor, and
    /// when possessed, under no key, both, or Up at the top of the display.
    pub(super) fn climb_speed(&self, snapshot: &WorldSnapshot) -> f64 {
        let keys = snapshot.possession;
        let at_top = || {
            ceiling_over(self.position.x, snapshot, self.ceiling_clearance())
                .is_some_and(|ceiling| self.position.y <= ceiling)
        };
        if self.poke_cooldown_ms > 0 || self.feet_held {
            0.0
        } else if !self.possessed {
            CLIMB_SPEED
        } else if keys.up == keys.down || (keys.up && at_top()) {
            0.0
        } else if keys.down {
            -CLIMB_SPEED
        } else {
            CLIMB_SPEED
        }
    }

    /// How far below a display's usable top the feet may be put down.
    pub(super) fn ceiling_clearance(&self) -> f64 {
        self.sprite_height
            .map_or(CEILING_CLEARANCE_UNKNOWN, |height| {
                height * CEILING_VISIBLE_SHARE
            })
    }

    /// The upward speed that lifts the feet as high as `charge` asks, from Jump's
    /// hop to the height of the display under them, wherever on it they stand.
    /// `integrate` steps velocity before position, topping out half a tick short
    /// of `v²/2g`, so the launch tick's step is solved for. The ceiling still
    /// stops a body the bar aimed past it.
    pub(super) fn launch_speed(&self, charge: Charge, snapshot: &WorldSnapshot) -> f64 {
        let hop = JUMP_SPEED * JUMP_SPEED / (2.0 * self.gravity);
        let full =
            usable_height_under(self.position, snapshot).map_or(hop, |height| height.max(hop));
        let height = charge.height(hop, full);

        let half_step = self.gravity * f64::from(snapshot.elapsed_ms) / 1000.0 / 2.0;
        half_step + (half_step * half_step + 2.0 * self.gravity * height).sqrt()
    }

    /// Move the sprite through one tick of `state`'s physics and report what
    /// its body met. What it becomes is `transition`'s to say, so no State is
    /// read or written past the one handed in.
    pub(super) fn integrate(
        &mut self,
        state: State,
        dt: f64,
        snapshot: &WorldSnapshot,
    ) -> Option<transition::Contact> {
        use transition::Contact;

        self.riding = false;
        match state {
            State::Falling => {
                self.velocity.y += self.gravity * dt;
                self.position.x += self.velocity.x * dt;

                if let Some(wall) = wall_reached(self.position.x, self.velocity.x, snapshot) {
                    let side = self.velocity.x.signum();
                    self.position.x = wall;
                    // A possessed sprite does not climb: it meets the side and
                    // goes on falling.
                    if !self.possessed {
                        self.velocity = Point::default();
                        self.motion_source = None;
                        return Some(Contact::Wall { side });
                    }
                    self.end_walk();
                }
                let next_y = self.position.y + self.velocity.y * dt;

                // Rising only: a Grab can put the feet above the ceiling, and
                // snapping them down would teleport a drop.
                if self.velocity.y < 0.0 {
                    if let Some(ceiling) =
                        ceiling_over(self.position.x, snapshot, self.ceiling_clearance())
                    {
                        let stop_at = self.position.y.min(ceiling);
                        if next_y < stop_at {
                            self.position.y = stop_at;
                            self.velocity.y = 0.0;
                            return Some(Contact::Ceiling);
                        }
                    }
                }

                match support_below(self.position, snapshot, self.ceiling_clearance()) {
                    Some(support) if next_y >= support.y => {
                        self.position.y = support.y;
                        self.velocity = Point::default();
                        self.motion_source = None;
                        Some(Contact::Landed(support.surface))
                    }
                    _ => {
                        self.position.y = next_y;
                        Some(Contact::Airborne)
                    }
                }
            }
            State::Climbing => {
                // Only possession moves a climber sideways, off the wall.
                if self.velocity.x != 0.0 {
                    return Some(Contact::Airborne);
                }
                let speed = self.climb_speed(snapshot);
                let next_y = self.position.y - speed * dt;

                // Down the wall ends on the floor or Perch under it, where the
                // sprite stands rather than pushing through.
                if speed < 0.0 {
                    let under = support_below(self.position, snapshot, self.ceiling_clearance());
                    if let Some(support) = under.filter(|support| next_y >= support.y) {
                        self.position.y = support.y;
                        return Some(Contact::Landed(support.surface));
                    }
                }
                self.position.y = next_y;

                // Off the top of the display there is nothing left to hold, so
                // it lets go. A sprite over no display at all is already
                // holding nothing, hence its own y as the fallback ceiling.
                let over = ceiling_over(self.position.x, snapshot, self.ceiling_clearance());
                let ceiling = over.unwrap_or(self.position.y);
                if self.position.y > ceiling {
                    return None;
                }
                self.position.y = ceiling;
                // A possessed climber stops at the top instead: letting go
                // would drop it to the floor under the user's own held Up.
                (!self.possessed || over.is_none()).then_some(Contact::Ceiling)
            }

            // Resting is only ever on something. When it moves slowly the
            // sprite Holds and rides it, top-edge resizes included. A yank, a
            // close or walking off the end leaves it airborne with its speed.
            State::Grounded | State::Perched | State::Asleep => {
                // Rising off its surface: only a Jump gives a resting sprite
                // upward velocity. `transition` makes this Contact a fall, so
                // the arc starts one tick later.
                if self.velocity.y < 0.0 {
                    return Some(Contact::Airborne);
                }
                if self.possessed {
                    let keys = snapshot.possession;
                    if let Some((x, side)) = keys
                        .climb
                        .then(|| wall_beside(self.position, snapshot))
                        .flatten()
                    {
                        self.position.x = x;
                        self.facing = side;
                        self.velocity = Point::default();
                        self.motion_source = None;
                        return Some(Contact::Wall { side });
                    }
                    // A point under the edge, so the fall that follows does
                    // not land straight back on the Perch it left. Not the
                    // Dock, which hides what falls behind it.
                    let on_dock = dock_in(snapshot).is_some_and(|dock| {
                        dock.y == self.position.y && dock.spans_x(self.position.x)
                    });
                    if keys.drop && state == State::Perched && !on_dock {
                        self.position.y += 1.0;
                        self.rest_perch();
                        return Some(Contact::Airborne);
                    }
                }
                let dx = self.velocity.x * dt;
                let before = self.position;
                self.position.x += dx;
                if self.last_perch.is_some() {
                    self.hold_offset_x += dx;
                }
                // The Dock's side stops a floor walk. A sprite's own walk turns
                // there; a possessed one stands, as at a display edge.
                let reach = dock_reach(before, snapshot).filter(|_| state == State::Grounded);
                if let Some(x) = reach.map(|reach| reach.clamp(self.position.x)) {
                    if x != self.position.x {
                        self.position.x = x;
                        self.velocity.x = if self.possessed {
                            0.0
                        } else {
                            -self.velocity.x
                        };
                    }
                }

                let fresh = snapshot.poll_generation == 0
                    || snapshot.poll_generation != self.last_poll_generation;
                self.since_sample_s += dt;

                if fresh {
                    let sample_s = if snapshot.poll_generation == 0 {
                        dt
                    } else {
                        self.since_sample_s
                    };
                    self.since_sample_s = 0.0;
                    match self.perch_carry(snapshot, sample_s) {
                        PerchCarry::Ride(window) => {
                            self.place_on(window);
                            self.last_perch = Some(window);
                            self.riding = true;
                        }
                        PerchCarry::Still(window) => {
                            self.place_on(window);
                            self.last_perch = Some(window);
                            self.rest_perch();
                        }
                        PerchCarry::Yank => {
                            self.rest_perch();
                            return Some(Contact::Airborne);
                        }
                        PerchCarry::Lost => self.rest_perch(),
                    }
                } else if self.coasting() {
                    // The window is still moving on screen; we just have not
                    // been told yet. Stale rectangles would call this a fall.
                    self.coast_s += dt;
                    let t = self.coast_s;
                    if let Some(origin) = self.last_perch.map(|perch| perch.rect) {
                        let coasted = Point {
                            x: origin.x
                                + self.hold_offset_x
                                + self.perch_velocity.x * t
                                + 0.5 * self.perch_acceleration.x * t * t,
                            y: origin.y
                                + self.perch_velocity.y * t
                                + 0.5 * self.perch_acceleration.y * t * t,
                        };

                        // A coast places the sprite with no sample behind it on
                        // every late-poll tick, so one off the displays is a
                        // long absence, not one frame. It lets go instead.
                        if !on_a_display(coasted, snapshot, self.ceiling_clearance()) {
                            self.rest_perch();
                            return Some(Contact::Airborne);
                        }
                        self.position = coasted;
                    }
                    self.riding = true;
                    return Some(Contact::Standing);
                }

                match footing(
                    self.position,
                    snapshot,
                    self.ceiling_clearance(),
                    |window| self.swallowed_by(window),
                ) {
                    Some(footing) if footing.y < self.position.y => {
                        self.position.y = footing.y;
                        Some(Contact::Lifted(footing.surface))
                    }
                    Some(footing) if footing.y == self.position.y => Some(Contact::Standing),
                    _ => Some(Contact::Airborne),
                }
            }
            State::Dragged => None,
        }
    }

    /// What a fresh window sample says about the Perch the sprite was on.
    pub(super) fn perch_carry(&mut self, snapshot: &WorldSnapshot, sample_s: f64) -> PerchCarry {
        let Some(previous) = self
            .last_perch
            .or_else(|| perch_at(self.previous_position, &self.previous_windows))
        else {
            return PerchCarry::Lost;
        };
        let Some(index) = snapshot
            .windows
            .iter()
            .position(|window| window.id == previous.id)
        else {
            return PerchCarry::Lost;
        };
        let current = snapshot.windows[index];

        // An edge you cannot see is gone, landing or standing. Asked at the
        // arrival x: both answers below place the sprite, and a sideways ride
        // carries it as far as the window went.
        if !is_perch(
            index,
            self.arrival_x(current),
            snapshot,
            self.ceiling_clearance(),
        ) {
            return PerchCarry::Lost;
        }
        let delta = Point {
            x: current.rect.x - previous.rect.x,
            y: current.rect.y - previous.rect.y,
        };
        if delta.x == 0.0 && delta.y == 0.0 {
            return PerchCarry::Still(current);
        }

        let sample_s = sample_s.max(0.001);
        let velocity = Point {
            x: delta.x / sample_s,
            y: delta.y / sample_s,
        };
        let ax = (velocity.x - self.perch_velocity.x) / sample_s;
        let ay = (velocity.y - self.perch_velocity.y) / sample_s;
        let dv = (velocity.x - self.yank_reference.x).hypot(velocity.y - self.yank_reference.y);
        if dv > RIDE_ACCELERATION * YANK_WINDOW_S {
            return PerchCarry::Yank;
        }
        // From rest there is no curve yet — only a speed. Treating that
        // first sample as constant velocity avoids a fake launch that
        // snaps back when the drag holds.
        self.perch_acceleration = if self.perch_velocity.x == 0.0 && self.perch_velocity.y == 0.0 {
            Point::default()
        } else {
            Point { x: ax, y: ay }
        };
        self.perch_velocity = velocity;
        self.since_yank_ref_s += sample_s;
        if self.since_yank_ref_s >= YANK_WINDOW_S {
            self.yank_reference = velocity;
            self.since_yank_ref_s = 0.0;
        }
        self.coast_s = 0.0;
        PerchCarry::Ride(current)
    }

    pub(super) fn rest_perch(&mut self) {
        self.perch_velocity = Point::default();
        self.perch_acceleration = Point::default();
        self.coast_s = 0.0;
        self.since_sample_s = 0.0;
        self.yank_reference = Point::default();
        self.since_yank_ref_s = 0.0;
    }

    pub(super) fn coasting(&self) -> bool {
        self.perch_velocity.x != 0.0
            || self.perch_velocity.y != 0.0
            || self.perch_acceleration.x != 0.0
            || self.perch_acceleration.y != 0.0
    }

    /// Where `place_on` will put the feet, which is what a ride has to ask
    /// its questions about rather than about where they are.
    pub(super) fn arrival_x(&self, window: Window) -> f64 {
        window.rect.x + self.hold_offset_x
    }

    /// Put the sprite back on `window` at the offset it was holding.
    pub(super) fn place_on(&mut self, window: Window) {
        self.position.x = self.arrival_x(window);
        self.position.y = window.rect.y;
    }

    /// Whether `window` has come to contain the sprite this tick. Already
    /// inside is not swallowing: a maximized window contains every smaller one,
    /// so raising it would fling the sprite to the top.
    pub(super) fn swallowed_by(&self, window: &Window) -> bool {
        swallows(&window.rect, self.position)
            && !self.previous_windows.iter().any(|before| {
                before.id == window.id && swallows(&before.rect, self.previous_position)
            })
    }

    /// The Primitive being played, if any. Last of `playing`, because `play`
    /// stores the sequence reversed so the one on screen is the one on top.
    pub(super) fn on_screen(&self) -> Option<Primitive> {
        self.playing.last().copied()
    }

    /// How long `primitive` holds the screen. `react` and `possessed` play
    /// their art through once, even art that loops forever, and never for
    /// less than the turn every other Primitive gets.
    pub(super) fn turn_ms(&self, primitive: Primitive) -> u32 {
        let art = match primitive {
            Primitive::React => self.react_art,
            Primitive::Possessed => self.possessed_art,
            _ => None,
        };
        art.map_or(PRIMITIVE_MS, |pass| {
            one_pass_ms(pass.frames, pass.fps).max(PRIMITIVE_MS)
        })
    }

    /// Stop the walk under way. Its owner ends with it, so a later stride
    /// set going by physics or a new owner never inherits it.
    pub(super) fn end_walk(&mut self) {
        self.velocity.x = 0.0;
        self.motion_source = None;
    }

    /// Under way on foot, rather than in the air with the same speed on it.
    pub(super) fn is_walking(&self) -> bool {
        matches!(self.state, State::Grounded | State::Perched) && self.velocity.x != 0.0
    }

    /// True when the Primitive on screen changed, or an animation pass ended.
    pub(super) fn advance(&mut self, elapsed_ms: u32) -> bool {
        if self.playing_animation.is_some() {
            if elapsed_ms >= self.primitive_ms {
                self.playing_animation = None;
                self.primitive_ms = 0;
                let finished = self.playing_owner.take();
                self.moment_holding = false;
                self.complete_pass(finished);
                return true;
            }
            self.primitive_ms -= elapsed_ms;
            return false;
        }

        // An own-idle gesture owns the screen until its pass ends: the
        // Primitive clock runs, but every boundary it reaches waits for it.
        if matches!(self.own_idle, OwnIdle::Gesture { .. }) {
            self.primitive_ms = self.primitive_ms.saturating_sub(elapsed_ms);
            return false;
        }
        let mut left = elapsed_ms;
        let mut moved_on = false;

        while !self.playing.is_empty() && left >= self.primitive_ms {
            left -= self.primitive_ms;
            self.playing.pop();
            self.primitive_ms = match self.playing.last() {
                Some(next) => self.turn_ms(*next),
                None => 0,
            };
            moved_on = true;
            if self.playing.is_empty() {
                break;
            }
        }
        if self.playing.is_empty() {
            self.primitive_ms = 0;
            let finished = self.playing_owner.take();
            self.moment_holding = false;
            if self.complete_pass(finished) {
                moved_on = true;
            }
        } else {
            self.primitive_ms -= left;
        }

        moved_on
    }

    /// A named Behavior's `then` chain, or `None` when undeclared: the Primitives
    /// that play as one queue, and the first non-flattened Behavior after that
    /// pass. Stops at cycles: ADR-0002 promises no package can hang the frame loop.
    pub(super) fn walk(&self, behavior: &str) -> Option<(Vec<Primitive>, Option<String>)> {
        let mut primitives = Vec::new();
        let mut walked: BTreeSet<&str> = BTreeSet::new();
        let mut current = self.behaviors.get_key_value(behavior)?;
        while walked.insert(current.0.as_str()) {
            if current.1.animation.is_none() {
                primitives.extend(current.1.primitives.iter().copied());
            }
            let Some(next) = current
                .1
                .then
                .as_deref()
                .and_then(|next| self.behaviors.get_key_value(next))
            else {
                break;
            };
            if !flattens(current.1, next.1) {
                return Some((primitives, Some(next.0.clone())));
            }
            current = next;
        }
        Some((primitives, None))
    }
}

/// Whether `next` joins `current`'s Primitive queue. An Animation, or a change
/// of `type`, waits for the pass boundary so the right Behavior owns its idle.
pub(super) fn flattens(current: &Behavior, next: &Behavior) -> bool {
    current.animation.is_none() && next.animation.is_none() && current.idle_type == next.idle_type
}

pub(super) fn thrown_velocity(snapshot: &WorldSnapshot) -> Option<Point> {
    snapshot.verbs.iter().find_map(|verb| match verb {
        Verb::Throw { velocity } => Some(*velocity),
        _ => None,
    })
}

/// What a fresh window sample says about the Perch the sprite was standing on.
pub(super) enum PerchCarry {
    /// Dragged slowly: snap onto the new edge and coast until the next sample.
    Ride(Window),
    /// Same edge as last time: snap back if a coast overshot, then sit.
    Still(Window),
    /// Dragged hard enough to lose footing.
    Yank,
    /// Closed, minimized, or no longer somewhere the sprite can stand.
    Lost,
}
