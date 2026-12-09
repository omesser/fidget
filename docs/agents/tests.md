# Where Rust tests go

Rust has two kinds of test. Pick the kind first, then the file.

The repo-root `tests/` folder holds the JavaScript tests (`*.test.js`), not Rust tests. See `docs/DEVELOPMENT.md`.

## Integration tests

**The crate's `tests/<name>.rs`:** when the test runs the built binary, or checks shipped data through the crate's `pub` API. Cargo builds each file as its own crate, so it sees only `pub` items. Only these tests get `CARGO_BIN_EXE_*`. Examples: `crates/verify/tests/cli.rs`, `crates/core/tests/character_packages.rs`.

## Unit tests

Every other test is a unit test. It compiles inside the crate under `#[cfg(test)]` and lives in the deepest module whose behavior it checks.

- **`foo/tests.rs`:** when the test checks one module, `foo`. `foo.rs` ends with `#[cfg(test)] mod tests;`. Setup may go through the parent's or a sibling's API: `engine/playback/tests.rs` starts a chase with playback's `play` and runs it with `Engine::tick`.
- **The parent's `tests.rs`:** when the test checks how sibling modules work together, or the parent's own items. Tests on one topic go in `<parent>/tests/<topic>.rs`, declared in `tests.rs` as `mod <topic>;`. A topic may share a module's name, like `engine/tests/playback.rs`.

When both fit, use the parent's tests.

An inline `mod tests { … }` inside `foo.rs` is the older layout. A new module starts with `foo/tests.rs`. A module that still has an inline block takes its new tests there, until a pull request of its own moves the block to `foo/tests.rs`.

### Imports

- `foo/tests.rs` and a topic file open with `use super::*;`, which reaches their parent's private items.
- `foo/tests.rs` reaches the parent's shared fixtures with `use crate::<path>::<parent>::tests::*;`, as `use crate::engine::tests::*;`.

### Fixtures

- A fixture with one user lives in that user's file.
- A fixture the parent's tests share lives in the parent's `tests.rs`. It is `pub(super)` when a child's `tests.rs` calls it, and private otherwise.
- A fixture other top-level modules call is `pub(crate)`, and its `tests` module is `#[cfg(test)] pub(crate)`, like `model::tests::with_env`.

### Visibility

A production item is as narrow as its callers allow. The parent's tests reach a child's item at `pub(super)`.
