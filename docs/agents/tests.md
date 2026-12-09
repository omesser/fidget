# Where Rust tests go

A test lives in the deepest module whose behavior it checks. A module's tests sit in a `foo/` folder beside `foo.rs`.

## Pick the file

- **Checks one module:** `foo/tests.rs`. `foo.rs` ends with `#[cfg(test)] mod tests;`. The test may use the parent's or a sibling's API to set up or run `foo`, as `engine/playback/tests.rs` starts a chase with playback's `play` and runs it with `Engine::tick`.
- **Checks how sibling modules work together, or the parent's own items:** the parent's `tests.rs`. Tests on one topic go in `<parent>/tests/<topic>.rs`, declared in `tests.rs` as `mod <topic>;`. A topic may share a module's name, like `engine/tests/playback.rs`.
- **Runs the built binary, or checks shipped data through the crate's `pub` API:** the crate's `tests/<name>.rs`, a Cargo integration test, like `crates/verify/tests/cli.rs` or `crates/core/tests/character_packages.rs`.

When two rules fit, take the parent's tests.

A file that still has an inline `mod tests { … }` takes its new tests there. Moving an inline module to `foo/tests.rs` is a pull request of its own.

## Imports

- `foo/tests.rs` and a topic file open with `use super::*;`, which reaches their parent's private items.
- `foo/tests.rs` reaches the parent's shared fixtures with `use crate::<path>::<parent>::tests::*;`, as `use crate::engine::tests::*;`.

## Fixtures

- A fixture with one user lives in that user's file.
- A fixture the parent's tests share lives in the parent's `tests.rs`. It is `pub(super)` when a child's `tests.rs` calls it, and private otherwise.
- A fixture other top-level modules call is `pub(crate)`, and its `tests` module is `#[cfg(test)] pub(crate)`, like `model::tests::with_env`.

## Visibility

A production item is as narrow as its callers allow. The parent's tests reach a child's item at `pub(super)`.
