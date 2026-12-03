use crate::{Payload, Steps};

/// A list of steps that run in order on one payload.
///
/// Put `#[cerebra::procedure]` on the struct and implement this trait for it:
///
/// ```no_run
/// use cerebra::prelude::*;
///
/// # #[derive(Debug)] pub struct RegisterUser { paid: bool }
/// # impl cerebra::Payload for RegisterUser {}
/// # #[cerebra::action] pub async fn create_user(_: &mut RegisterUser) {}
/// # #[cerebra::action] pub async fn charge_card(_: &mut RegisterUser) {}
/// #[cerebra::procedure]
/// pub struct RegisterUserProcedure;
///
/// impl Procedure for RegisterUserProcedure {
///     type Payload = RegisterUser;
///
///     fn steps() -> Steps<RegisterUser> {
///         steps![create_user, charge_card.run_if(|payload| payload.paid)]
///     }
/// }
///
/// # async fn example(payload: RegisterUser) -> laravel::Result<()> {
/// let payload = RegisterUserProcedure::run(payload).await?;
/// # Ok(())
/// # }
/// # fn main() {}
/// ```
///
/// `steps` must be deterministic and free of I/O: it describes the procedure, it doesn't run it.
///
/// # Durable procedures
///
/// `#[cerebra::procedure(durable, name = "users.register")]` also runs the procedure on a
/// Laravel durable workflow, its generated `<Name>Workflow` (PHP Brain's `$chain = true`).
/// `RegisterUserProcedure::start(payload)` starts a run in which each action is a recorded
/// step. A run that sleeps, retries or resumes in another worker replays the recorded steps instead of running them again. The
/// payload must be `Serialize` and `Deserialize`, and steps record it encrypted as
/// [`Stored`](crate::Stored). Inside a step, [`current_run`](crate::current_run) gives the
/// step's idempotency key. See ADR 0005.
pub trait Procedure: Named + 'static {
    /// The data every step reads and writes.
    type Payload: Payload;

    /// The steps, in the order they run.
    fn steps() -> Steps<Self::Payload>;
}

/// A procedure's stable name, set by `#[cerebra::procedure]`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is missing `#[cerebra::procedure]`",
    label = "add `#[cerebra::procedure]` to this struct",
    note = "the attribute names the procedure and generates its `run` and `step` functions"
)]
pub trait Named {
    /// The procedure's name: its module path, or `#[cerebra::procedure(name = "..")]`.
    const NAME: &'static str;

    /// `#[cerebra::procedure(queue = "..")]`: the queue of `dispatch`, and of its queued
    /// actions that have no queue of their own.
    const QUEUE: Option<&'static str>;
}
