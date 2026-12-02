//! The application's configuration, as `src/app.rs` holds it in a new Laravel application.

use cerebra::CerebraServiceProvider;
use laravel::foundation::ApplicationBuilder;

/// The application: its migrations, and Cerebra's provider.
pub fn configure() -> ApplicationBuilder {
    laravel::Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
}
