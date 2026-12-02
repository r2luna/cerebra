//! Queued actions and dispatched workflows (ADR 0004), ported from PHP Brain's queue and
//! `#[OnQueue]` cases in `WorkflowTest.php`, `ActionTest.php`, `TaskTest.php` and
//! `ProcessTest.php`. Chains (`$chain`) are Phase 4.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::unused_async,
    clippy::trivially_copy_pass_by_ref,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

use cerebra::events::{ActionError, ActionProcessed, ActionProcessing, ActionQueued, ActionSkipped, WorkflowError};
use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, Error, SensitiveString, StepKind};
use laravel::container::Inject;
use laravel::event;
use laravel::foundation::ApplicationBuilder;
use laravel::queue::{self, Job as _};
use laravel::testing::prelude::*;
use laravel::validation::Validate;
use serde::{Deserialize, Serialize};

const SECRET: &str = "synthetic-queue-token";

// ------------------------------------------------------------------ fixtures

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Order {
    #[validate(required, email)]
    pub email: String,
    pub token: SensitiveString,
    #[serde(default)]
    pub priority: bool,
}

fn order() -> Order {
    Order {
        email: "john@example.com".into(),
        token: SECRET.into(),
        priority: false,
    }
}

async fn deliver(action: &str, order: &Order) -> laravel::Result<()> {
    let email = &order.email;
    laravel::db::query!("INSERT INTO deliveries (action, email) VALUES ({action}, {email})")
        .insert()
        .await?;
    Ok(())
}

async fn deliveries() -> laravel::Result<Vec<String>> {
    let rows = laravel::db::query!("SELECT action FROM deliveries ORDER BY id")
        .select()
        .await?;
    rows.iter().map(|row| row.try_get::<String>("action")).collect()
}

async fn count(table: &str) -> laravel::Result<usize> {
    let rows = match table {
        "jobs" => laravel::db::query!("SELECT id FROM jobs").select().await?,
        _ => laravel::db::query!("SELECT id FROM failed_jobs").select().await?,
    };
    Ok(rows.len())
}

#[cerebra::action(queued)]
pub async fn notify(order: &Order) -> laravel::Result<()> {
    deliver("notify", order).await
}

#[cerebra::action(queued, queue = "mail", delay = 10.minutes(), tries = 3, backoff = [1.seconds()])]
pub async fn send_receipt(order: &Order) -> laravel::Result<()> {
    deliver("receipt", order).await
}

fn is_priority(order: &Order) -> bool {
    order.priority
}

#[cerebra::action(queued, run_if = is_priority)]
pub async fn notify_priority(order: &Order) -> laravel::Result<()> {
    deliver("priority", order).await
}

#[cerebra::action(queued, name = "cerebra.tests.fail_loudly", tries = 1)]
pub async fn fail_loudly(order: &Order) -> laravel::Result<()> {
    Err(laravel::abort_with(
        500,
        format!("token {} was rejected", order.token.expose()),
    ))
}

/// Fails on its first attempt and succeeds on the second.
#[cerebra::action(queued, tries = 2, backoff = [0.seconds()])]
pub async fn flaky(order: &Order) -> laravel::Result<()> {
    laravel::db::query!("INSERT INTO attempts (action) VALUES ('flaky')")
        .insert()
        .await?;
    let attempts = laravel::db::query!("SELECT id FROM attempts").select().await?.len();
    if attempts == 1 {
        return Err(laravel::abort_with(503, "not yet"));
    }
    deliver("flaky", order).await
}

pub struct Mailer(pub &'static str);

#[cerebra::action(queued)]
pub async fn mail_with(order: &Order, mailer: Inject<Mailer>) -> laravel::Result<()> {
    deliver(mailer.0, order).await
}

#[cerebra::action]
pub async fn record(order: &mut Order) -> laravel::Result<()> {
    deliver("sync", order).await
}

#[cerebra::action]
pub async fn explode(_order: &mut Order) -> laravel::Result<()> {
    Err(laravel::abort_with(500, "boom"))
}

#[cerebra::workflow]
pub struct Notify;

impl Workflow for Notify {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::workflow(queue = "strava")]
pub struct OnQueue;

impl Workflow for OnQueue {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::workflow(queue = "workflow-queue")]
pub struct Override;

impl Workflow for Override {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![send_receipt]
    }
}

