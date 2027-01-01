//! The shell, and what other programs need to look like it.
//!
//! `run` is all of the daemon. A program with windows of its own takes the crate without it (`default-features = false`)
//! and has: [`theme`] for colors, type, the style sheet and the panel of a menu, and [`blob`], [`spring`] and [`canvas`] to
//! draw and move things like the shell does. `examples/overlay.rs` is such a program.
//!
//! The style sheet of the shell only reaches widgets that ask for it, see [`theme`], so it can be loaded next to another.
#![deny(missing_docs)]
pub mod blob;
pub mod canvas;
pub mod spring;
pub mod theme;

/// The messages of the shell, to ask it for something, like to close its menu. Here for [`protocol::Accent`] too
pub use protocol;
#[cfg(feature = "shell")]
pub use shell::run;

#[cfg(feature = "shell")]
mod body;
#[cfg(feature = "shell")]
mod cell;
#[cfg(feature = "shell")]
mod chart;
#[cfg(feature = "shell")]
mod field;
#[cfg(feature = "shell")]
mod history;
#[cfg(feature = "shell")]
mod markdown;
#[cfg(feature = "shell")]
mod menus;
#[cfg(feature = "shell")]
mod meter;
#[cfg(feature = "shell")]
mod pane;
#[cfg(feature = "shell")]
mod photo;
#[cfg(feature = "shell")]
mod picker;
#[cfg(feature = "shell")]
mod server;
#[cfg(feature = "shell")]
mod shell;
#[cfg(feature = "shell")]
mod stage;
#[cfg(feature = "shell")]
mod steps;
