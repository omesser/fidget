//! Which Animation plays: Behaviors, proposals, cursor reactions and what is
//! permitted.

use super::destination::footing_refusal;
use super::idle::{one_pass_ms, OwnIdle};
use super::{
    AnimationSource, BehaviorProposal, Engine, PlaybackOwner, Point, State, WorldSnapshot,
    PERCHED_IDLE_AFTER_MS, PRIMITIVE_MS,
};
use crate::character::{animation_of, Behavior, CursorReaction, Primitive};
use std::collections::BTreeSet;

/// What `take_proposal` did with one proposal.
pub(super) enum Taken {
    Started(String),
    Refused(String),
    Talk,
    Ignored,
}

impl Engine {
    /// The idle-gesture animation a Behavior is mid-pass on, if any.
    pub(super) fn playing_gesture(&self) -> Option<&str> {
        self.playing_animation.as_deref()
    }

    /// Own-idle gesture or a Behavior animation still in its one pass.
    pub(super) fn gesture_mid_pass(&self) -> bool {
        matches!(self.own_idle, OwnIdle::Gesture { .. }) || self.playing_animation.is_some()
    }

    /// How long one pass of `animation` holds the screen.
    fn animation_duration_ms(&self, animation: &str) -> u32 {
        self.idle_gestures
            .iter()
            .chain(&self.digits)
            .find(|member| member.name == animation)
            .map(|member| one_pass_ms(member.frames, member.fps))
            .unwrap_or(PRIMITIVE_MS)
    }

    /// Abandon whatever is playing, name included. The name and its Primitives
    /// go together, or the Engine reports a Behavior that stopped ticks ago.
    pub(super) fn stop_playing(&mut self) {
        self.playing.clear();
        self.playing_animation = None;
        self.playing_owner = None;
        self.primitive_ms = 0;
        self.moment_holding = false;
    }

    pub(super) fn react_to_cursor(&mut self, reaction: CursorReaction, cursor: Point) -> bool {
        let facing = |right: bool| if right { 1.0 } else { -1.0 };
        match reaction {
            CursorReaction::Indifferent => false,
            CursorReaction::Speak => self.play(&[Primitive::Talk], AnimationSource::UserInvoked),
            CursorReaction::Face => {
                self.facing = facing(cursor.x > self.position.x);
                false
            }
            CursorReaction::Toward => {
                self.facing = facing(cursor.x > self.position.x);
                // A one-shot walk; Chase is what follows.
                self.play(&[Primitive::Walk], AnimationSource::UserInvoked)
            }
            CursorReaction::Away => {
                self.facing = facing(cursor.x < self.position.x);
                self.play(&[Primitive::Walk], AnimationSource::UserInvoked)
            }
            CursorReaction::React => self.play(&[Primitive::React], AnimationSource::UserInvoked),
        }
    }