#[cerebra::workflow(queue = "strava")]
pub struct OnQueueSync;

impl Workflow for OnQueueSync {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record]
    }
}

#[cerebra::workflow]
pub struct Inner;

impl Workflow for Inner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::workflow(queue = "outer")]
pub struct Outer;

impl Workflow for Outer {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![Inner]
    }
}

#[cerebra::workflow]
pub struct Conditional;

impl Workflow for Conditional {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify_priority]
    }
}

#[cerebra::workflow]
pub struct Rollback;

impl Workflow for Rollback {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record, notify, explode]
    }
}

#[cerebra::workflow]
pub struct Failing;

impl Workflow for Failing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![fail_loudly]
    }
}

#[cerebra::workflow]
pub struct Flaky;

impl Workflow for Flaky {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![flaky]
    }
}

#[cerebra::workflow]
pub struct MailIt;

impl Workflow for MailIt {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mail_with]
    }
}

#[cerebra::workflow(queued, queue = "workflows", name = "cerebra.tests.place")]
pub struct Place;

impl Workflow for Place {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record, notify]
    }
}

#[cerebra::workflow(queued)]
pub struct Explodes;

impl Workflow for Explodes {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![explode]
    }
}

// ------------------------------------------------------------------ fixtures for the review fixes

/// A queued action whose secret-bearing failure Laravel must only ever see redacted.
#[cerebra::action(queued, tries = 1)]
pub async fn leak(order: &Order) -> laravel::Result<()> {
    Err(laravel::abort_with(500, format!("leaked {}", order.token.expose())))
}

#[cerebra::workflow(queued)]
pub struct Leaky;

impl Workflow for Leaky {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![explode_with_secret]
    }
}

#[cerebra::action]
pub async fn explode_with_secret(order: &mut Order) -> laravel::Result<()> {
    Err(laravel::abort_with(500, format!("rejected {}", order.token.expose())))
}

/// A client whose factory fails with a message quoting the same credential.
pub struct Client;

#[cerebra::action(queued)]
pub async fn needs_client(order: &Order, _client: Inject<Client>) -> laravel::Result<()> {
    deliver("client", order).await
}

/// A payload whose validator can't run in the worker and quotes the token when it fails.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Revalidated {
    pub order: Order,
}

impl cerebra::Payload for Revalidated {
    fn validate(&self) -> impl Future<Output = Result<(), laravel::validation::ValidationError>> + Send {
        std::future::ready(if self.order.priority {
            Err(laravel::validation::ValidationError::Failed(laravel::abort_with(
                503,
                format!("validator rejected {}", self.order.token.expose()),
            )))
        } else {
            Ok(())
        })
    }

    fn __secrets(&self) -> cerebra::__private::Secrets {
        self.order.__secrets()
    }
}

#[cerebra::workflow(queued)]
pub struct Revalidate;

impl Workflow for Revalidate {
    type Payload = Revalidated;

    fn steps() -> Steps<Revalidated> {
        steps![]
    }
}

/// A payload whose own deserializer quotes a restored (decrypted) value when it rejects it.
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Strict {
    pub token: SensitiveString,
}

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            token: SensitiveString,
        }
        let raw = Raw::deserialize(deserializer)?;
        Err(serde::de::Error::custom(format!(
            "this release rejects token {}",
            raw.token.expose()
        )))
    }
}

#[cerebra::action(queued, tries = 1)]
pub async fn strict(_payload: &Strict) {}

/// The first queued job fails when it runs (inline, on the `sync` connection); the second must
/// still be pushed and run.
#[cerebra::workflow]
pub struct TwoQueued;

impl Workflow for TwoQueued {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![leak, notify]
    }
}

