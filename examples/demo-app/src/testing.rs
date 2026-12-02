//! The application the tests run: in-memory SQLite, the `sync` queue and the memory procedure
//! store, so no service is needed.

use laravel::Application;

/// `#[laravel::test]`'s application.
#[must_use]
pub fn create() -> Application {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("QUEUE_CONNECTION", "sync"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
        .create()
}
