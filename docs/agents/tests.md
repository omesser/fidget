# Where Rust tests go

A test lives beside the items it calls. The layout follows rust-lang/rust: a module named `foo` is `foo.rs` plus a `foo/` folder, and never `foo/mod.rs`.

## Pick the file

Take the first rule that fits.

1. **One module's items.** Put the test in `foo/tests.rs`. `foo.rs` ends with `#[cfg(test)] mod tests;`, and `foo/tests.rs` opens with `use super::*;`, which reaches `foo`'s private items.
2. **The parent's own items, or items from two or more child modules.** Put the test in the parent's `tests.rs`, for example `engine/tests.rs` for `engine.rs`.
3. **A topic that crowds the parent's `tests.rs`.** Put it in `<parent>/tests/<topic>.rs`, declared in that `tests.rs` as `mod <topic>;`. It opens with `use super::*;`.
4. **Only the crate's public API.** Put it in the crate's `tests/<name>.rs`, as a Cargo integration test, like `crates/core/tests/character_packages.rs`.

An inline `mod tests { … }` block in an older file stays inline. Moving it to `foo/tests.rs` is a pull request of its own.

## Fixtures

- A fixture with one user lives in that user's file.
- A fixture two or more files share lives in the closest common parent's `tests.rs`. It is `pub(super)` only when a child module's `tests.rs` calls it.

## Visibility

- A production item stays as narrow as its callers allow. `foo/tests.rs` reaches `foo`'s private items through `use super::*`.
- The parent's tests reach a child's item only at `pub(super)`. Widen it that far and no further.
- A test that reaches into a sibling module moves: to the module whose items it calls, or to the parent's tests when it calls several.

## Platform code

A file with a Windows `cfg` goes on the `windows-gate` list in `.github/workflows/tests.yml`, and `tests/windows-gate-paths.test.js` names any file missing from it.
