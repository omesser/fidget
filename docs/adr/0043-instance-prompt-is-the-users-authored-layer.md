# The Instance Prompt is the user's authored layer of the Character Prompt

**Supersedes:** [ADR-0012](https://github.com/omesser/fidget/blob/a031a2a7d869a2e7ee2fa0268024391c555a79a5/docs/adr/0012-instance-prompt-is-the-users-authored-layer.md) (removed).

**Status:** Accepted.

## Context

The Character Package says who the Character is. Two Instances of one Character
were identical in voice, differing only in name and position, so the user had
no way to say who this Character Instance is. `GLOSSARY.md` promised Instances
that "differ in personality and behavior" with no mechanism behind it.

The Character Prompt is the opening turn. `ModelDirector` sends it once:
`opened` latches on the first successful wake, later wakes send `follow_up`, and
the `Endpoint` holds the message list. Text the live conversation opened without
cannot be retrofitted by a follow-up.

## Decision

The Character Prompt gains a second authored layer, the **Instance Prompt**:
per-Instance text, empty by default, that the user writes. The chat surface
(#17) gets a Prompt tab showing the Character's `personality.txt` frozen and
read-only for reference, and the Instance Prompt beneath it. The tab shows the
two authored layers and nothing else; the assembled payload stays inspectable in
Settings, so there is one inspect surface, not two.

The Character Prompt is assembled and never hand-authored as a whole, and two of
its layers are authored.

The Instance Prompt sits after the Personality Prompt, as a second voice layer,
bound by the same rule: demeanour only, never capability. In `character_prompt`
it is appended to `context.personality`, still ahead of the declared-Behavior
roster and the universal voice rules, so those rules come last and govern both
authored layers by position as well as by wording.

**Saving starts a new conversation.** On save the Instance's Director session is
torn down and reopened, the way `retarget_model` and `switch_instance` already
do it: `InFlight::cancel` drops a call on the wire so the old host stops
generating, `in_flight` clears, and the next wake opens fresh. The surface says
so rather than imply a live edit, because the model-side transcript of the chat
is gone.

- The trigger is an explicit save, never a keystroke. Per-keystroke
  invalidation would wipe the conversation mid-sentence.
- A reply in flight is cancelled, not awaited; the thinking indicator stops.
- The text takes effect at the next wake, not retroactively. Nothing is
  re-asked to prove the change landed; the character's next line is the new one.
- The change lands in the Action Log (#16). A prompt layer changing is exactly
  what a user needs to find later.

The capability bound holds structurally. User story 49 applies unchanged to the
user's layer, which is more trusted than a package's and still cannot mint a
Behavior the Character never declared, promise action on the machine, or
override the universal voice rules. The Engine plays only declared Behaviors and
`ModelDirector::declared` refuses a name nobody declared, so an invented Behavior
is a near miss rather than an action. Fidget ships no Executor (ADR-0003), so a
promised action has nothing to call. The wording only saves a wasted round trip.

The text takes the same 2000-character bound as `PERSONALITY_LIMIT`, for the
reason spelled out there: untrusted text in every opening turn, so an unbounded
one spends the user's tokens and buries the sensing context under prose.

The text is per-Instance state and stays with the Instance when the user
switches it to another Character: text written for a BMO Instance is kept when
that Instance becomes Timber Wolf. The switch already reopens the session, and
the tab shows the retained text beside the new Character's frozen personality at
exactly the moment it may have become wrong. Visible and editable beats deleted.

The Instance Prompt is not a system prompt: the Character Prompt is the payload,
and this is one layer inside it. It is not a jailbreak surface for the model
behind the Completer; text aiming at that model's own limits is unsupported. It
is not a place for a Harness's own instructions, which belong in the Harness's
own session (ADR-0003, ADR-0008).

## Considered options

- **Apply an edit at the next natural opening:** No torn-down session.
  Rejected: that opening may be hours away or may never come, and a user who
  typed a paragraph and saw nothing change would conclude the feature is broken.
- **Drop the text on a Character switch:** No text written for one Character
  reaching another. Rejected: it silently loses the user's own words for a
  reversible act, and switching back would have to resurrect them. The text is
  demeanour-only either way, so the risk is bounded and self-correcting.
- **Show the assembled payload in the Prompt tab:** Rejected: Settings already
  inspects it, and two inspect surfaces drift.

## Consequences

`character_prompt` takes a second authored string, and saving the tab cancels
and reopens that Instance's Director session. An Instance's id is stable only
within a run unless persisted, so `InstanceSpec` carries a persisted id, or the
text is lost on every restart.

Two authored layers double the worst-case size of the opening turn, which is the
number to revisit if either bound moves.

Reversing this means deleting the tab. The layer is additive and empty by
default, so an Instance without one assembles exactly the Character Prompt it
would without the layer.