/// Inside the transaction, after a queued step, nothing may have reached the `jobs` table.
#[cerebra::action]
pub async fn nothing_sent_yet(_order: &mut Order) -> laravel::Result<()> {
    let jobs = laravel::db::query!("SELECT id FROM jobs").select().await?.len();
    if jobs == 0 {
        Ok(())
    } else {
        Err(laravel::abort_with(500, format!("{jobs} job(s) sent before commit")))
    }
}

#[cerebra::workflow]
pub struct QueueThenPeek;

impl Workflow for QueueThenPeek {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify, nothing_sent_yet]
    }
}

/// Fails its first attempt, released after a two-second backoff.
#[cerebra::action(queued, tries = 3, backoff = [2.seconds()])]
pub async fn backs_off(order: &Order) -> laravel::Result<()> {
    Err(laravel::abort_with(503, format!("busy for {}", order.token.expose())))
}

/// The jobs tables and the tables the fixtures write to; `migrations!` may only be expanded
/// once per crate.
fn queue_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/queue")
}

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_migrations(queue_migrations())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_services(|app| {
            app.instance(Mailer("smtp"));
            app.bind(async |_| -> laravel::Result<Client> {
                Err(laravel::abort_with(503, format!("client setup failed for {SECRET}")))
            });
        })
}

/// In-memory SQLite and the `sync` queue connection: queued work runs right after commit.
fn app() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .refresh_database()
        .create()
}

/// A real SQLite file (counter-named, leftovers removed) and the `database` queue: workflow
/// transactions are real root transactions, and `queue:work` runs a real worker.
fn real() -> Application {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let file = std::env::temp_dir().join(format!(
        "cerebra-queue-{}-{}.sqlite",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&file);
    base()
        .with_envs([
            ("DB_CONNECTION", "sqlite".to_owned()),
            ("DATABASE_URL", format!("sqlite://{}?mode=rwc", file.display())),
            ("QUEUE_CONNECTION", "database".to_owned()),
        ])
        .create()
}

// ------------------------------------------------------------------ dispatching (queue fake)

/// WorkflowTest / ProcessTest "queued actions are dispatched separately".
#[laravel::test(app = app)]
async fn queued_actions_are_dispatched_separately(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Notify::run(order()).await?;
    queue.assert_pushed_times::<notify::Job>(1);
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "default");
    assert_eq!(deliveries().await?, [] as [&str; 0], "not run in this process");
    Ok(())
}

/// "should dispatch queued actions to the workflow queue when #[OnQueue] is set on workflow"
/// (and the Process variant).
#[laravel::test(app = app)]
async fn the_workflow_queue_is_the_fallback(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    OnQueue::run(order()).await?;
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "strava");
    Ok(())
}

/// "should let action #[OnQueue] override workflow #[OnQueue]" (and the Task variant).
#[laravel::test(app = app)]
async fn an_action_queue_overrides_the_workflow_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Override::run(order()).await?;
    queue.assert_pushed_where::<send_receipt::Job>(|job| job.queue() == "mail");
    Ok(())
}

/// "should not affect non-queued actions when #[OnQueue] is set on workflow".
#[laravel::test(app = app)]
async fn the_workflow_queue_does_not_affect_sync_actions(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    OnQueueSync::run(order()).await?;
    queue.assert_nothing_pushed();
    assert_eq!(deliveries().await?, ["sync"]);
    Ok(())
}

/// Brain resolves the queue of the workflow running the action, so a nested workflow without
/// a queue uses the connection's default, not its parent's.
#[laravel::test(app = app)]
async fn a_nested_workflow_uses_its_own_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Outer::run(order()).await?;
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "default");
    Ok(())
}

/// "should delay the action if the runIn method is set" and "if runIn is not set delay should
/// be null" (Action and Task).
#[laravel::test(app = app)]
async fn delay_replaces_run_in(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Override::run(order()).await?;
    Notify::run(order()).await?;
    queue.assert_pushed_where::<send_receipt::Job>(|job| job.delay() == 10.minutes());
    queue.assert_pushed_where::<notify::Job>(|job| job.delay() == 0.seconds());
    Ok(())
}

