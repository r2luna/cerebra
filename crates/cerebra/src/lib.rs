//! Cerebra: workflows, actions and queries for [Laravel Rust](https://laravel.com/rust/).
//!
//! A port of the PHP package Brain. A **workflow** runs **actions** in order on one typed
//! payload, inside a database transaction; a **query** reads data. Design notes are in
//! `docs/adr/`, the roadmap in `PLAN.md`.
//!
//! ```no_run
//! use cerebra::prelude::*;
//! use laravel::container::Inject;
//! use laravel::validation::Validate;
//! use serde::Serialize;
//!
//! # pub struct Users;
//! # impl Users {
//! #     pub async fn create(&self, _email: &str) -> laravel::Result<i64> { Ok(1) }
//! # }
//! #[derive(Debug, Clone, Serialize, Validate, cerebra::Payload)]
//! pub struct RegisterUser {
//!     #[validate(required, email)]
//!     pub email: String,
//!     #[validate(required, min_length(8))]
//!     pub password: SensitiveString,
//!     pub user_id: Option<i64>,
//! }
//!
//! #[cerebra::action]
//! pub async fn create_user(payload: &mut RegisterUser, users: Inject<Users>) -> laravel::Result<Flow> {
//!     payload.user_id = Some(users.create(&payload.email).await?);
//!     Ok(Flow::Continue)
//! }
//!
//! #[cerebra::workflow]
//! pub struct RegisterUserWorkflow;
//!
//! impl Workflow for RegisterUserWorkflow {
//!     type Payload = RegisterUser;
//!
//!     fn steps() -> Steps<RegisterUser> {
//!         steps![create_user]
//!     }
//! }
//!
//! # async fn example() -> laravel::Result<()> {
//! let payload = RegisterUser {
//!     email: "taylor@laravel.com".into(),
//!     password: "correct horse".into(),
//!     user_id: None,
//! };
//! let payload = RegisterUserWorkflow::run(payload).await?;
//! # Ok(())
//! # }
//! # fn main() {}
//! ```

#![warn(missing_docs)]

mod error;
pub mod events;
mod flow;
mod payload;
mod provider;
pub mod registry;
mod resolve;
mod run;
mod runner;
mod sensitive;
mod step;
mod workflow;

pub use cerebra_macros::{Payload, action, query, workflow};
pub use error::Error;
pub use flow::{Flow, IntoFlow};
pub use payload::Payload;
pub use provider::CerebraServiceProvider;
pub use resolve::Resolve;
pub use run::{CurrentRun, current_run};
pub use sensitive::{REDACTED, Redacted, Sensitive, SensitiveString, Stored, WITHHELD, redact};
pub use step::{BoxFuture, Call, Step, StepKind, Steps};
pub use workflow::Workflow;

/// The types most Cerebra code needs. Attributes stay path-qualified
/// (`#[cerebra::action]`), so nothing here clashes with `laravel::prelude`.
pub mod prelude {
    pub use crate::{Flow, Payload, Sensitive, SensitiveString, Step, Steps, Workflow, steps};
}

/// Used by the macros' output. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use inventory;
    pub use serde_json::Value;

    pub use crate::IntoFlow;
    pub use crate::Resolve;
    pub use crate::registry::__steps as steps;
    pub use crate::sensitive::{Secrets, snapshot};
    pub use crate::workflow::Named;

    /// `W` as a step of another workflow.
    pub fn nested<W: crate::Workflow>(payload: &mut W::Payload) -> crate::BoxFuture<'_, laravel::Result<crate::Flow>> {
        crate::runner::nested::<W>(payload)
    }

    /// Run `W` now. See `Workflow`.
    ///
    /// # Errors
    ///
    /// See the generated `run` function.
    pub async fn run_workflow<W: crate::Workflow>(payload: W::Payload) -> laravel::Result<W::Payload> {
        crate::runner::run_workflow::<W>(payload).await
    }

    /// Run one action on its own.
    ///
    /// # Errors
    ///
    /// See the generated `run` function.
    pub async fn run_action<P: crate::Payload>(step: crate::Step<P>, payload: &mut P) -> laravel::Result<crate::Flow> {
        crate::runner::run_action(step, payload).await
    }
}
