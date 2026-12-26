//! Particle systems (Note KN): a mesh stores their rules, so they are simulated. The numbers the file doesn't explain
//! (how hard gravity pulls, how a quad is sized and turned) were measured on particles the game drew, in captures of CS
//! 1.9.0 (`plan/effects/2026-12-25-particles-design.md`).
mod read;
mod sim;

pub use read::{read_all, Found, Settled};
pub use sim::*;
