//! Package test harness, per /rust/docs/packages#testing-packages.

use cerebra::CerebraServiceProvider;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
}

fn create() -> Application {
    configure().create()
}

#[laravel::test]
async fn the_application_boots_with_the_provider() {
    create().boot().await.expect("the application boots");
}
