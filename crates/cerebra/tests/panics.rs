//! Panics are errors, redacted like any other (audit M1, ADR 0012 D7): a panic in a queued
//! action, a dispatched procedure, a `failed` hook or a sync step never reaches Laravel's
//! worker, `failed_jobs` or an event with a secret in it, and it is announced as `ActionError`.
//! The audit's reproductions (`.reference/security-audit/scratch/tests/panics.rs`), inverted.

#![allow(
    clippy::unused_async,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    reason = "fixtures stand in for user code"
)]

#[path = "common/database.rs"]
mod database;

use cerebra::events::{ActionError, ProcedureError};
use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, SensitiveString};
use laravel::event;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};

const SECRET: &str = "synthetic-panic-token";

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Order {
    pub email: String,
    pub token: SensitiveString,
}

fn order() -> Order {
    Order {
        email: "john@example.com".into(),
        token: SECRET.into(),
    }
}

/// A realistic bug: an `expect` whose message quotes the value it couldn't parse.
fn parse(token: &str) -> u64 {
    token.parse().unwrap_or_else(|_| panic!("token {token} isn't numeric"))
}

#[cerebra::action(queued, tries = 1)]
pub async fn charge(order: &Order) -> laravel::Result<()> {
    parse(order.token.expose());
    Ok(())
}

/// The same with an `Err`: the control case.
#[cerebra::action(queued, tries = 1)]
pub async fn charge_err(order: &Order) -> laravel::Result<()> {
    let token = order.token.expose();
    Err(laravel::Error::msg(format!("token {token} isn't numeric")))
}

#[cerebra::action]
pub async fn charge_now(order: &mut Order) -> laravel::Result<()> {
    parse(order.token.expose());
    Ok(())
}

/// A queued action whose `failed` hook panics too.
#[cerebra::action(queued, tries = 1, failed = refund)]
pub async fn capture(order: &Order) -> laravel::Result<()> {
    Err(laravel::Error::msg(format!(
        "capture of {} failed",
        order.token.expose()
    )))
}

pub async fn refund(order: &Order, _failure: &cerebra::JobFailure) {
    parse(order.token.expose());
}

#[cerebra::procedure(queued)]
pub struct Billing;

impl Procedure for Billing {
    type Payload = Order;
    fn steps() -> Steps<Order> {
        steps![charge_now]
    }
}

#[cerebra::procedure]
pub struct Queues;

impl Procedure for Queues {
    type Payload = Order;
    fn steps() -> Steps<Order> {
        steps![charge, charge_err]
    }
}

#[cerebra::procedure]
pub struct Now;

impl Procedure for Now {
    type Payload = Order;
    fn steps() -> Steps<Order> {
        steps![charge_now]
    }
}

fn storage_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/storage")
}

/// A real SQLite file and the `database` queue, for a real worker.
fn real() -> Application {
    let builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("QUEUE_CONNECTION", "database")
        .with_migrations(storage_migrations())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        });
    database::on_a_file(builder, "panics").create()
}

fn memory() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .create()
}

async fn failed_errors() -> laravel::Result<Vec<String>> {
    laravel::db::query!("SELECT error FROM failed_jobs ORDER BY id")
        .select_as::<String>()
        .await
}

fn assert_hidden(text: &str) {
    assert!(!text.contains(SECRET), "a secret leaked: {text}");
}

#[laravel::test(app = real)]
async fn a_panicking_queued_action_is_redacted_and_announced(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let events = event::fake().only::<ActionError>();
    Queues::run(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let errors = failed_errors().await?;
    assert_eq!(errors.len(), 2, "{errors:?}");
    for error in &errors {
        assert_hidden(error);
    }
    assert!(
        errors
            .iter()
            .any(|error| error.contains("token [redacted] isn't numeric")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|error| error.contains("panicked: token [redacted]")),
        "{errors:?}"
    );
    // Both failures are announced, redacted.
    let announced = events.dispatched::<ActionError>();
    assert_eq!(announced.len(), 2);
    for event in announced {
        assert_hidden(&event.message);
    }
    Ok(())
}

#[laravel::test(app = real)]
async fn a_panicking_dispatched_procedure_is_redacted(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let events = event::fake().only::<ActionError>().only::<ProcedureError>();
    Billing::dispatch(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let errors = failed_errors().await?;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_hidden(&errors[0]);
    assert!(errors[0].contains("panicked"), "{errors:?}");
    assert_eq!(events.dispatched::<ActionError>().len(), 1);
    for event in events.dispatched::<ProcedureError>() {
        assert_hidden(&event.message);
    }
    Ok(())
}

#[laravel::test(app = real)]
async fn a_panicking_failed_hook_is_redacted(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    capture::dispatch(order()).await?.expect("queued");
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let errors = failed_errors().await?;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_hidden(&errors[0]);
    Ok(())
}

/// A sync run: the panic is the step's error, so the transaction rolls back, `ActionError` and
/// `ProcedureError` are announced redacted, and the caller gets an error instead of a panic.
#[laravel::test(app = memory)]
async fn a_panicking_sync_step_is_an_error(_app: Application) {
    let events = event::fake().only::<ActionError>().only::<ProcedureError>();
    let error = Now::run(order()).await.expect_err("the step panicked");
    assert_eq!(error.status().as_u16(), 500);
    assert!(error.to_string().contains("panicked"), "{error}");
    let actions = events.dispatched::<ActionError>();
    assert_eq!(actions.len(), 1);
    assert_hidden(&actions[0].message);
    let procedures = events.dispatched::<ProcedureError>();
    assert_eq!(procedures.len(), 1);
    assert_hidden(&procedures[0].message);
    assert!(!procedures[0].committed);
}

#[cerebra::procedure(durable, name = "panics.durable")]
pub struct Durably;

impl Procedure for Durably {
    type Payload = Order;
    fn steps() -> Steps<Order> {
        steps![charge_now_safely]
    }
}

#[cerebra::action(tries = 1)]
pub async fn charge_now_safely(_order: &mut Order) {}

/// A listener of the step's own events panics: outside the action's call, but inside the
/// durable step, whose catch makes it the step's failure, redacted.
fn with_a_panicking_listener() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_events(|events, _| {
            events.listen(async |event: event::Event<cerebra::events::ActionProcessed>| {
                assert!(event.action != charge_now_safely::NAME, "listener down after {SECRET}");
            });
        })
        .create()
}

#[laravel::test(app = with_a_panicking_listener)]
async fn a_panicking_listener_fails_the_durable_step(app: Application) {
    let run = app
        .workflow(DurablyWorkflow {
            payload: cerebra::Stored(order()),
        })
        .await;
    run.assert_failed();
    let error = run.info().expect("the run").error().unwrap_or_default().to_owned();
    assert!(error.contains("the step panicked"), "{error}");
    assert_hidden(&error);
}
