//! Interactive terminal front-end (SPEC C6).
//!
//! * [`model`] — UI-independent state model: all screens and transitions,
//!   no terminal I/O, headless-testable.
//! * [`view`] — ratatui rendering; geometry comes only from the model's
//!   hit-test regions, so what is drawn is what is clickable.
//! * [`app`] — crossterm event loop, worker threads, and command execution
//!   against the library core (no CLI subprocesses).

pub mod app;
pub mod model;
pub mod theme;
pub mod view;
