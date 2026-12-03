//! Panics turned into errors (ADR 0005, ADR 0012 D7): a panic message can quote a secret, and
//! one that reaches Laravel's worker is stored in `failed_jobs` as it is. Every place Cerebra
//! runs user code (a step, a queued action, a `failed` hook, a durable step) catches the panic
//! and returns it as an error, which then takes the error path: events, rollback, and
//! redaction.

use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::Flow;
use crate::step::BoxFuture;

/// Work whose panic is caught and returned as its message. Not generic: one copy serves every
/// payload type.
pub(crate) struct Caught<'a>(pub(crate) BoxFuture<'a, laravel::Result<Flow>>);

impl Future for Caught<'_> {
    type Output = Result<laravel::Result<Flow>, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let work = self.0.as_mut();
        match std::panic::catch_unwind(AssertUnwindSafe(|| work.poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
            Err(panic) => Poll::Ready(Err(panic
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default())),
        }
    }
}

/// `work`, with a panic returned as the error "`what` panicked: <message>", for the caller to
/// redact like any other.
pub(crate) async fn unwound(what: &str, work: BoxFuture<'_, laravel::Result<Flow>>) -> laravel::Result<Flow> {
    match Caught(work).await {
        Ok(result) => result,
        Err(panic) => Err(panicked(what, &panic)),
    }
}

/// The error a caught panic becomes.
pub(crate) fn panicked(what: &str, message: &str) -> laravel::Error {
    laravel::Error::msg(format!("{what} panicked: {message}"))
}
