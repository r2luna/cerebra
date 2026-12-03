//! Procedural macros for [Cerebra](https://docs.rs/cerebra).
//!
//! Don't depend on this crate directly: use `cerebra`, which re-exports these macros as
//! `#[cerebra::action]`, `#[cerebra::procedure]`, `#[cerebra::query]` and
//! `#[derive(cerebra::Payload)]`.
//!
//! This file only holds the `proc_macro` entry points, which can't run outside the compiler;
//! the expansions live in the other modules, where unit tests cover them.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use proc_macro::TokenStream;

mod action;
mod options;
mod payload;
mod procedure;
mod query;
mod schema;

/// Turn an `async fn(payload: &mut P, ..)` into a Cerebra action.
///
/// Generates a companion module with the same name holding `NAME`, `step()` and `run()`, and
/// registers the action for `cerebra:show`. Options: `run_if`, `queued` and the job options
/// (`queue`, `connection`, `name`, `delay`, `tries`, `max_errors`, `backoff`, `timeout`,
/// `retry_for`, `debounce_for`, `max_wait`, `debounce_id`, `failed`), and `payloads = [..]`;
/// the `cerebra` skill's `references/macros.md` lists each with its rules.
#[proc_macro_attribute]
pub fn action(attribute: TokenStream, item: TokenStream) -> TokenStream {
    finish(action::expand(attribute.into(), item.into()))
}

/// Name a procedure struct and generate its `run` and `step` functions.
///
/// Options: `name = "stable.name"`, `queue = ".."`, and `queued` or `durable` (a durable
/// procedure runs on a Laravel workflow and needs a `name`).
#[proc_macro_attribute]
pub fn procedure(attribute: TokenStream, item: TokenStream) -> TokenStream {
    finish(procedure::expand(attribute.into(), item.into()))
}

/// Register a query function for `cerebra:show`. The function itself is unchanged.
#[proc_macro_attribute]
pub fn query(attribute: TokenStream, item: TokenStream) -> TokenStream {
    finish(query::expand(attribute.into(), item.into()))
}

/// Implement `cerebra::Payload`: validation through `laravel::validation::Validate`, redacted
/// snapshots and secrets through `serde::Serialize`, and `#[sensitive]` field keys.
#[proc_macro_derive(Payload, attributes(sensitive, payload))]
pub fn payload(item: TokenStream) -> TokenStream {
    finish(payload::expand(item.into()))
}

fn finish(expanded: syn::Result<proc_macro2::TokenStream>) -> TokenStream {
    expanded.unwrap_or_else(syn::Error::into_compile_error).into()
}
