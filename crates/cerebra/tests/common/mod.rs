//! The package test application, per /rust/docs/packages#testing-packages, on in-memory
//! SQLite so no database server is needed (ADR 0001).

#![allow(dead_code)]

pub mod arbitrary;
pub mod database;
pub mod directory;

use cerebra::CerebraServiceProvider;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_migrations(laravel::db::migrations!("tests/fixtures/migrations"))
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

/// How many rows the `users` table holds.
pub async fn users() -> laravel::Result<usize> {
    Ok(laravel::db::query!("SELECT id FROM users").select().await?.len())
}