/// "should set the queue when #[OnQueue] attribute is used" and "should not set queue when
/// #[OnQueue] attribute is not used" (Action and Task): an action dispatched on its own.
#[laravel::test(app = app)]
async fn a_standalone_dispatch_uses_the_action_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    assert!(send_receipt::dispatch(order()).await?.is_some());
    assert!(notify::dispatch(order()).await?.is_some());
    queue.assert_pushed_where::<send_receipt::Job>(|job| job.queue() == "mail" && job.run.is_none());
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "default");
    Ok(())
}

/// ActionTest "should be possible to have a conditional run inside a workflow" and "should be
/// able to conditionally run outside a workflow": `run_if` is checked before dispatch.
#[laravel::test(app = app)]
async fn run_if_is_checked_before_dispatch(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let events = event::fake();
    Conditional::run(order()).await?;
    assert_eq!(notify_priority::dispatch(order()).await?, None);
    queue.assert_nothing_pushed();
    events.assert_dispatched_times::<ActionSkipped>(2);
    events.assert_not_dispatched::<ActionQueued>();

    let priority = Order {
        priority: true,
        ..order()
    };
    assert!(notify_priority::dispatch(priority).await?.is_some());
    queue.assert_pushed_times::<notify_priority::Job>(1);
    Ok(())
}

/// Brain validates an action's rules when it is constructed, at dispatch: an invalid payload
/// never reaches the queue.
#[laravel::test(app = app)]
async fn an_invalid_payload_is_never_queued(_app: Application) {
    let queue = queue::fake();
    let invalid = Order {
        email: "nope".into(),
        ..order()
    };
    for error in [
        notify::dispatch(invalid.clone()).await.expect_err("invalid"),
        Place::dispatch(invalid).await.expect_err("invalid"),
    ] {
        assert_eq!(error.status().as_u16(), 422);
        assert!(error.downcast_ref::<Error>().is_some(), "{error}");
    }
    queue.assert_nothing_pushed();
}

/// The job carries the payload encrypted and the run that queued it; the fake round-trips it.
#[laravel::test(app = app)]
async fn the_job_carries_the_payload_and_the_run(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let events = event::fake();
    Notify::run(order()).await?;
    let queued = events.dispatched::<ActionQueued>();
    assert_eq!(queued.len(), 1);
    let run_id = queued[0].run_id.expect("queued inside a run");
    queue.assert_pushed_where::<notify::Job>(|job| {
        job.payload.token.expose() == SECRET
            && job
                .run
                .as_ref()
                .is_some_and(|run| run.run_id == run_id && run.workflow == Notify::NAME)
    });
    Ok(())
}

// ------------------------------------------------------------------ running (sync connection)

/// ActionTest / TaskTest "queued actions are finalized before going through next middleware":
/// `ActionQueued` fires at dispatch; `ActionProcessing` and `ActionProcessed` fire when the
/// job runs, as part of the run that queued it.
#[laravel::test(app = app)]
async fn queued_actions_emit_their_events_when_they_run(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    Notify::run(order()).await?;
    assert_eq!(deliveries().await?, ["notify"]);
    let queued = events.dispatched::<ActionQueued>();
    let processing = events.dispatched::<ActionProcessing>();
    let processed = events.dispatched::<ActionProcessed>();
    assert_eq!((queued.len(), processing.len(), processed.len()), (1, 1, 1));
    assert_eq!(queued[0].queue, None);
    assert_eq!(queued[0].payload["token"], cerebra::REDACTED);
    for event in [&processing[0].workflow, &processed[0].workflow] {
        assert_eq!(event.as_deref(), Some(Notify::NAME));
    }
    assert_eq!(processing[0].run_id, queued[0].run_id);
    assert_eq!(processing[0].action, notify::NAME);
    Ok(())
}

/// Queued actions take `Inject<T>` services, resolved by the worker.
#[laravel::test(app = app)]
async fn queued_actions_receive_services(_app: Application) -> laravel::Result<()> {
    MailIt::run(order()).await?;
    assert_eq!(deliveries().await?, ["smtp"]);
    Ok(())
}

