//! Cerebra: procedures, actions and queries for [Laravel Rust](https://laravel.com/rust/).
//!
//! A port of the PHP package Brain. A **procedure** runs **actions** in order on one typed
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
//! #[cerebra::procedure]
//! pub struct RegisterUserProcedure;
//!
//! impl Procedure for RegisterUserProcedure {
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
//! let payload = RegisterUserProcedure::run(payload).await?;
//! # Ok(())
//! # }
//! # fn main() {}
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

/// Every Rust example of the README compiles, and runs unless it needs an application: it is
/// tested as this item's documentation. `cfg(doctest)` keeps the file out of normal and
/// packaged builds, which don't have it.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
pub struct ReadmeDoctests;

/// The Rust examples of `docs/coming-from-brain.md`, tested the same way.
#[cfg(doctest)]
#[doc = include_str!("../../../docs/coming-from-brain.md")]
pub struct ComingFromBrainDoctests;

#[cfg(fuzzing)]
#[doc(hidden)]
#[path = "fuzz.rs"]
pub mod __fuzz;
mod caught;
mod config;
mod console;
mod dispatch;
mod durable;
mod error;
pub mod events;
mod failure;
mod flow;
pub mod listeners;
mod payload;
mod procedure;
mod provider;
pub mod registry;
mod resolve;
mod run;
mod runnable;
mod runner;
mod search;
mod sensitive;
mod step;

pub use cerebra_macros::{Payload, action, procedure, query};
pub use config::CerebraConfig;
pub use dispatch::DispatchOptions;
pub use error::Error;
pub use failure::{JobFailure, fatal, retry_after};
pub use flow::{Flow, IntoFlow};
pub use laravel::queue::JobId;
pub use payload::Payload;
pub use procedure::Procedure;
pub use provider::CerebraServiceProvider;
pub use resolve::Resolve;
pub use run::{CurrentRun, current_run};
pub use sensitive::{REDACTED, Redacted, Sensitive, SensitiveString, Stored, WITHHELD, redact};
pub use step::{BoxFuture, Call, Step, StepKind, Steps};

/// The types most Cerebra code needs. Attributes stay path-qualified
/// (`#[cerebra::action]`), so nothing here clashes with `laravel::prelude`.
pub mod prelude {
    pub use crate::{Flow, Payload, Procedure, Sensitive, SensitiveString, Step, Steps, steps};
}

