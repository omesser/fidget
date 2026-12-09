# Where Rust tests go

A test lives with the module whose behaviour it checks. A module `foo` is `foo.rs` plus a `foo/` folder, as in rust-lang/rust.

## Pick the file

- **One module's behaviour:** `foo/tests.rs`. `foo.rs` ends with `#[cfg(test)] mod tests;`. The test may drive `foo` through the parent's API, as `engine/playback/tests.rs` drives playback through `Engine::tick`.
- **The parent's own items, or behaviour that spans its modules:** the parent's `tests.rs`. A group of these on one topic goes in `<parent>/tests/<topic>.rs`, declared in `tests.rs` as `mod <topic>;`. A topic file may share a module's name. `engine/tests/playback.rs` holds playback tests that span modules, and `engine/playback/tests.rs` holds playback's own.
- **The built crate, used from outside:** the crate's `tests/<name>.rs`, a Cargo integration test, like `crates/core/tests/character_packages.rs`. It sees only `pub` items.

New tests go in these files. An older file's inline `mod tests { … }` stays where it is until a pull request of its own moves it.

## Imports

- `foo/tests.rs` and a topic file open with `use super::*;`, which reaches their parent's private items.
- `foo/tests.rs` reaches the parent's shared fixtures with `use crate::<path>::<parent>::tests::*;`, as `use crate::engine::tests::*;`.

## Fixtures

- A fixture with one user lives in that user's file.
- A fixture shared within one module tree lives in that tree's top `tests.rs`. It is `pub(super)` when a child's `tests.rs` calls it, and private otherwise.
- A fixture shared across trees is `pub(crate)` in its module's tests, like `model::tests::with_env`.

## Visibility

A production item is as narrow as its callers allow. The parent's tests reach a child's item at `pub(super)`. Widen it that far and no further.
