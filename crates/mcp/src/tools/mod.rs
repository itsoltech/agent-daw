//! Tool logic, as plain functions over a [`crate::session::Session`]. Each function is
//! independently testable; `server.rs` only adapts these to the MCP tool-call protocol.

pub mod arrange;
pub mod audio;
pub mod clips;
pub mod compose;
pub mod controllers;
pub mod delivery;
pub mod devices;
pub mod diagnostics;
pub mod library;
pub mod match_eq;
pub mod midi;
pub mod mix;
pub mod modulation;
pub mod musical;
pub mod notes;
pub mod playback;
pub mod portable;
pub mod presets;
pub mod print;
pub mod production;
pub mod project;
pub mod render;
pub mod samples;
pub mod tracks;
pub mod tuning;
pub mod vocal;
pub mod vocal_regions;
