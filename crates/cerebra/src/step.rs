use std::fmt;
use std::future::Future;
use std::pin::Pin;

use laravel::time::ZonedDateTimeArithmetic;

use crate::Flow;

/// A boxed, sendable future: what a type-erased step returns.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The type-erased call behind a step.
pub type Call<P> = for<'a> fn(&'a mut P) -> BoxFuture<'a, laravel::Result<Flow>>;

/// A step list, as [`Procedure::steps`](crate::Procedure::steps) returns it.
pub type Steps<P> = Vec<Step<P>>;

/// Whether a step is an action or a nested procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// A `#[cerebra::action]` function.
    Action,
    /// A `#[cerebra::action(queued)]` function: the step queues it (ADR 0004).
    Queued,
    /// A `#[cerebra::procedure]` run as a step of another procedure.
    Procedure,
}

/// One step of a procedure: an action or a nested procedure, with an optional `run_if`.
///
/// Build steps with [`steps!`](crate::steps), or with the `step()` function that
/// `#[cerebra::action]` and `#[cerebra::procedure]` generate.
pub struct Step<P: 'static> {
    name: &'static str,
    kind: StepKind,
    call: Call<P>,
    /// The call a durable procedure makes: for a queued action, the action itself (ADR 0005 D5).
    inline: Call<P>,
    run_if: Option<fn(&P) -> bool>,
    durable: Durable,
    /// For a nested procedure: its steps and its queue, which a durable run flattens into its
    /// own steps (ADR 0010 D1).
    nested: Option<Nested<P>>,
}

/// A nested procedure's steps and queue.
#[doc(hidden)]
pub struct Nested<P: 'static> {
    pub(crate) steps: fn() -> Steps<P>,
    pub(crate) queue: Option<&'static str>,
}

impl<P> Clone for Nested<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for Nested<P> {}

/// How a durable procedure runs a step: Laravel's retry, backoff and timeout options, and a
/// queued action's delay (ADR 0005 D6). A plain procedure ignores them.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Durable {
    pub(crate) tries: Option<u32>,
    pub(crate) backoff: Option<fn() -> Vec<ZonedDateTimeArithmetic>>,
    pub(crate) timeout: Option<fn() -> ZonedDateTimeArithmetic>,
    pub(crate) delay: Option<fn() -> crate::dispatch::Delay>,
}

impl<P> Step<P> {
    #[doc(hidden)]
    #[must_use]
    pub const fn __new(name: &'static str, kind: StepKind, call: Call<P>) -> Self {
        Self {
            name,
            kind,
            call,
            inline: call,
            run_if: None,
            durable: Durable {
                tries: None,
                backoff: None,
                timeout: None,
                delay: None,
            },
            nested: None,
        }
    }

    /// A nested procedure's steps and queue, for a durable run to flatten (ADR 0010 D1).
    #[doc(hidden)]
    #[must_use]
    pub const fn __flatten(mut self, steps: fn() -> Steps<P>, queue: Option<&'static str>) -> Self {
        self.nested = Some(Nested { steps, queue });
        self
    }

    /// A queued action: `call` queues it, `inline` runs it, in a durable procedure (ADR 0005 D5).
    #[doc(hidden)]
    #[must_use]
    pub const fn __queued(name: &'static str, call: Call<P>, inline: Call<P>) -> Self {
        let mut step = Self::__new(name, StepKind::Queued, call);
        step.inline = inline;
        step
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn __tries(mut self, tries: u32) -> Self {
        self.durable.tries = Some(tries);
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn __backoff(mut self, backoff: fn() -> Vec<ZonedDateTimeArithmetic>) -> Self {
        self.durable.backoff = Some(backoff);
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn __timeout(mut self, timeout: fn() -> ZonedDateTimeArithmetic) -> Self {
        self.durable.timeout = Some(timeout);
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub const fn __delay(mut self, delay: fn() -> crate::dispatch::Delay) -> Self {
        self.durable.delay = Some(delay);
        self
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

    /// The step's name: the action's or procedure's path, such as `app::cerebra::create_user`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Whether the step is an action or a nested procedure.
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

    /// The step as a durable procedure runs it: a queued action becomes an action that runs
    /// in the step, with its events (ADR 0005 D5).
    pub(crate) const fn inline(self) -> Self {
        let kind = match self.kind {
            StepKind::Queued => StepKind::Action,
            kind => kind,
        };
        Self {
            kind,
            call: self.inline,
            ..self
        }
    }

    pub(crate) const fn durable(&self) -> Durable {
        self.durable
    }

    pub(crate) const fn nested(&self) -> Option<Nested<P>> {
        self.nested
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

/// Build a procedure's step list from actions and nested procedures.
///
/// Each entry is a path to a `#[cerebra::action]` function or a `#[cerebra::procedure]`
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
/// #     #[cerebra::procedure] pub struct SendInvoices;
/// #     impl Procedure for SendInvoices {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Steps<()> {
        Vec::new()
    }

    #[test]
    fn a_nested_procedure_s_steps_are_kept_with_its_step() {
        let nested = Nested::<()> {
            steps: none,
            queue: Some("mail"),
        };
        #[allow(clippy::clone_on_copy, reason = "the manual `Clone` impl is what is tested")]
        let copy = nested.clone();
        assert_eq!(copy.queue, Some("mail"));
        assert!((copy.steps)().is_empty());
    }
}
