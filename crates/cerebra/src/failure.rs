//! How an action's error is classified, and how that classification survives redaction
//! (ADR 0010 D2, D5).
//!
//! Laravel's `workflow::fatal` and `workflow::retry_after` wrap an error in private types. When
//! Cerebra must replace an error because its message holds a secret, it rebuilds the
//! classification on the redacted error: [`fatal`] and [`retry_after`] keep theirs, and
//! Laravel's own `fatal` is recognised by its type name, which Cerebra reads from a probe
//! (`laravel::Error::type_name`) rather than spelling it.

use std::fmt;
use std::sync::OnceLock;

use laravel::time::Moment;

use crate::runner::Redacted;
use crate::sensitive::Secrets;

/// Mark an action's error as final: a durable step fails without another try, and a queued
/// job fails without a retry. Like Laravel's `workflow::fatal`, but the mark survives
/// Cerebra's redaction of an error that quotes a secret.
///
/// ```
/// # #[derive(Debug, thiserror::Error)] #[error("the card was declined")] struct Declined;
/// fn declined() -> laravel::Error {
///     cerebra::fatal(laravel::Error::new(402, Declined))
/// }
/// assert_eq!(declined().status().as_u16(), 402);
/// ```
pub fn fatal(error: impl Into<laravel::Error>) -> laravel::Error {
    marked(Mark::Fatal, error.into())
}

/// Mark an action's error with when a durable step should be tried again, in place of its
/// backoff: a span from now or a time. Like Laravel's `workflow::retry_after`, but the time
/// survives Cerebra's redaction of an error that quotes a secret. Outside a durable procedure
/// the error is an ordinary one.
pub fn retry_after(when: impl Into<Moment>, error: impl Into<laravel::Error>) -> laravel::Error {
    marked(Mark::RetryAfter(when.into()), error.into())
}

fn marked(mark: Mark, inner: laravel::Error) -> laravel::Error {
    laravel::Error::new(inner.status(), Marked { mark, inner })
}

/// An error marked by [`fatal`] or [`retry_after`].
#[derive(Debug)]
struct Marked {
    mark: Mark,
    inner: laravel::Error,
}

impl fmt::Display for Marked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.inner)
    }
}

impl std::error::Error for Marked {}

#[derive(Debug, Clone, Copy)]
enum Mark {
    Fatal,
    RetryAfter(Moment),
}

/// What an error says about retrying it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// An ordinary error.
    Plain,
    /// Marked by [`fatal`].
    Fatal,
    /// Marked by [`retry_after`], with its time.
    RetryAfter(Moment),
    /// Laravel's own `workflow::fatal`.
    LaravelFatal,
    /// Laravel's own `workflow::retry_after`, whose time is private.
    LaravelRetryAfter,
}

impl Class {
    /// Whether the error asks not to be retried.
    pub(crate) const fn is_fatal(self) -> bool {
        matches!(self, Self::Fatal | Self::LaravelFatal)
    }
}

/// How `error` is classified.
pub(crate) fn classify(error: &laravel::Error) -> Class {
    static LARAVEL: OnceLock<(&'static str, &'static str)> = OnceLock::new();
    if let Some(marked) = error.downcast_ref::<Marked>() {
        return match marked.mark {
            Mark::Fatal => Class::Fatal,
            Mark::RetryAfter(at) => Class::RetryAfter(at),
        };
    }
    let (fatal, retry) = *LARAVEL.get_or_init(|| {
        let probe = || laravel::Error::msg("");
        (
            laravel::workflow::fatal(probe()).type_name(),
            laravel::workflow::retry_after(Moment::from(std::time::Duration::ZERO), probe()).type_name(),
        )
    });
    match error.type_name() {
        name if name == fatal => Class::LaravelFatal,
        name if name == retry => Class::LaravelRetryAfter,
        _ => Class::Plain,
    }
}

/// `error` as Cerebra hands it to Laravel's workflow engine, which stores `{error:#}`, causes
/// included (ADR 0002 D7). An error without a secret is handed over as it is, Cerebra's own
/// marks turned into Laravel's; one with a secret is replaced with its redacted text and
/// status, and keeps its classification: `fatal` stays fatal and Cerebra's `retry_after`
/// keeps its time. Laravel's own `retry_after` can't: its time is private, so the step is
/// retried after its backoff (ADR 0010 D2).
pub(crate) fn handed(error: laravel::Error, secrets: &Secrets) -> laravel::Error {
    let full = format!("{error:#}");
    let clean = secrets.redact(&full);
    let class = classify(&error);
    let error = if clean == full {
        error
    } else {
        laravel::Error::new(error.status(), Redacted(clean))
    };
    match class {
        Class::Fatal | Class::LaravelFatal if !is_laravel_fatal(&error) => laravel::workflow::fatal(error),
        Class::RetryAfter(at) => laravel::workflow::retry_after(at, error),
        _ => error,
    }
}

