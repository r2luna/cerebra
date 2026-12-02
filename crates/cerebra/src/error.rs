use laravel::validation::InvalidInput;

/// Cerebra's own errors.
///
/// Errors from actions pass through unchanged as `laravel::Error`; this type only holds what
/// Cerebra itself rejects. Find it in a `laravel::Error` with `error.downcast_ref::<cerebra::Error>()`.
/// Cerebra returns `InvalidPayload` with status `422`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The payload failed its `#[validate(..)]` rules before the first step ran.
    #[error("the payload for `{target}` is invalid: {errors}")]
    InvalidPayload {
        /// The workflow or action that rejected the payload.
        target: &'static str,
        /// The failed rules, by field.
        errors: InvalidInput,
    },
}
