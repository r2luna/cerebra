//! Cerebra: workflows, actions and queries for [Laravel Rust](https://laravel.com/rust/).
//!
//! A port of the PHP package Brain. Phase 0 only sets up the crate. The design is in
//! `docs/adr/0001-design.md` and the roadmap in `PLAN.md`.

// Phase 1 adds `pub use cerebra_macros::{action, query, workflow};`. The dependency is
// already wired so the workspace layout is final.
use cerebra_macros as _;

mod provider;

pub use provider::CerebraServiceProvider;
