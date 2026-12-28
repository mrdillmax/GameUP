//! Native desktop front-end (SPEC C7).
//!
//! * [`state`] — GUI-owned headless state layer: screens and transitions,
//!   no eframe or I/O, headless-testable.
//! * [`app`] — front-end glue: command execution and worker threads that
//!   report back through handlers, with panics turned into error results.
//!
//! The GUI deliberately does not share the TUI model; both front-ends call
//! the library core directly.

pub mod app;
pub mod state;
pub mod theme;
pub mod view;
