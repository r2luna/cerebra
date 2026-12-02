use std::fmt;
use std::future::Future;
use std::pin::Pin;

use crate::Flow;

/// A boxed, sendable future: what a type-erased step returns.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The type-erased call behind a step.
pub type Call<P> = for<'a> fn(&'a mut P) -> BoxFuture<'a, laravel::Result<Flow>>;

/// A step list, as [`Workflow::steps`](crate::Workflow::steps) returns it.
pub type Steps<P> = Vec<Step<P>>;

/// Whether a step is an action or a nested workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// A `#[cerebra::action]` function.
    Action,
    /// A `#[cerebra::action(queued)]` function: the step queues it (ADR 0004).
    Queued,
    /// A `#[cerebra::workflow]` run as a step of another workflow.
    Workflow,
}

/// One step of a workflow: an action or a nested workflow, with an optional `run_if`.
///
/// Build steps with [`steps!`](crate::steps), or with the `step()` function that
/// `#[cerebra::action]` and `#[cerebra::workflow]` generate.
pub struct Step<P: 'static> {
    name: &'static str,
    kind: StepKind,
    call: Call<P>,
    run_if: Option<fn(&P) -> bool>,
}

impl<P> Step<P> {
    #[doc(hidden)]
    #[must_use]
    pub const fn __new(name: &'static str, kind: StepKind, call: Call<P>) -> Self {
        Self {
            name,
            kind,
            call,
            run_if: None,
        }
    }

    /// Run the step only when `predicate` returns `true`; otherwise emit
    /// [`ActionSkipped`](crate::events::ActionSkipped) and go on.
    ///
    /// The predicate must be a pure function of the payload (ADR 0001, Q5).
    #[must_use]
    pub fn run_if(mut self, predicate: fn(&P) -> bool) -> Self {
        self.run_if = Some(predicate);
        self
    }

    /// The step's name: the action's or workflow's path, such as `app::cerebra::create_user`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Whether the step is an action or a nested workflow.
    #[must_use]
    pub const fn kind(&self) -> StepKind {
        self.kind
    }

    /// Whether the step has a `run_if` predicate.
    #[must_use]
    pub const fn is_conditional(&self) -> bool {
        self.run_if.is_some()
    }

    pub(crate) fn should_skip(&self, payload: &P) -> bool {
        self.run_if.is_some_and(|run_if| !run_if(payload))
    }

    pub(crate) fn call<'a>(&self, payload: &'a mut P) -> BoxFuture<'a, laravel::Result<Flow>> {
        (self.call)(payload)
    }
}

impl<P> Clone for Step<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for Step<P> {}

impl<P> fmt::Debug for Step<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Step")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("conditional", &self.is_conditional())
            .finish_non_exhaustive()
    }
}

/// Build a workflow's step list from actions and nested workflows.
///
/// Each entry is a path to a `#[cerebra::action]` function or a `#[cerebra::workflow]`
/// struct, optionally followed by `.run_if(predicate)`:
///
/// ```no_run
/// use cerebra::prelude::*;
///
/// # pub struct RegisterUser { paid: bool }
/// # impl cerebra::Payload for RegisterUser {}
/// # #[cerebra::action] pub async fn create_user(_: &mut RegisterUser) {}
/// # #[cerebra::action] pub async fn charge_card(_: &mut RegisterUser) {}
/// # mod billing {
/// #     use super::*;
/// #     #[cerebra::workflow] pub struct SendInvoices;
/// #     impl Workflow for SendInvoices {
/// #         type Payload = RegisterUser;
/// #         fn steps() -> Steps<RegisterUser> { steps![] }
/// #     }
/// # }
/// fn steps() -> Steps<RegisterUser> {
///     steps![
///         create_user,
///         charge_card.run_if(|payload| payload.paid),
///         billing::SendInvoices,
///     ]
/// }
/// # fn main() { let _ = steps(); }
/// ```
#[macro_export]
macro_rules! steps {
    ($($($segment:ident)::+ $(.run_if($predicate:expr))?),* $(,)?) => {
        ::std::vec![$($($segment)::+::step() $(.run_if($predicate))?),*]
    };
}
