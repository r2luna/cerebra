use crate::{Payload, Steps};

/// A list of steps that run in order on one payload.
///
/// Put `#[cerebra::workflow]` on the struct and implement this trait for it:
///
/// ```no_run
/// use cerebra::prelude::*;
///
/// # #[derive(Debug)] pub struct RegisterUser { paid: bool }
/// # impl cerebra::Payload for RegisterUser {}
/// # #[cerebra::action] pub async fn create_user(_: &mut RegisterUser) {}
/// # #[cerebra::action] pub async fn charge_card(_: &mut RegisterUser) {}
/// #[cerebra::workflow]
/// pub struct RegisterUserWorkflow;
///
/// impl Workflow for RegisterUserWorkflow {
///     type Payload = RegisterUser;
///
///     fn steps() -> Steps<RegisterUser> {
///         steps![create_user, charge_card.run_if(|payload| payload.paid)]
///     }
/// }
///
/// # async fn example(payload: RegisterUser) -> laravel::Result<()> {
/// let payload = RegisterUserWorkflow::run(payload).await?;
/// # Ok(())
/// # }
/// # fn main() {}
/// ```
///
/// `steps` must be deterministic and free of I/O: it describes the workflow, it doesn't run it.
///
/// # Durable workflows
///
/// `#[cerebra::workflow(durable, name = "users.register")]` also makes the workflow a Laravel
/// durable workflow (PHP Brain's `$chain = true`). `RegisterUserWorkflow::start(payload)`
/// starts a run in which each action is a recorded step. A run that sleeps, retries or
/// resumes in another worker replays the recorded steps instead of running them again. The
/// payload must be `Serialize` and `Deserialize`, and steps record it encrypted as
/// [`Stored`](crate::Stored). Inside a step, [`current_run`](crate::current_run) gives the
/// step's idempotency key. See ADR 0005.
pub trait Workflow: Named + 'static {
    /// The data every step reads and writes.
    type Payload: Payload;

    /// The steps, in the order they run.
    fn steps() -> Steps<Self::Payload>;
}

/// A workflow's stable name, set by `#[cerebra::workflow]`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is missing `#[cerebra::workflow]`",
    label = "add `#[cerebra::workflow]` to this struct",
    note = "the attribute names the workflow and generates its `run` and `step` functions"
)]
pub trait Named {
    /// The workflow's name: its module path, or `#[cerebra::workflow(name = "..")]`.
    const NAME: &'static str;

    /// `#[cerebra::workflow(queue = "..")]`: the queue of `dispatch`, and of its queued
    /// actions that have no queue of their own.
    const QUEUE: Option<&'static str>;
}