    /// The Animation this tick shows, before the idle machine advances.
    pub(super) fn animation_name(&self, snapshot: &WorldSnapshot) -> &'static str {
        self.select_animation(snapshot).0
    }

    /// The Animation this tick shows and who owns the art drawn for it. One
    /// match, so the owner cannot drift from the branch that chose the art.
    pub(super) fn select_animation(
        &self,
        snapshot: &WorldSnapshot,
    ) -> (&'static str, AnimationSource) {
        let (family, source) = self.select_family(snapshot);
        // A named pass draws over the family token, so the art on screen is
        // its owner's even while the family still says walk.
        if self.playing_animation.is_some() {
            return (family, self.playing_source());
        }
        (family, source)
    }

    fn select_family(&self, snapshot: &WorldSnapshot) -> (&'static str, AnimationSource) {
        match self.on_screen() {
            // A possessed walk is the user's stride: it shows over a landing or a
            // startle rather than sliding under them.
            _ if self.possessed && self.is_walking() => ("walk", AnimationSource::UserInvoked),
            // So does a move's, over a line or a startle.
            _ if self.feet_owned() && self.is_walking() => ("walk", self.destination_source()),
            Some(primitive) => (animation_of(primitive), self.playing_source()),
            // A walk outlasts the Primitive that starts it: the velocity holds
            // until the sprite runs out of Perch, so the Animation has to hold
            // with it rather than dropping back to standing mid-stride.
            None if self.is_walking() => (
                "walk",
                self.motion_source.unwrap_or(AnimationSource::Engine),
            ),
            // The bubble is the sprite speaking, so its feet held, it says so.
            None if matches!(self.state, State::Grounded | State::Perched) => {
                match snapshot.speaking_for {
                    Some(speaker) => ("talk", speaker),
                    None => self.resting_family(),
                }
            }
            None => self.resting_family(),
        }
    }

    /// Nothing playing, walking or held: what the State itself shows.
    fn resting_family(&self) -> (&'static str, AnimationSource) {
        // A sprite that rests quietly on a Perch idles in place: still
        // Perched, same edge, idle art and idle life. Before that, its sit
        // is the Engine settling it.
        if self.state == State::Perched && self.perched_rest_ms >= PERCHED_IDLE_AFTER_MS {
            return ("idle", AnimationSource::IdleLoop);
        }
        let source = match self.state {
            State::Grounded => AnimationSource::IdleLoop,
            // The hand is the user's; the fall it lets go into is not.
            State::Dragged => AnimationSource::UserInvoked,
            _ => AnimationSource::Engine,
        };
        (animation_for(self.state), source)
    }

    /// Play `proposal` the way a tick does. The heading lands now: the walk's
    /// velocity was read before the proposal arrived.
    pub(super) fn take_proposal(&mut self, proposal: &BehaviorProposal) -> Taken {
        match self.start_behavior(&proposal.behavior, proposal.source) {
            Some(true) => {
                if let Some(direction) = proposal.direction {
                    if self
                        .walk(&proposal.behavior)
                        .is_some_and(|(primitives, _)| primitives.contains(&Primitive::Walk))
                    {
                        self.facing = direction.facing();
                    }
                }
                Taken::Started(proposal.behavior.clone())
            }
            // Mid-cooldown, `play` refuses a moving chain whole, greeting
            // included. A lone line or gesture plays. After the cooldown the
            // Director calls afresh; nothing resumes.
            Some(false) => Taken::Refused(proposal.behavior.clone()),
            None if proposal.behavior.is_empty()
                && proposal.dialogue.is_some()
                && self.play(&[Primitive::Talk], proposal.source) =>
            {
                Taken::Talk
            }
            None => Taken::Ignored,
        }
    }

    /// Start `name` through `permitted`. `None` means the Character does not
    /// declare it. `play` clears the Behavior name, so only this puts it back.
    fn start_behavior(&mut self, name: &str, source: AnimationSource) -> Option<bool> {
        let behavior = self.behaviors.get(name)?;
        let started = match behavior.animation.clone() {
            Some(animation) => self.play_animation(&animation, source),
            None => {
                let (primitives, _) = self.walk(name)?;
                self.play(&primitives, source)
            }
        };
        if started {
            self.playing_owner = Some(PlaybackOwner {
                source,
                behavior: Some(name.to_string()),
            });
        }
        Some(started)
    }

    /// The Behavior whose Primitives or pass are on screen, if one is.
    pub(super) fn playing_behavior(&self) -> Option<&str> {
        self.playing_owner.as_ref()?.behavior.as_deref()
    }

    /// Who owns what `playing` / `playing_animation` holds. Every `play` names
    /// one, so the fallback only covers a list emptied without `stop_playing`.
    pub(super) fn playing_source(&self) -> AnimationSource {
        self.playing_owner
            .as_ref()
            .map_or(AnimationSource::Engine, |owner| owner.source)
    }

    /// The Animation digit `play` names, or nothing past the list.
    pub(super) fn animation_for_digit(&self, play: Option<u8>) -> Option<String> {
        let index = usize::from(play?).checked_sub(1)?;
        self.digits.get(index).map(|clip| clip.name.clone())
    }

    /// Start `primitives` unless the State forbids any of them. True when it
    /// started. All or nothing: half a Behavior stops the sprite mid-thought.
    pub(super) fn play(&mut self, primitives: &[Primitive], source: AnimationSource) -> bool {
        if primitives.is_empty() || !self.permitted(primitives) {
            return false;
        }

        self.playing_animation = None;
        self.playing = primitives.iter().rev().copied().collect();
        // Nameless until a caller says otherwise. Most callers are the Engine
        // playing a moment of its own — a Land, a Hold, a startle — and the
        // name of the Behavior they interrupted is not theirs to keep.
        self.playing_owner = Some(PlaybackOwner {
            source,
            behavior: None,
        });

        // A new Chase is a new pursuit; leftover ms from the last one would
        // time out mid-stride.
        if primitives.contains(&Primitive::Chase) {
            self.chase_ms = 0;
        }
        self.primitive_ms = self.turn_ms(primitives[0]);
        // A chain is a Behavior. Holding that would make the next turn beat
        // wait out every step in it, not the one-shot it replaced.
        self.moment_holding = primitives.len() == 1;
        true
    }

    /// One pass of a named Animation: a Behavior's idle-gesture, or a digit's
    /// pick. True when it started.
    pub(super) fn play_animation(&mut self, animation: &str, source: AnimationSource) -> bool {
        let on_feet = matches!(self.state, State::Grounded | State::Perched);
        if !(on_feet && !self.feet_owned()) {
            return false;
        }
        self.playing.clear();
        self.playing_animation = Some(animation.to_string());
        self.playing_owner = Some(PlaybackOwner {
            source,
            behavior: None,
        });
        self.primitive_ms = self.animation_duration_ms(animation);
        self.moment_holding = true;
        true
    }

    /// Whether the sprite's State permits every Primitive. Motion waits out
    /// the post-Poke cooldown. Walk and chase also wait out a quick message or
    /// a bubble; a jump still may.
    pub(super) fn permitted(&self, primitives: &[Primitive]) -> bool {
        primitives
            .iter()
            .all(|primitive| self.permitted_primitive(*primitive))
    }

    pub(super) fn permitted_primitive(&self, primitive: Primitive) -> bool {
        let on_feet = matches!(self.state, State::Grounded | State::Perched);
        match primitive {
            Primitive::React | Primitive::Talk | Primitive::Possessed => true,
            _ if self.feet_owned() => false,
            Primitive::Walk | Primitive::Chase => {
                footing_refusal(self.state, self.poke_cooldown_ms).is_none() && !self.feet_held
            }
            Primitive::Jump => {
                let off_a_wall = self.possessed && self.state == State::Climbing;
                (on_feet || off_a_wall) && self.poke_cooldown_ms == 0
            }
            _ => on_feet,
        }
    }

    /// The Primitive being played, if any. Last of `playing`, because `play`
    /// stores the sequence reversed so the one on screen is the one on top.
    pub(super) fn on_screen(&self) -> Option<Primitive> {
        self.playing.last().copied()
    }

    /// How long `primitive` holds the screen. `react` and `possessed` play
    /// their art through once, even art that loops forever, and never for
    /// less than the turn every other Primitive gets.
    fn turn_ms(&self, primitive: Primitive) -> u32 {
        let art = match primitive {
            Primitive::React => self.react_art,
            Primitive::Possessed => self.possessed_art,
            _ => None,
        };
        art.map_or(PRIMITIVE_MS, |pass| {
            one_pass_ms(pass.frames, pass.fps).max(PRIMITIVE_MS)
        })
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
    fn walk(&self, behavior: &str) -> Option<(Vec<Primitive>, Option<String>)> {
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

    /// Start a proposal held through a mid-pass. True when it took the screen.
    pub(super) fn apply_deferred(&mut self) -> bool {
        let Some(proposal) = self.deferred.take() else {
            return false;
        };
        match self.take_proposal(&proposal) {
            Taken::Started(name) => {
                self.latched_behavior = Some(name);
                self.animation_ms = 0;
                true
            }
            Taken::Talk => {
                self.animation_ms = 0;
                true
            }
            Taken::Refused(name) => {
                self.latched_refusal = Some(name);
                false
            }
            Taken::Ignored => false,
        }
    }

    /// Shared completed-pass boundary: deferred Director proposal first, else
    /// a `then` that `walk` could not flatten. True when something new started.
    /// The continuation keeps the finished owner's source: it is the same
    /// decision playing on, not a fresh one.
    fn complete_pass(&mut self, finished: Option<PlaybackOwner>) -> bool {
        if self.apply_deferred() {
            return true;
        }
        if let Some(PlaybackOwner {
            source,
            behavior: Some(name),
        }) = finished
        {
            if let Some((_, Some(next))) = self.walk(&name) {
                if self.start_behavior(&next, source) == Some(true) {
                    return true;
                }
            }
        }
        false
    }
}

/// Where a Poke stops the sprite for the cooldown: on its feet or on a wall.
/// Mid-air it changes nothing about the flight.
pub(super) fn stopped_by_a_poke(state: State) -> bool {
    matches!(state, State::Grounded | State::Perched | State::Climbing)
}

/// Which Animation a State plays. A grab cannot reuse `hold`, which riding a
/// moving Perch spends, so it gets optional `grab` art; without it the sprite
/// dangles in its `fall`.
pub(super) fn animation_for(state: State) -> &'static str {
    match state {
        State::Grounded => "idle",
        State::Falling => "fall",
        State::Dragged => "grab",
        State::Perched => "sit",
        // An optional Animation: a Character without climb art draws its walk
        // instead, resolved by the renderer, never by a missing sprite here.
        State::Climbing => "climb",
        State::Asleep => "sleep",
    }
}

/// Whether `next` joins `current`'s Primitive queue. An Animation, or a change
/// of `type`, waits for the pass boundary so the right Behavior owns its idle.
fn flattens(current: &Behavior, next: &Behavior) -> bool {
    current.animation.is_none() && next.animation.is_none() && current.idle_type == next.idle_type
}

#[cfg(test)]
mod tests;
