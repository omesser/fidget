//! The own idle loop: gestures between loops, and when the sprite falls asleep.

use super::{Engine, Point, State, Verb, WorldSnapshot, DWELL_RADIUS, SLEEP_DWELL_MS};
use crate::character::{IdleBeat, Primitive};
use crate::snapshot::MAX_ELAPSED_MS;

/// Where the Engine's own idle is. `Off` for a Behavior's ordinary idle and
/// for every other Animation.
#[derive(Clone)]
pub(super) enum OwnIdle {
    Off,
    Loop { name: String, gap_left_ms: u32 },
    Gesture { name: String, pass_ms: u32 },
}

impl OwnIdle {
    pub(super) fn beat(&self) -> Option<IdleBeat> {
        match self {
            OwnIdle::Off => None,
            OwnIdle::Loop { name, .. } => Some(IdleBeat::IdleLoop(name.clone())),
            OwnIdle::Gesture { name, .. } => Some(IdleBeat::IdleGesture(name.clone())),
        }
    }

    pub(super) fn is_on(&self) -> bool {
        !matches!(self, OwnIdle::Off)
    }
}

/// The first millisecond at which a looping animation would wrap. The gesture
/// ends there, so the drawn frame stays inside the one pass.
pub(super) fn one_pass_ms(frames: u32, fps: u32) -> u32 {
    if frames == 0 || fps == 0 {
        return 1;
    }
    frames.saturating_mul(1000).saturating_add(fps - 1) / fps
}

impl Engine {
    /// Milliseconds a resting sprite can go untouched before a tick would change
    /// it: the next idle-gesture, the end of its pass, falling asleep or waking.
    /// `None` while anything on it needs every tick. Art frames are not counted.
    pub(crate) fn still_for(&self) -> Option<u32> {
        let busy = self.velocity != Point::default()
            || self.riding
            || !self.playing.is_empty()
            || self.playing_animation.is_some()
            || self.possessed
            || self.cursor_near
            || self.feet_held
            || self.poke_cooldown_ms > 0
            || !self.moment_queue.is_empty()
            || self.possession_cue.is_some()
            || self.menu_held
            || self.destination.is_some();
        if busy {
            return None;
        }
        if self.state == State::Asleep {
            return Some(self.asleep_left_ms);
        }
        let idle = match &self.own_idle {
            OwnIdle::Off => return None,
            OwnIdle::Loop { gap_left_ms, .. } if !self.idle_gestures.is_empty() => *gap_left_ms,
            OwnIdle::Loop { .. } => u32::MAX,
            OwnIdle::Gesture { pass_ms, .. } => pass_ms.saturating_sub(self.animation_ms),
        };
        // Not yet rolled: the shortest limit the range allows. Sleep waits
        // out a gesture's pass, so the pass end bounds the wait alone.
        let limit = self
            .sleep_after_ms
            .unwrap_or(self.sleep_after_s.0.saturating_mul(1000));
        let until_sleep = if self.gesture_mid_pass() {
            u32::MAX
        } else {
            limit.saturating_sub(self.awake_ms)
        };
        match self.state {
            State::Grounded => Some(idle.min(until_sleep)),
            // A Perch can start moving at any window-list read, and a ride
            // needs the ticks from the first one.
            State::Perched => Some(idle.min(until_sleep).min(MAX_ELAPSED_MS)),
            _ => None,
        }
    }

    /// Run the clocks of a rest across `ms` that no tick saw: a wait the frame
    /// loop slept to `still_for`, past the slice a capped tick hands over. Does
    /// nothing unless the sprite is resting.
    pub(crate) fn coast(&mut self, ms: u32) {
        if self.still_for().is_none() {
            return;
        }
        match self.state {
            State::Asleep => {
                self.asleep_left_ms = self.asleep_left_ms.saturating_sub(ms);
                self.animation_ms = self.animation_ms.saturating_add(ms);
            }
            State::Grounded | State::Perched => {
                self.awake_ms = self.awake_ms.saturating_add(ms);
                if self.state == State::Perched {
                    self.perched_rest_ms = self.perched_rest_ms.saturating_add(ms);
                }
                self.advance_own_idle(ms);
            }
            _ => {}
        }
    }

