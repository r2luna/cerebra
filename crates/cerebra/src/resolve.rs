use std::future::Future;

use laravel::container::Inject;

/// A parameter an action receives after its payload, resolved from the application.
#[diagnostic::on_unimplemented(
    message = "an action can't take `{Self}` as a parameter",
    label = "not a resolvable parameter",
    note = "an action takes its payload first, then `Inject<T>` services",
    note = "read a config section inside the action with `laravel::config().section::<T>()`"
)]
pub trait Resolve: Sized + Send {
    /// Resolve the parameter for one call of the action.
    ///
    /// # Errors
    ///
    /// Fails when the service isn't registered or its factory fails.
    fn resolve() -> impl Future<Output = laravel::Result<Self>> + Send;
}

/// Services, through [`laravel::resolve`] ("works anywhere your application runs").
impl<T: ?Sized + Send + Sync + 'static> Resolve for Inject<T> {
    fn resolve() -> impl Future<Output = laravel::Result<Self>> + Send {
        laravel::resolve::<T>()
    }
}
