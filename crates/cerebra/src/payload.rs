use std::future::Future;

use laravel::validation::ValidationError;

/// A workflow's or action's payload.
///
/// Derive it with `#[derive(cerebra::Payload)]` next to `laravel::validation::Validate`, so
/// the payload's `#[validate(..)]` rules run before the first step. A payload without rules
/// may implement the trait with an empty block: `impl cerebra::Payload for MyPayload {}`.
pub trait Payload: Send + Sync + 'static {
    /// Check the payload before a workflow or a standalone action runs.
    ///
    /// The default accepts every payload.
    fn validate(&self) -> impl Future<Output = Result<(), ValidationError>> + Send {
        async { Ok(()) }
    }
}

/// A workflow that needs no data, like PHP Brain's `null` payload.
impl Payload for () {}
