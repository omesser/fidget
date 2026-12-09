# Where Rust tests go

A test lives with the module whose behaviour it checks. A module's tests sit in a `foo/` folder beside `foo.rs`, as in rust-lang/rust.

## Pick the file

- **Starts through `foo`'s own items:** `foo/tests.rs`. `foo.rs` ends with `#[cfg(test)] mod tests;`. The test may then step the parent, as `engine/playback/tests.rs` starts a chase with playback's `play` and runs it with `Engine::tick`.
- **Drives only the parent's API:** the parent's `tests.rs`. Tests on one topic go in `<parent>/tests/<topic>.rs`, declared in `tests.rs` as `mod <topic>;`. A topic may share a module's name, like `engine/tests/playback.rs`.
- **Checks the crate from outside:** the crate's `tests/<name>.rs`, a Cargo integration test. Use it for shipped data and the `pub` contract end to end, like `crates/core/tests/character_packages.rs`.

New tests go in these files. An older file's inline `mod tests { … }` stays where it is until a pull request of its own moves it.

## Imports

- `foo/tests.rs` and a topic file open with `use super::*;`, which reaches their parent's private items.
- `foo/tests.rs` reaches the parent's shared fixtures with `use crate::<path>::<parent>::tests::*;`, as `use crate::engine::tests::*;`.

## Fixtures

- A fixture with one user lives in that user's file.
- A fixture the parent's tests share lives in the parent's `tests.rs`. It is `pub(super)` when a child's `tests.rs` calls it, and private otherwise.
- A fixture other top-level modules call is `pub(crate)`, in a `#[cfg(test)] pub(crate) mod tests;`, like `model::tests::with_env`.

## Visibility

A production item is as narrow as its callers allow. The parent's tests reach a child's item at `pub(super)`. Widen it that far and no further.