/// A failing queued action: `ActionError` is redacted, and the error Laravel receives is too.
#[laravel::test(app = app)]
async fn a_failing_queued_action_hands_laravel_a_redacted_error(app: Application) {
    let events = event::fake();
    app.job(fail_loudly::Job {
        payload: cerebra::Stored(order()),
        run: None,
    })
    .await
    .assert_failed();
    let errors = events.dispatched::<ActionError>();
    assert_eq!(errors[0].message, "token [redacted] was rejected");
    assert_eq!(errors[0].workflow, None);
}

/// `Workflow::dispatch` sends the whole workflow as one job, on the workflow's queue.
#[laravel::test(app = app)]
async fn a_workflow_is_dispatched_as_one_job(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Place::dispatch(order()).await?;
    queue.assert_pushed_where::<PlaceJob>(|job| job.queue() == "workflows" && job.payload.token.expose() == SECRET);
    assert_eq!(PlaceJob::NAME, "cerebra.tests.place");
    assert_eq!(deliveries().await?, [] as [&str; 0]);
    Ok(())
}

/// Run by the `sync` connection: the dispatched workflow runs its steps, and its own queued
/// action goes to the queue.
#[laravel::test(app = app)]
async fn a_dispatched_workflow_runs_like_run(_app: Application) -> laravel::Result<()> {
    Place::dispatch(order()).await?;
    assert_eq!(deliveries().await?, ["sync", "notify"]);
    Ok(())
}

/// A dispatched workflow that fails hands Laravel a redacted error.
#[laravel::test(app = app)]
async fn a_failing_dispatched_workflow_is_redacted(app: Application) {
    let events = event::fake();
    app.job(ExplodesJob {
        payload: cerebra::Stored(order()),
    })
    .await
    .assert_failed();
    events
        .assert_dispatched_where::<WorkflowError>(|event| event.workflow == Explodes::NAME && event.message == "boom");
}

#[laravel::test]
fn queued_actions_and_workflows_are_registered() {
    let actions = cerebra::registry::actions();
    let find = |path: &str| actions.iter().find(|info| info.path == path).expect("registered");
    let receipt = find(send_receipt::NAME).queued.expect("queued");
    assert_eq!(receipt.queue, Some("mail"));
    assert_eq!(receipt.job, "queue::SendReceiptJob");
    assert_eq!(
        find(fail_loudly::NAME).queued.expect("queued").job,
        "cerebra.tests.fail_loudly"
    );
    assert!(find(record::NAME).queued.is_none());

    let workflows = cerebra::registry::workflows();
    let place = workflows
        .iter()
        .find(|info| info.path == Place::NAME)
        .expect("registered");
    assert_eq!(
        (place.queue, place.job),
        (Some("workflows"), Some("cerebra.tests.place"))
    );
    let notify = workflows
        .iter()
        .find(|info| info.path == Notify::NAME)
        .expect("registered");
    assert_eq!((notify.queue, notify.job), (None, None));
    assert_eq!((notify.steps)()[0].kind, StepKind::Queued);
}

// ------------------------------------------------------------------ real transactions and workers

async fn migrate(app: &Application) {
    app.command("migrate").await.assert_successful();
}

/// Inside the workflow's transaction a queued action goes out only when it commits: on a real
/// root transaction, a rollback leaves no job, and a commit leaves one.
#[laravel::test(app = real)]
async fn queued_actions_are_sent_only_after_commit(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    assert!(Rollback::run(order()).await.is_err());
    assert_eq!(count("jobs").await?, 0, "rolled back: nothing sent");
    assert_eq!(deliveries().await?, [] as [&str; 0]);

    Notify::run(order()).await?;
    assert_eq!(count("jobs").await?, 1, "committed: sent");
    Ok(())
}

/// End to end: a real `queue:work` runs the queued action from the `jobs` table.
#[laravel::test(app = real)]
async fn a_worker_runs_queued_actions(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    Notify::run(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["notify"]);
    assert_eq!(count("jobs").await?, 0);
    Ok(())
}

/// ActionTest "does not fail the job itself when a queued action throws so the worker honors
/// $tries and backoff": the first attempt fails, the worker retries, the second succeeds.
#[laravel::test(app = real)]
async fn a_failing_attempt_is_retried(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    Flaky::run(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["flaky"]);
    assert_eq!(count("failed_jobs").await?, 0);
    Ok(())
}

