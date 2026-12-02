//! Regressions from the independent Phase 1 review (`.reference/codex/review-phase1.md`).
//! Each section names the finding it pins; ADR 0003 records the resolution.

#![allow(
    clippy::missing_errors_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]

mod common;

use std::future::{pending, poll_fn};
use std::task::Poll;

use cerebra::events::{ActionError, WorkflowError, WorkflowProcessed, WorkflowProcessing};
use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, current_run};
use laravel::db::AfterCommitError;
use laravel::event::{self, Event};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

// ------------------------------------------------------------------ fixtures

#[derive(Debug, Default)]
pub struct Entry {
    pub id: i64,
}

impl cerebra::Payload for Entry {}

#[cerebra::action]
pub async fn insert_entry(payload: &mut Entry) -> laravel::Result<()> {
    let id = payload.id;
    laravel::db::query!("INSERT INTO entries (id) VALUES ({id})")
        .insert()
        .await?;
    Ok(())
}

#[cerebra::action]
pub async fn schedule_failing_follow_up(_payload: &mut Entry) -> laravel::Result<()> {
    laravel::db::after_commit(|| async { Err(laravel::abort_with(500, "callback failed")) }).await
}

#[cerebra::action]
pub async fn reject_token(_payload: &mut Entry) -> laravel::Result<()> {
    Err(laravel::abort_with(422, "Invalid token: phase1-secret-marker"))
}

#[cerebra::workflow]
pub struct Insert;

impl Workflow for Insert {
    type Payload = Entry;

    fn steps() -> Steps<Entry> {
        steps![insert_entry]
    }
}

#[cerebra::workflow]
pub struct InsertThenFail;

impl Workflow for InsertThenFail {
    type Payload = Entry;

    fn steps() -> Steps<Entry> {
        steps![insert_entry, reject_token]
    }
}

#[cerebra::workflow]
pub struct InsertWithFollowUp;

impl Workflow for InsertWithFollowUp {
    type Payload = Entry;

    fn steps() -> Steps<Entry> {
        steps![insert_entry, schedule_failing_follow_up]
    }
}

/// Since Phase 2 a credential is declared sensitive in the payload, and error messages are
/// redacted by value (ADR 0002).
#[derive(Debug, serde::Serialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Credentials {
    pub token: cerebra::SensitiveString,
}

#[cerebra::action]
pub async fn reject_credentials(payload: &mut Credentials) -> laravel::Result<()> {
    Err(laravel::abort_with(
        422,
        format!("Invalid token: {}", payload.token.expose()),
    ))
}

#[cerebra::workflow]
pub struct Reject;

impl Workflow for Reject {
    type Payload = Credentials;

    fn steps() -> Steps<Credentials> {
        steps![reject_credentials]
    }
}

#[cerebra::workflow]
pub struct Wait;

impl Workflow for Wait {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

#[cerebra::workflow]
pub struct Other;

impl Workflow for Other {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

/// A test application on a fresh SQLite **file**, without `refresh_database`: the workflow's
/// transaction is a real root transaction, so commits and rollbacks are real. (Under
/// `refresh_database` it would be a savepoint inside the test's uncommitted transaction.)
fn on_a_real_database() -> ApplicationBuilder {
    // A counter, not the clock: tests run in parallel threads and two of them can read the same
    // timestamp, which would make them share one database file.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let file = std::env::temp_dir().join(format!(
        "cerebra-{}-{}.sqlite",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    // A leftover file from an earlier process with the same pid would not start empty.
    let _ = std::fs::remove_file(&file);
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DB_CONNECTION", "sqlite".to_owned()),
            ("DATABASE_URL", format!("sqlite://{}?mode=rwc", file.display())),
        ])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
}

fn real_database() -> Application {
    on_a_real_database().create()
}

async fn entries() -> laravel::Result<usize> {
    laravel::db::query!("CREATE TABLE IF NOT EXISTS entries (id INTEGER PRIMARY KEY)")
        .statement()
        .await?;
    Ok(laravel::db::query!("SELECT id FROM entries").select().await?.len())
}

