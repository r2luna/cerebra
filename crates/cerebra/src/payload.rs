use std::future::Future;

use laravel::validation::ValidationError;
use serde_json::Value;

/// A workflow's or action's payload.
///
/// Derive it with `#[derive(Serialize, Validate, cerebra::Payload)]`: the payload's
/// `#[validate(..)]` rules run before the first step, events carry a redacted
/// [`snapshot`](Self::snapshot), and error messages are redacted with its sensitive values
/// (ADR 0002). Mark sensitive fields `#[sensitive]`; their type must be [`SensitiveString`],
/// [`Sensitive<T>`] or another [`Redacted`] type.
///
/// A payload without rules or serialization may implement the trait with an empty block,
/// `impl cerebra::Payload for MyPayload {}`; its events then carry no snapshot.
///
/// [`SensitiveString`]: crate::SensitiveString
/// [`Sensitive<T>`]: crate::Sensitive
/// [`Redacted`]: crate::Redacted
pub trait Payload: Send + Sync + 'static {
    /// Check the payload before a workflow or a standalone action runs.
    ///
    /// The default accepts every payload.
    fn validate(&self) -> impl Future<Output = Result<(), ValidationError>> + Send {
        async { Ok(()) }
    }

    /// The payload as JSON with every sensitive value shown as `[redacted]`, as events carry it.
    ///
    /// The default is `null`.
    fn snapshot(&self) -> Value {
        Value::Null
    }

    /// The names of the payload's sensitive fields: the ones marked `#[sensitive]` and the ones
    /// whose type is `SensitiveString` or `Sensitive<T>`. Every workflow and action using the
    /// payload inherits them, which is Brain's `#[Sensitive]` on a workflow class.
    #[must_use]
    fn sensitive_keys() -> &'static [&'static str]
    where
        Self: Sized,
    {
        &[]
    }

    /// The plaintext of the payload's sensitive values, for `cerebra::redact`. Never log it.
    #[doc(hidden)]
    fn __secrets(&self) -> crate::sensitive::Secrets {
        crate::sensitive::Secrets::default()
    }
}

/// A workflow that needs no data, like PHP Brain's `null` payload.
impl Payload for () {}
