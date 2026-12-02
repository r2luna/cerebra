//! A small Laravel Rust application that uses Cerebra end to end: a workflow with a sync
//! action, a queued action and a sensitive password; a durable workflow; and a query. Its
//! layout is Cerebra's default, as `make:workflow`, `make:action` and `make:query` write it.

mod configure;

pub mod actions;
pub mod models;
pub mod queries;
pub mod testing;
pub mod workflows;

pub use configure::configure;