// ------------------------------------------------------------------ Major 1: run context

fn with_a_suspending_listener() -> Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(async |event: Event<WorkflowProcessing>| {
                if event.workflow == Wait::NAME {
                    pending::<()>().await;
                }
            });
        })
        .create()
}

/// Poll `Wait::run` once, so it is suspended inside its run, and return it.
async fn suspended_wait() -> std::pin::Pin<Box<impl Future<Output = laravel::Result<()>>>> {
    let mut run = Box::pin(Wait::run(()));
    poll_fn(|cx| {
        assert!(run.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    run
}

#[laravel::test(app = with_a_suspending_listener)]
async fn dropping_a_suspended_run_leaves_no_current_run(_app: Application) {
    let run = suspended_wait().await;
    assert_eq!(current_run(), None, "not visible outside its future");
    drop(run);
    assert_eq!(current_run(), None);
}

#[laravel::test(app = with_a_suspending_listener)]
async fn a_sibling_run_has_no_parent(_app: Application) -> laravel::Result<()> {
    let _suspended = suspended_wait().await;
    let events = event::fake();
    Other::run(()).await?;
    events.assert_dispatched_where::<WorkflowProcessing>(|event| {
        event.workflow == Other::NAME && event.parent_run_id.is_none()
    });
    Ok(())
}

// ------------------------------------------------------------------ Minor: current_run outside

#[test]
fn current_run_is_none_outside_the_application() {
    assert_eq!(current_run(), None);
}

// ------------------------------------------------------------------ Major 2: real commits

#[laravel::test(app = real_database)]
async fn a_successful_root_run_really_commits(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    Insert::run(Entry { id: 1 }).await?;
    assert_eq!(entries().await?, 1);
    Ok(())
}

#[laravel::test(app = real_database)]
async fn a_failing_root_run_really_rolls_back(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    let events = event::fake();
    assert!(InsertThenFail::run(Entry { id: 1 }).await.is_err());
    assert_eq!(entries().await?, 0);
    events.assert_dispatched_where::<WorkflowError>(|event| !event.committed && event.status == 422);
    events.assert_not_dispatched::<WorkflowProcessed>();
    Ok(())
}

#[laravel::test(app = real_database)]
async fn an_after_commit_failure_is_reported_as_committed(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    let events = event::fake();
    let error = InsertWithFollowUp::run(Entry { id: 1 })
        .await
        .expect_err("the after-commit callback fails");
    assert!(
        error.is::<AfterCommitError>(),
        "the typed error reaches the caller: {error}"
    );
    assert_eq!(entries().await?, 1, "the data stayed committed");
    events.assert_dispatched_times::<WorkflowProcessed>(1);
    events.assert_dispatched_where::<WorkflowError>(|event| event.committed);
    events.assert_not_dispatched_where::<WorkflowError>(|event| !event.committed);
    Ok(())
}

fn real_database_with_failing_processed_listener() -> Application {
    on_a_real_database()
        .with_events(|events, _| {
            events.listen(async |_: Event<WorkflowProcessed>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "processed listener failed"))
            });
        })
        .create()
}

/// Both follow-ups fail: the caller gets the typed `AfterCommitError`; the listener's error is
/// reported.
#[laravel::test(app = real_database_with_failing_processed_listener)]
async fn an_after_commit_failure_wins_over_a_failing_processed_listener(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    let events = event::fake().only::<WorkflowError>();
    let error = InsertWithFollowUp::run(Entry { id: 1 }).await.expect_err("both fail");
    assert!(error.is::<AfterCommitError>(), "{error}");
    events.assert_dispatched_where::<WorkflowError>(|event| event.committed);
    Ok(())
}

// ------------------------------------------------------------------ Minor: listener failures

