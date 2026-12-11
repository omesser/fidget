//! Overlay-crate library surface.
//!
//! The binary pulls GTK and WebKit. Log tests must compile without that
//! shell, so they live on this lib target.

pub mod process_log;
pub mod rotating_log;
