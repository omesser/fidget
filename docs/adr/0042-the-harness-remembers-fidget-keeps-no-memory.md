# The Harness remembers; fidget keeps no memory of its own

**Supersedes:** the Memory parts of
[ADR-0012](./0012-instance-prompt-is-the-users-authored-layer.md). Its
Instance Prompt decision stands.

## Context

fidget used to keep its own Memory: one Markdown file of facts about the user,
shared by every Character Instance, read and written through fidget's own tools.
The Harnesses fidget attaches (ADR-0022) grew memory systems of their own. Claude
Code, Codex, Grok, Hermes, Copilot and Goose each remember across sessions, in
their own store, with their own controls.

Two memories of one user disagree. The Harness does not reliably read fidget's
tools before it answers, and fidget cannot see or clear the Harness's store, so
the user ends up with a fact in one place, a contradiction in the other, and no
single view of either.

## Decision

fidget runs no memory system. Remembering the user belongs to the Harness, in
whatever memory system it has.

One Settings toggle, **Let the Harness remember**, on by default, decides
whether the Harness remembers. Wherever a Harness has a documented switch that
fidget can set at launch, the toggle is authoritative in both directions: On
forces that memory on and Off forces it off, whatever the user's own Harness
configuration says. Where a Harness has no such switch for one direction, fidget
leaves that direction to the Harness and says so in its documentation. The
toggle changes the launch, so it takes effect on the next attach.

A Harness with no memory does not remember the user. That is the Harness's
limit, and fidget's documentation says so per Harness rather than filling the
gap.

## Considered options

- **Keep fidget's Memory and fix how the Harness reads it:** One store that
  every Harness and the HTTP Completer share, the same after a Harness switch
  or a cwd change. Rejected: it keeps a second memory beside the Harness's own,
  which fidget cannot see, and a Harness may still skip reading it.
- **Keep fidget's Memory and turn native memory off:** One store again.
  Rejected: the user may rely on the Harness's memory outside fidget, and fidget
  turning it off by default takes that away.
- **Feed fidget's facts into the Harness's memory:** Rejected: fidget would
  write into a store the user manages elsewhere, with no way to see or undo it.
- **Leave native memory as each Harness ships it, with no toggle:** Rejected:
  Codex and Grok ship it off, so the character would forget the user on those
  Harnesses for no reason the user could see or change.

## Consequences

What a character knows about the user is what its Harness knows. It may be
scoped by project (Claude keys it by the Harness's working directory, ADR-0030),
and it changes when the user switches Harness. The user reads, edits and wipes
it in the Harness, not in fidget. The HTTP Completer has no memory.

Existing memory files are left on disk, untouched. They belong to the user.

Reversing this means rebuilding a store, its tools and its Settings surface, and
reconciling it with whatever each Harness remembered in the meantime.
