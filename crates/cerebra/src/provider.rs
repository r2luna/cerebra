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
///
/// - `config` reads [`CerebraConfig`](crate::CerebraConfig) from the environment (`config.discover`). The
///   application's `with_config` runs later and may change it with `section_mut`.
/// - `register` discovers the crate's services and commands (`app.discover`) and its log
///   listeners (`app.events().discover`), and renders `cerebra::Error::InvalidPayload` as a
///   `422` (ADR 0006).
pub struct CerebraServiceProvider;

impl ServiceProvider for CerebraServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        // `app.discover` includes listeners; discovering them by name states it, and a crate is
        // discovered once.
        app.events().discover(env!("CARGO_CRATE_NAME"));
        app.errors().render(crate::error::render);
    }
}
