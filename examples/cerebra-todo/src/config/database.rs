use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    let events_url = env
        .get::<String>("EVENTS_DATABASE_URL")
        .unwrap_or_else(|| "sqlite://database/events.sqlite?mode=rwc".into());
    database.add_connection("events", ConnectionConfig::new(events_url));
    database.apply_env(env);
    database
}