/// A job that fails for good leaves a `failed_jobs` row without any secret: the payload is
/// encrypted and the stored exception is the redacted message (ADR 0002 D7).
#[laravel::test(app = real)]
async fn a_failed_job_row_holds_no_secret(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    Failing::run(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let rows = laravel::db::query!("SELECT job_id, connection, queue, payload, error FROM failed_jobs")
        .select()
        .await?;
    assert_eq!(rows.len(), 1);
    for column in ["job_id", "connection", "queue", "payload", "error"] {
        let stored = rows[0].try_get::<String>(column)?;
        assert!(!stored.contains(SECRET), "{column}: {stored}");
    }
    let error = rows[0].try_get::<String>("error")?;
    assert!(error.contains("token [redacted] was rejected"), "{error}");
    let payload = rows[0].try_get::<String>("payload")?;
    assert!(payload.contains("$cerebra_sensitive"), "{payload}");
    Ok(())
}

/// End to end: `Workflow::dispatch`, then a worker runs the workflow, then the action it queued.
#[laravel::test(app = real)]
async fn a_worker_runs_a_dispatched_workflow(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    Place::dispatch(order()).await?;
    assert_eq!(count("jobs").await?, 1);
    app.command("queue:work --queue=workflows,default --stop-when-empty")
        .await
        .assert_successful();
    assert_eq!(deliveries().await?, ["sync", "notify"]);
    assert_eq!(count("jobs").await?, 0);
    Ok(())
}

// ------------------------------------------------------------------ review fixes (Phase 3)

/// Blocker: a rule that can't run in the worker (`ValidationError::Failed`) quoting the token
/// reaches Laravel redacted, status kept.
#[laravel::test(app = app)]
async fn a_worker_validation_failure_is_redacted(app: Application) {
    let result = app
        .job(RevalidateJob {
            payload: cerebra::Stored(Revalidated {
                order: Order {
                    priority: true,
                    ..order()
                },
            }),
        })
        .await;
    let error = result.error().expect("the validator can't run");
    assert_eq!(error.status().as_u16(), 503);
    assert_eq!(error.to_string(), "validator rejected [redacted]");
}

/// Blocker: a service that can't be built fails the action like its own error: redacted for
/// Laravel, and reported as `ActionError`.
#[laravel::test(app = app)]
async fn a_failing_service_is_redacted_and_reported(app: Application) {
    let events = event::fake();
    let result = app
        .job(needs_client::Job {
            payload: cerebra::Stored(order()),
            run: None,
        })
        .await;
    let error = result.error().expect("the client can't be built");
    assert!(
        error.to_string().contains("client setup failed for [redacted]"),
        "{error}"
    );
    assert!(!error.to_string().contains(SECRET), "{error}");
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == needs_client::NAME && event.message.contains("client setup failed for [redacted]")
    });
}

/// Blocker: a payload whose own deserializer quotes a restored value fails without it, in
/// Laravel's harness and in a real `failed_jobs` row.
#[laravel::test(app = real)]
async fn a_restore_error_never_quotes_the_payload(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    let result = app
        .job(strict::Job {
            payload: cerebra::Stored(Strict { token: SECRET.into() }),
            run: None,
        })
        .await;
    let error = result.error().expect("the payload is rejected on restore");
    assert!(!error.to_string().contains(SECRET), "{error}");
    assert!(error.to_string().contains("couldn't be restored"), "{error}");

    strict::dispatch(Strict { token: SECRET.into() }).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let rows = laravel::db::query!("SELECT payload, error FROM failed_jobs")
        .select()
        .await?;
    assert_eq!(rows.len(), 1);
    for column in ["payload", "error"] {
        let stored = rows[0].try_get::<String>(column)?;
        assert!(!stored.contains(SECRET), "{column}: {stored}");
    }
    Ok(())
}

