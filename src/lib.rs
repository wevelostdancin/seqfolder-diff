//! SeqFolder Diff core: manifest, scanning, hashing, verification, and reports.
//!
//! The core is plain Rust and does not depend on CPUI. The desktop application in
//! `src/app.rs` is a thin consumer of this API.

pub mod core;
