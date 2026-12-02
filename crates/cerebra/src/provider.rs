use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

/// Registers Cerebra with a Laravel Rust application.
///
/// ```ignore
/// Application::configure()
///     .with_providers(|providers| {
///         providers.add(cerebra::CerebraServiceProvider);
///     })
/// ```
pub struct CerebraServiceProvider;

impl ServiceProvider for CerebraServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }
}