fn is_laravel_fatal(error: &laravel::Error) -> bool {
    classify(error) == Class::LaravelFatal
}

/// Why a queued job failed, as Cerebra hands it to Laravel and to the action's `failed` hook:
/// its status, its message redacted with the payload's secrets, the name of the original
/// error's type, and whether it was marked [`fatal`] (ADR 0010 D5). Match on it with
/// `error.downcast_ref::<cerebra::JobFailure>()`, for example in a listener of Laravel's
/// queue events.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct JobFailure {
    /// The original error's HTTP status, such as `422` or `500`.
    pub status: u16,
    /// The original error's message, causes included, with every sensitive value redacted.
    pub message: String,
    /// The original error's type, as `laravel::Error::type_name` gives it, for diagnostics.
    pub type_name: &'static str,
    /// Whether the action marked the error [`fatal`], so the job wasn't retried.
    pub fatal: bool,
}

impl JobFailure {
    /// `error` as a job failure, redacted with `secrets`. An error that already is one is kept.
    pub(crate) fn of(error: &laravel::Error, secrets: &Secrets) -> Self {
        if let Some(failure) = error.downcast_ref::<Self>() {
            return failure.clone();
        }
        Self {
            status: error.status().as_u16(),
            message: secrets.redact(&format!("{error:#}")),
            type_name: original_type(error),
            fatal: classify(error).is_fatal(),
        }
    }

    /// The failure as an error for Laravel, with its status.
    pub(crate) fn into_error(self) -> laravel::Error {
        laravel::Error::new(self.status, self)
    }
}

/// The type of the error a mark wraps, or the error's own.
fn original_type(error: &laravel::Error) -> &'static str {
    error
        .downcast_ref::<Marked>()
        .map_or_else(|| error.type_name(), |marked| marked.inner.type_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> Secrets {
        Secrets::of(&crate::SensitiveString::from("synthetic-failure-token"))
    }

    fn secret_error() -> laravel::Error {
        laravel::Error::new(402, Redacted("token synthetic-failure-token declined".into()))
    }

    #[test]
    fn marks_are_classified() {
        assert_eq!(classify(&fatal(laravel::Error::msg("x"))), Class::Fatal);
        let at = Moment::from(std::time::Duration::from_secs(30));
        assert_eq!(
            classify(&retry_after(at, laravel::Error::msg("x"))),
            Class::RetryAfter(at)
        );
        assert_eq!(
            classify(&laravel::workflow::fatal(laravel::Error::msg("x"))),
            Class::LaravelFatal
        );
        assert_eq!(
            classify(&laravel::workflow::retry_after(at, laravel::Error::msg("x"))),
            Class::LaravelRetryAfter
        );
        assert_eq!(classify(&laravel::Error::msg("x")), Class::Plain);
        assert!(Class::Fatal.is_fatal() && Class::LaravelFatal.is_fatal());
        assert!(!Class::Plain.is_fatal() && !Class::RetryAfter(at).is_fatal());
    }

    #[test]
    fn redaction_keeps_the_classification() {
        let at = Moment::from(std::time::Duration::from_secs(30));
        for (error, expected) in [
            (fatal(secret_error()), Class::LaravelFatal),
            (laravel::workflow::fatal(secret_error()), Class::LaravelFatal),
            (retry_after(at, secret_error()), Class::LaravelRetryAfter),
            (laravel::workflow::retry_after(at, secret_error()), Class::Plain),
            (secret_error(), Class::Plain),
        ] {
            let handed = handed(error, &secrets());
            assert_eq!(classify(&handed), expected, "{handed:#}");
            assert_eq!(format!("{handed:#}"), "token [redacted] declined");
            assert_eq!(handed.status().as_u16(), 402);
        }
        // Without a secret, Laravel's marks are handed over as they are, and Cerebra's become
        // Laravel's.
        let plain = laravel::Error::msg("declined");
        assert_eq!(classify(&handed(fatal(plain), &secrets())), Class::LaravelFatal);
        let laravel = laravel::workflow::fatal(laravel::Error::msg("declined"));
        assert_eq!(classify(&handed(laravel, &secrets())), Class::LaravelFatal);
        let unmarked = handed(laravel::Error::msg("declined"), &secrets());
        assert_eq!(classify(&unmarked), Class::Plain);
    }

    #[test]
    fn job_failures_are_typed_and_redacted() {
        let failure = JobFailure::of(&fatal(secret_error()), &secrets());
        assert_eq!(failure.status, 402);
        assert_eq!(failure.message, "token [redacted] declined");
        assert!(failure.type_name.ends_with("Redacted"), "{}", failure.type_name);
        assert!(failure.fatal);
        let error = failure.clone().into_error();
        assert_eq!(error.status().as_u16(), 402);
        assert_eq!(JobFailure::of(&error, &Secrets::default()), failure, "kept as it is");
        assert!(!JobFailure::of(&secret_error(), &secrets()).fatal);
    }
}