    /// Inclusive seconds, as milliseconds. A fixed `[n, n]` is exactly `n`.
    pub(super) fn roll_seconds(&mut self, range: (u32, u32)) -> u32 {
        let (min, max) = range;
        let max = max.max(min);
        let span = u64::from(max - min);
        let seconds = if span == 0 {
            min
        } else {
            min + (self.variants.draw() % (span + 1)) as u32
        };
        seconds.saturating_mul(1000)
    }

    /// The rolled awake limit for this stretch.
    fn sleep_limit_ms(&mut self) -> u32 {
        if let Some(limit) = self.sleep_after_ms {
            return limit;
        }
        let limit = self.roll_seconds(self.sleep_after_s);
        self.sleep_after_ms = Some(limit);
        limit
    }

    /// True when this tick finishes the sleep the sprite is already in.
    pub(super) fn count_sleep(&mut self, elapsed: u32) -> bool {
        if self.state != State::Asleep {
            return false;
        }
        self.asleep_left_ms = self.asleep_left_ms.saturating_sub(elapsed);
        self.asleep_left_ms == 0
    }

    /// The cursor has stayed inside the dwell radius long enough to count as
    /// the user remaining, which is past the Director's 400ms dwell.
    pub(super) fn long_dwell(&self, snapshot: &WorldSnapshot) -> bool {
        if self.possessed {
            return false;
        }
        let distance =
            (snapshot.cursor.x - self.position.x).hypot(snapshot.cursor.y - self.position.y);
        distance < DWELL_RADIUS
            && self.cursor_dwell_ms.saturating_add(snapshot.elapsed_ms) >= SLEEP_DWELL_MS
    }

    /// A poke, drag, grab, summon, chat line, possession, or a long dwell.
    /// A proposal, a Behavior, and a menu do not.
    pub(super) fn resets_sleep(&self, snapshot: &WorldSnapshot, long_dwell: bool) -> bool {
        long_dwell
            || snapshot.chat
            || self.possessed
            || snapshot.verbs.iter().any(|verb| {
                matches!(
                    verb,
                    Verb::Poke | Verb::Grab | Verb::Summon | Verb::Throw { .. }
                )
            })
    }

    /// The awake clock has run out, the sprite is still, and nothing is left
    /// to finish: no Behavior on screen and no idle-gesture pass.
    pub(super) fn ready_to_sleep(&mut self) -> bool {
        if self.velocity.x != 0.0 || !self.playing.is_empty() {
            return false;
        }
        if self.gesture_mid_pass() {
            return false;
        }
        if !matches!(self.state, State::Grounded | State::Perched) {
            return false;
        }
        self.awake_ms >= self.sleep_limit_ms()
    }

    /// Index into `weights`. An empty list is nothing to pick. A list whose
    /// weights sum to zero keeps the first member and does not draw, so an
    /// idle with no declared weight still has a loop.
    fn pick_weighted(&mut self, weights: &[u32]) -> Option<usize> {
        if weights.is_empty() {
            return None;
        }
        self.variants.pick_index(weights).or(Some(0))
    }

    pub(super) fn begin_loop(&mut self) {
        let weights: Vec<u32> = self.idle_loops.iter().map(|member| member.weight).collect();
        let name = self
            .pick_weighted(&weights)
            .and_then(|index| self.idle_loops.get(index))
            .map(|member| member.name.clone())
            .unwrap_or_else(|| "idle".to_string());
        // No gestures: stay on the loop. Rolling an empty gap would burn the seed.
        let gap_left_ms = if self.idle_gestures.is_empty() {
            0
        } else {
            self.roll_seconds(self.idle_gesture_every_s)
        };
        self.animation_ms = 0;
        self.own_idle = OwnIdle::Loop { name, gap_left_ms };
    }