/// Major: a queued action's `run()` runs it now, in this process (Brain's `dispatchSync`).
#[laravel::test(app = app)]
async fn run_executes_a_queued_action_inline(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let events = event::fake();
    notify::run(&mut order()).await?;
    queue.assert_nothing_pushed();
    assert_eq!(deliveries().await?, ["notify"]);
    events.assert_dispatched_times::<ActionProcessing>(1);
    events.assert_dispatched_times::<ActionProcessed>(1);
    events.assert_not_dispatched::<ActionQueued>();
    Ok(())
}

static ORDER: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

fn with_ordered_listeners() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_events(|events, _| {
            events.listen(async |_: laravel::event::Event<ActionQueued>| {
                ORDER.lock().unwrap().push("queued");
            });
            events.listen(async |_: laravel::event::Event<ActionProcessing>| {
                ORDER.lock().unwrap().push("processing");
            });
        })
        .refresh_database()
        .create()
}

/// Major: `ActionQueued` fires before the job can run. On the `sync` connection the job runs
/// as it is pushed, so pushing first used to emit `ActionProcessing` before `ActionQueued`.
#[laravel::test(app = with_ordered_listeners)]
async fn action_queued_precedes_the_run(_app: Application) -> laravel::Result<()> {
    ORDER.lock().unwrap().clear();
    notify::dispatch(order()).await?;
    assert_eq!(*ORDER.lock().unwrap(), ["queued", "processing"]);
    Ok(())
}

/// Major: one queued job failing after commit doesn't discard the others: every job is
/// attempted, and the run reports the failure as committed.
#[laravel::test(app = app)]
async fn one_failing_queued_job_does_not_discard_the_others(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let error = TwoQueued::run(order()).await.expect_err("the first job fails");
    assert!(error.is::<laravel::db::AfterCommitError>(), "{error}");
    assert!(!format!("{error:?}").contains(SECRET), "{error:?}");
    events.assert_dispatched_times::<ActionQueued>(2);
    events.assert_dispatched_where::<ActionProcessed>(|event| event.action == notify::NAME);
    assert_eq!(deliveries().await?, ["notify"]);
    events.assert_dispatched_where::<WorkflowError>(|event| event.committed);
    Ok(())
}

/// Minor: inside the transaction a queued action is held back: on a real root transaction the
/// `jobs` table is still empty when the next step runs; after commit the job is there.
#[laravel::test(app = real)]
async fn nothing_is_sent_before_commit(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    QueueThenPeek::run(order()).await?;
    assert_eq!(count("jobs").await?, 1);
    Ok(())
}

/// Minor: a dispatched workflow whose step quotes the token hands Laravel the error redacted.
#[laravel::test(app = app)]
async fn a_dispatched_workflow_hands_laravel_a_redacted_error(app: Application) {
    let result = app
        .job(LeakyJob {
            payload: cerebra::Stored(order()),
        })
        .await;
    let error = result.error().expect("the step fails");
    assert_eq!(error.to_string(), "rejected [redacted]");
}

/// Minor: a queued action's own error reaches Laravel redacted.
#[laravel::test(app = app)]
async fn a_queued_action_hands_laravel_a_redacted_error(app: Application) {
    let result = app
        .job(leak::Job {
            payload: cerebra::Stored(order()),
            run: None,
        })
        .await;
    let error = result.error().expect("the action fails");
    assert_eq!(error.to_string(), "leaked [redacted]");
}

/// Minor: `backoff` is honoured. With no backoff a worker retries at once until `tries`
/// runs out and the job lands in `failed_jobs`; with a 2-second backoff, after one failed
/// attempt the job is waiting in `jobs` and nothing has failed. Each attempt reports
/// `ActionError`. (Laravel's `app.job` runs a single attempt without retries, so a real
/// worker is needed.)
#[laravel::test(app = real)]
async fn a_failed_attempt_waits_for_its_backoff(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    let events = event::fake();
    backs_off::dispatch(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(count("jobs").await?, 1, "released for a later attempt");
    assert_eq!(count("failed_jobs").await?, 0, "not retried at once");
    events.assert_dispatched_times::<ActionError>(1);
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == backs_off::NAME && event.message == "busy for [redacted]"
    });
    Ok(())
}
