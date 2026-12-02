//! A small Laravel Rust application that uses Cerebra end to end: a procedure with a sync
//! action, a queued action and a sensitive password; a durable procedure; and a query. Its
//! layout is Cerebra's default, as `make:procedure`, `make:action` and `make:query` write it.

mod configure;

pub mod actions;
pub mod models;
pub mod procedures;
pub mod queries;
pub mod testing;

pub use configure::configure;