    /// The next weighted idle-gesture, from its first frame. False when none
    /// can be picked, in which case the loop stays up.
    fn begin_gesture(&mut self) -> bool {
        let weights: Vec<u32> = self
            .idle_gestures
            .iter()
            .map(|member| member.weight)
            .collect();
        let Some(index) = self.pick_weighted(&weights) else {
            return false;
        };
        let Some(member) = self.idle_gestures.get(index) else {
            return false;
        };
        let name = member.name.clone();
        let pass_ms = one_pass_ms(member.frames, member.fps);
        self.animation_ms = 0;
        self.own_idle = OwnIdle::Gesture { name, pass_ms };
        true
    }

    /// The gesture pass ended. A deferred proposal plays instead of the next
    /// loop. True when that proposal took the screen, so leftover time is not
    /// fed into a loop that is not on screen.
    fn finish_gesture(&mut self) -> bool {
        self.own_idle = OwnIdle::Off;
        if self.apply_deferred() {
            return true;
        }
        self.begin_loop();
        false
    }

    /// Carry `dt` through the loop's gap and one gesture pass. A tick longer
    /// than one beat lands in the beat it reached.
    pub(super) fn advance_own_idle(&mut self, mut dt: u32) {
        loop {
            match self.own_idle.clone() {
                OwnIdle::Off => self.begin_loop(),
                OwnIdle::Loop { name, gap_left_ms } => {
                    if self.idle_gestures.is_empty() {
                        self.animation_ms = self.animation_ms.saturating_add(dt);
                        self.own_idle = OwnIdle::Loop { name, gap_left_ms };
                        return;
                    }
                    if dt < gap_left_ms {
                        self.animation_ms = self.animation_ms.saturating_add(dt);
                        self.own_idle = OwnIdle::Loop {
                            name,
                            gap_left_ms: gap_left_ms - dt,
                        };
                        return;
                    }
                    dt -= gap_left_ms;
                    if !self.begin_gesture() {
                        self.animation_ms = self.animation_ms.saturating_add(gap_left_ms);
                        self.own_idle = OwnIdle::Loop {
                            name,
                            gap_left_ms: 0,
                        };
                        return;
                    }
                    if dt == 0 {
                        return;
                    }
                }
                OwnIdle::Gesture { name, pass_ms } => {
                    let left = pass_ms.saturating_sub(self.animation_ms);
                    if left == 0 {
                        if self.finish_gesture() || dt == 0 {
                            return;
                        }
                        continue;
                    }
                    if dt < left {
                        self.animation_ms = self.animation_ms.saturating_add(dt);
                        self.own_idle = OwnIdle::Gesture { name, pass_ms };
                        return;
                    }
                    dt -= left;
                    self.animation_ms = pass_ms;
                    if self.finish_gesture() || dt == 0 {
                        return;
                    }
                }
            }
        }
    }

    /// Engine idle, or a Behavior declared `type = "idle"` on an idle Primitive.
    /// A named gesture plays its own animation and does not enter this.
    pub(super) fn uses_own_idle(&self) -> bool {
        if self.playing_gesture().is_some() {
            return false;
        }
        self.on_screen() != Some(Primitive::Idle) || self.idle_typed()
    }

    pub(super) fn idle_typed(&self) -> bool {
        self.on_screen() == Some(Primitive::Idle)
            && self.playing_behavior().is_some_and(|name| {
                self.behaviors
                    .get(name)
                    .is_some_and(|behavior| behavior.idle_type)
            })
    }

    /// Left the Engine's idle. A proposal held for an own-idle gesture dies with
    /// the cut, since what took the screen is what plays. A Behavior animation
    /// mid-pass keeps the deferred slot until its pass ends or is cleared.
    pub(super) fn leave_own_idle(&mut self) {
        if self.playing_animation.is_none() {
            self.deferred = None;
        }
        self.own_idle = OwnIdle::Off;
    }
}