/// Used by the macros' output. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use inventory;
    pub use serde_json::Value;

    pub use crate::IntoFlow;
    pub use crate::Resolve;
    pub use crate::procedure::Named;
    pub use crate::registry::__steps as steps;
    pub use crate::sensitive::{Collect, Nested, NestedPayload, NotNested, Secrets, snapshot};

    /// `W` as a step of another procedure.
    pub fn nested<W: crate::Procedure>(payload: &mut W::Payload) -> crate::BoxFuture<'_, laravel::Result<crate::Flow>> {
        crate::runner::nested::<W>(payload)
    }

    /// Run `W` now. See `Procedure`.
    ///
    /// # Errors
    ///
    /// See the generated `run` function.
    pub async fn run_procedure<W: crate::Procedure>(payload: W::Payload) -> laravel::Result<W::Payload> {
        crate::runner::run_procedure::<W>(payload).await
    }

    /// Run one action on its own.
    ///
    /// # Errors
    ///
    /// See the generated `run` function.
    pub async fn run_action<P: crate::Payload>(step: crate::Step<P>, payload: &mut P) -> laravel::Result<crate::Flow> {
        crate::runner::run_action(step, payload).await
    }

    pub use crate::run::{defer, origin};
    pub use laravel::queue::JobId;

    /// Queue one action on its own.
    ///
    /// # Errors
    ///
    /// See the generated `dispatch` function.
    pub async fn dispatch_action<P: crate::Payload, F: Future<Output = laravel::Result<JobId>>>(
        step: crate::Step<P>,
        payload: &P,
        send: F,
    ) -> laravel::Result<Option<JobId>> {
        crate::runner::dispatch_action(step, payload, send).await
    }

    /// Emit `ActionQueued`.
    ///
    /// # Errors
    ///
    /// A listener's error.
    pub async fn queued<P: crate::Payload>(
        action: &'static str,
        payload: &P,
        options: &crate::DispatchOptions,
    ) -> laravel::Result<()> {
        crate::runner::queued(action, payload, options).await
    }

    /// A queued action's dispatch options, from its attribute: `connection`, its own `queue`
    /// or else the running procedure's, and `delay`.
    pub fn dispatch_defaults(
        connection: Option<&'static str>,
        queue: Option<&'static str>,
        delay: Option<Delay>,
    ) -> crate::DispatchOptions {
        crate::DispatchOptions::defaults(connection, queue.or_else(crate::run::fallback_queue), delay)
    }

    /// Refuse a dispatch whose connection or queue holds a sensitive value of the payload, or
    /// of the run, before `ActionQueued` or Laravel sees it.
    ///
    /// # Errors
    ///
    /// A fixed message that quotes neither route.
    pub fn check_route<P: crate::Payload>(payload: &P, options: &crate::DispatchOptions) -> laravel::Result<()> {
        let mut secrets = crate::run::seen();
        secrets.merge(&payload.__secrets());
        options.checked(&secrets)
    }

    /// Hand a queued action's job to Laravel's queue.
    pub fn send<J: laravel::queue::Job>(
        job: J,
        options: crate::DispatchOptions,
    ) -> crate::BoxFuture<'static, laravel::Result<JobId>> {
        crate::dispatch::send(job, options)
    }

    /// A debounced job's ID for this dispatch: a keyed digest of `id(payload)`, or a unique ID
    /// for an inline dispatch (ADR 0008 D1).
    ///
    /// # Errors
    ///
    /// The ID shows a masked sensitive value, or the application key is missing.
    pub fn debounce_key<P: crate::Payload, T: ToString>(
        payload: &P,
        options: &crate::DispatchOptions,
        id: impl FnOnce(&P) -> T,
    ) -> laravel::Result<String> {
        crate::dispatch::debounce_key(options, &id(payload).to_string())
    }

    pub use crate::dispatch::Delay;

    /// Search model `M`'s table for `term`, for `cerebra:run` (ADR 0009 D3).
    pub fn search_model<M: laravel::model::Model>(
        query: laravel::db::Builder<M>,
        term: &str,
    ) -> crate::BoxFuture<'static, laravel::Result<Vec<crate::registry::Found>>> {
        crate::search::search(query, term)
    }

    /// Run a queued action in a worker.
    ///
    /// # Errors
    ///
    /// The action's error, redacted.
    pub async fn run_queued<P: crate::Payload, F: Future<Output = laravel::Result<crate::Flow>> + Send>(
        action: &'static str,
        payload: &P,
        origin: Option<crate::CurrentRun>,
        attempt: &laravel::queue::Attempt,
        work: F,
    ) -> laravel::Result<()> {
        crate::runner::run_queued(action, payload, origin, attempt, work).await
    }

    /// Run a queued action's `failed` hook with the job's typed failure; the hook's own error
    /// is redacted with the payload's secrets, since Laravel reports it (ADR 0010 D5).
    ///
    /// # Errors
    ///
    /// The hook's error, redacted.
    pub async fn failed_hook<P, F, Fut, R>(payload: &P, error: &laravel::Error, hook: F) -> laravel::Result<()>
    where
        P: crate::Payload,
        F: FnOnce(crate::JobFailure) -> Fut + Send,
        Fut: Future<Output = R> + Send,
        R: crate::IntoFlow,
    {
        let secrets = payload.__secrets();
        let failure = crate::JobFailure::of(error, &secrets);
        // A panicking hook fails like an erroring one, redacted (ADR 0012 D7).
        let work = Box::pin(async move { hook(failure).await.into_flow() });
        crate::caught::unwound("the `failed` hook", work)
            .await
            .map(drop)
            .map_err(|error| crate::runner::redacted(&error, &secrets))
    }

    /// Validate and queue a whole procedure.
    ///
    /// # Errors
    ///
    /// `InvalidPayload`, or the queue's error.
    pub async fn dispatch_procedure<W, F, Sent>(payload: W::Payload, send: F) -> laravel::Result<JobId>
    where
        W: crate::Procedure,
        F: FnOnce(W::Payload) -> Sent,
        Sent: Future<Output = laravel::Result<JobId>>,
    {
        crate::runner::dispatch_procedure::<W, F, Sent>(payload, send).await
    }

    pub use crate::durable::{ANNOUNCED, FAILED, FAILED_V1, FINISHED, FOLLOW_UPS, STARTED};
    pub use crate::runnable::{Decodable, NotDecodable, Probe, Sender};

    /// The runner of procedure `W`, for `cerebra:run`.
    pub fn procedure_runner<W: crate::Procedure>(
        decode: fn(Value) -> laravel::Result<W::Payload>,
        dispatch: Option<(crate::registry::Dispatch, Sender<W::Payload>)>,
    ) -> crate::registry::Runner {
        crate::runnable::procedure::<W>(decode, dispatch)
    }

    /// The runner of an action, for `cerebra:run`.
    pub fn action_runner<P: crate::Payload>(
        step: fn() -> crate::Step<P>,
        decode: fn(Value) -> laravel::Result<P>,
        dispatch: Option<(crate::registry::Dispatch, Sender<P>)>,
    ) -> crate::registry::Runner {
        crate::runnable::action(step, decode, dispatch)
    }
    pub use laravel::time::ZonedDateTimeArithmetic;
    pub use laravel::workflow::RunId;

    /// Validate a durable procedure's payload, then start its run with `start`.
    ///
    /// # Errors
    ///
    /// `InvalidPayload`, or the workflow store's error.
    pub async fn start_durable<W, F, Started, T>(payload: W::Payload, start: F) -> laravel::Result<T>
    where
        W: crate::Procedure,
        F: FnOnce(crate::Stored<W::Payload>) -> Started,
        Started: std::future::IntoFuture<Output = laravel::Result<T>>,
    {
        crate::durable::start::<W, F, Started, T>(payload, start).await
    }

    /// Run a durable procedure's steps, from its adapter's `handle`.
    ///
    /// # Errors
    ///
    /// The run's error, redacted.
    pub async fn drive_durable<W>(
        run: &laravel::workflow::Run,
        payload: W::Payload,
    ) -> laravel::Result<crate::Stored<W::Payload>>
    where
        W: crate::Procedure,
        W::Payload: serde::Serialize + serde::de::DeserializeOwned,
    {
        crate::durable::drive::<W>(run, payload).await
    }

    /// Run a dispatched procedure in a worker.
    ///
    /// # Errors
    ///
    /// The run's error, redacted.
    pub async fn run_dispatched<W: crate::Procedure>(
        payload: W::Payload,
        attempt: &laravel::queue::Attempt,
    ) -> laravel::Result<()> {
        crate::runner::run_dispatched::<W>(payload, attempt).await
    }
}
