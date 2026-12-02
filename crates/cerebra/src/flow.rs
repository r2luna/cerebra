/// What an action tells the procedure runner to do next.
///
/// Returning [`Flow::Cancel`] replaces PHP Brain's `$this->cancelProcedure()`: the runner
/// stops the current procedure before the next step and emits
/// [`ActionCancelled`](crate::events::ActionCancelled) for that step. Cancelling inside a
/// nested procedure only stops the nested procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flow {
    /// Run the next step.
    #[default]
    Continue,
    /// Stop the current procedure; the steps already run are kept.
    Cancel,
}

/// The return types an action may have: `()`, [`Flow`], or a `Result` of either.
#[diagnostic::on_unimplemented(
    message = "an action can't return `{Self}`",
    note = "return `()`, `cerebra::Flow`, `laravel::Result<()>` or `laravel::Result<cerebra::Flow>`"
)]
pub trait IntoFlow {
    /// Normalize the action's output.
    ///
    /// # Errors
    ///
    /// Returns the action's own error.
    fn into_flow(self) -> laravel::Result<Flow>;
}

impl IntoFlow for Flow {
    fn into_flow(self) -> laravel::Result<Flow> {
        Ok(self)
    }
}

impl IntoFlow for () {
    fn into_flow(self) -> laravel::Result<Flow> {
        Ok(Flow::Continue)
    }
}

impl<T: IntoFlow, E: Into<laravel::Error>> IntoFlow for Result<T, E> {
    fn into_flow(self) -> laravel::Result<Flow> {
        self.map_err(Into::into)?.into_flow()
    }
}