#[laravel::test(app = real_database_with_failing_processed_listener)]
async fn a_failing_processed_listener_emits_a_committed_workflow_error(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    let events = event::fake().only::<WorkflowError>();
    let error = Insert::run(Entry { id: 1 }).await.expect_err("the listener fails");
    assert!(error.to_string().contains("processed listener failed"), "{error}");
    assert_eq!(entries().await?, 1, "the steps' data is committed");
    events.assert_dispatched_where::<WorkflowError>(|event| event.committed && event.workflow == Insert::NAME);
    Ok(())
}

fn with_failing_action_and_start_listeners() -> Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(
                async |_: Event<cerebra::events::ActionProcessed>| -> laravel::Result<()> {
                    Err(laravel::abort_with(500, "action listener failed"))
                },
            );
            events.listen(async |event: Event<WorkflowProcessing>| -> laravel::Result<()> {
                if event.workflow == Other::NAME {
                    return Err(laravel::abort_with(500, "processing listener failed"));
                }
                Ok(())
            });
        })
        .create()
}

#[laravel::test(app = with_failing_action_and_start_listeners)]
async fn a_failing_action_listener_emits_action_error_and_rolls_back(_app: Application) -> laravel::Result<()> {
    assert_eq!(entries().await?, 0);
    let events = event::fake().only::<WorkflowError>().only::<ActionError>();
    let error = Insert::run(Entry { id: 1 }).await.expect_err("the listener fails");
    assert!(error.to_string().contains("action listener failed"), "{error}");
    assert_eq!(entries().await?, 0, "rolled back");
    events.assert_dispatched_where::<ActionError>(|event| event.action == insert_entry::NAME);
    events.assert_dispatched_where::<WorkflowError>(|event| !event.committed);
    Ok(())
}

#[laravel::test(app = with_failing_action_and_start_listeners)]
async fn a_failing_processing_listener_emits_workflow_error(_app: Application) {
    let events = event::fake().only::<WorkflowError>();
    let error = Other::run(()).await.expect_err("the listener fails");
    assert!(error.to_string().contains("processing listener failed"), "{error}");
    events.assert_dispatched_where::<WorkflowError>(|event| !event.committed && event.workflow == Other::NAME);
}

// ------------------------------------------------------------------ Major 3: no raw secrets (redacted by value since Phase 2)

#[laravel::test(app = common::create)]
async fn error_events_never_carry_a_sensitive_value(_app: Application) {
    let events = event::fake();
    let credentials = Credentials {
        token: "phase1-secret-marker".into(),
    };
    let error = Reject::run(credentials).await.expect_err("the token is rejected");
    assert!(
        error.to_string().contains("phase1-secret-marker"),
        "the caller keeps the original error: {error}"
    );
    let action = events.dispatched::<ActionError>();
    let workflow = events.dispatched::<WorkflowError>();
    assert_eq!((action.len(), workflow.len()), (1, 1));
    assert!(!format!("{:?}", *action[0]).contains("phase1-secret-marker"));
    assert!(!format!("{:?}", *workflow[0]).contains("phase1-secret-marker"));
    assert_eq!((action[0].status, workflow[0].status), (422, 422));
    assert_eq!(action[0].message, "Invalid token: [redacted]");
    assert_eq!(workflow[0].message, "Invalid token: [redacted]");
}

// ------------------------------------------------------------------ Minor: relative paths

pub struct Order {
    pub processed: bool,
}

impl cerebra::Payload for Order {}

fn enabled(order: &Order) -> bool {
    !order.processed
}

mod actions {
    /// `run_if`, the payload and a parameter type are all written relative to this module.
    #[cerebra::action(run_if = super::enabled)]
    pub(super) async fn process(payload: &mut super::Order, _clock: laravel::container::Inject<super::Clock>) {
        payload.processed = true;
    }
}

pub struct Clock;

fn with_clock() -> Application {
    common::configure()
        .with_services(|app| {
            app.instance(Clock);
        })
        .create()
}

#[laravel::test(app = with_clock)]
async fn relative_paths_resolve_where_the_action_is_declared(_app: Application) -> laravel::Result<()> {
    assert!(actions::process::step().is_conditional());
    let mut order = Order { processed: false };
    actions::process::run(&mut order).await?;
    assert!(order.processed);
    Ok(())
}
