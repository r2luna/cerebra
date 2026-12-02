//! Queued actions and dispatched procedures (ADR 0004), ported from PHP Brain's queue and
//! `#[OnQueue]` cases in `ProcedureTest.php`, `ActionTest.php`, `TaskTest.php` and
//! `ProcessTest.php`. Chains (`$chain`) are Phase 4.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::unused_async,
    clippy::trivially_copy_pass_by_ref,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

#[path = "common/database.rs"]
mod database;

use cerebra::events::{ActionError, ActionProcessed, ActionProcessing, ActionQueued, ActionSkipped, ProcedureError};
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
    /// Tells dispatches with the same debounce ID apart.
    #[serde(default)]
    pub revision: u32,
}

fn order() -> Order {
    Order {
        email: "john@example.com".into(),
        token: SECRET.into(),
        priority: false,
        revision: 0,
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

#[cerebra::procedure]
pub struct Notify;

impl Procedure for Notify {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::procedure(queue = "strava")]
pub struct OnQueue;

impl Procedure for OnQueue {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::procedure(queue = "procedure-queue")]
pub struct Override;

impl Procedure for Override {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![send_receipt]
    }
}

#[cerebra::procedure(queue = "strava")]
pub struct OnQueueSync;

impl Procedure for OnQueueSync {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record]
    }
}

#[cerebra::procedure]
pub struct Inner;

impl Procedure for Inner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify]
    }
}

#[cerebra::procedure(queue = "outer")]
pub struct Outer;

impl Procedure for Outer {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![Inner]
    }
}

#[cerebra::procedure]
pub struct Conditional;

impl Procedure for Conditional {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify_priority]
    }
}

#[cerebra::procedure]
pub struct Rollback;

impl Procedure for Rollback {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record, notify, explode]
    }
}

#[cerebra::procedure]
pub struct Failing;

impl Procedure for Failing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![fail_loudly]
    }
}

#[cerebra::procedure]
pub struct Flaky;

impl Procedure for Flaky {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![flaky]
    }
}

#[cerebra::procedure]
pub struct MailIt;

impl Procedure for MailIt {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mail_with]
    }
}

#[cerebra::procedure(queued, queue = "procedures", name = "cerebra.tests.place")]
pub struct Place;

impl Procedure for Place {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![record, notify]
    }
}

#[cerebra::procedure(queued)]
pub struct Explodes;

impl Procedure for Explodes {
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

#[cerebra::procedure(queued)]
pub struct Leaky;

impl Procedure for Leaky {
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

#[cerebra::procedure(queued)]
pub struct Revalidate;

impl Procedure for Revalidate {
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
#[cerebra::procedure]
pub struct TwoQueued;

impl Procedure for TwoQueued {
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

#[cerebra::procedure]
pub struct QueueThenPeek;

impl Procedure for QueueThenPeek {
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

/// A real SQLite file (counter-named, deleted with the application) and the `database` queue: procedure
/// transactions are real root transactions, and `queue:work` runs a real worker.
fn real() -> Application {
    database::on_a_file(base().with_env("QUEUE_CONNECTION", "database"), "queue").create()
}

// ------------------------------------------------------------------ dispatching (queue fake)

/// ProcedureTest / ProcessTest "queued actions are dispatched separately".
#[laravel::test(app = app)]
async fn queued_actions_are_dispatched_separately(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Notify::run(order()).await?;
    queue.assert_pushed_times::<notify::Job>(1);
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "default");
    assert_eq!(deliveries().await?, [] as [&str; 0], "not run in this process");
    Ok(())
}

/// "should dispatch queued actions to the procedure queue when #[OnQueue] is set on procedure"
/// (and the Process variant).
#[laravel::test(app = app)]
async fn the_procedure_queue_is_the_fallback(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    OnQueue::run(order()).await?;
    queue.assert_pushed_where::<notify::Job>(|job| job.queue() == "strava");
    Ok(())
}

/// "should let action #[OnQueue] override procedure #[OnQueue]" (and the Task variant).
#[laravel::test(app = app)]
async fn an_action_queue_overrides_the_procedure_queue(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Override::run(order()).await?;
    queue.assert_pushed_where::<send_receipt::Job>(|job| job.queue() == "mail");
    Ok(())
}

/// "should not affect non-queued actions when #[OnQueue] is set on procedure".
#[laravel::test(app = app)]
async fn the_procedure_queue_does_not_affect_sync_actions(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    OnQueueSync::run(order()).await?;
    queue.assert_nothing_pushed();
    assert_eq!(deliveries().await?, ["sync"]);
    Ok(())
}

/// Brain resolves the queue of the procedure running the action, so a nested procedure without
/// a queue uses the connection's default, not its parent's.
#[laravel::test(app = app)]
async fn a_nested_procedure_uses_its_own_queue(_app: Application) -> laravel::Result<()> {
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

/// ActionTest "should be possible to have a conditional run inside a procedure" and "should be
/// able to conditionally run outside a procedure": `run_if` is checked before dispatch.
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
                .is_some_and(|run| run.run_id == run_id && run.procedure == Notify::NAME)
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
    for event in [&processing[0].procedure, &processed[0].procedure] {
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
    assert_eq!(errors[0].procedure, None);
}

/// `Procedure::dispatch` sends the whole procedure as one job, on the procedure's queue.
#[laravel::test(app = app)]
async fn a_procedure_is_dispatched_as_one_job(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Place::dispatch(order()).await?;
    queue.assert_pushed_where::<PlaceJob>(|job| job.queue() == "procedures" && job.payload.token.expose() == SECRET);
    assert_eq!(PlaceJob::NAME, "cerebra.tests.place");
    assert_eq!(deliveries().await?, [] as [&str; 0]);
    Ok(())
}

/// Run by the `sync` connection: the dispatched procedure runs its steps, and its own queued
/// action goes to the queue.
#[laravel::test(app = app)]
async fn a_dispatched_workflow_runs_like_run(_app: Application) -> laravel::Result<()> {
    Place::dispatch(order()).await?;
    assert_eq!(deliveries().await?, ["sync", "notify"]);
    Ok(())
}

/// A dispatched procedure that fails hands Laravel a redacted error.
#[laravel::test(app = app)]
async fn a_failing_dispatched_procedure_is_redacted(app: Application) {
    let events = event::fake();
    app.job(ExplodesJob {
        payload: cerebra::Stored(order()),
    })
    .await
    .assert_failed();
    events.assert_dispatched_where::<ProcedureError>(|event| {
        event.procedure == Explodes::NAME && event.message == "boom"
    });
}

#[laravel::test]
fn queued_actions_and_procedures_are_registered() {
    let actions = cerebra::registry::actions();
    let find = |path: &str| actions.iter().find(|info| info.path == path).expect("registered");
    let receipt = find(send_receipt::NAME).queued.expect("queued");
    assert_eq!(receipt.queue, Some("mail"));
    assert_eq!(receipt.connection, None);
    assert_eq!(receipt.job, "queue::send_receipt::Job");
    assert_eq!(find(archive::NAME).queued.expect("queued").connection, Some("database"));
    assert_eq!(
        find(fail_loudly::NAME).queued.expect("queued").job,
        "cerebra.tests.fail_loudly"
    );
    assert!(find(record::NAME).queued.is_none());

    let procedures = cerebra::registry::procedures();
    let place = procedures
        .iter()
        .find(|info| info.path == Place::NAME)
        .expect("registered");
    assert_eq!(
        (place.queue, place.job),
        (Some("procedures"), Some("cerebra.tests.place"))
    );
    let notify = procedures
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

/// Inside the procedure's transaction a queued action goes out only when it commits: on a real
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

/// End to end: `Procedure::dispatch`, then a worker runs the procedure, then the action it queued.
#[laravel::test(app = real)]
async fn a_worker_runs_a_dispatched_procedure(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    Place::dispatch(order()).await?;
    assert_eq!(count("jobs").await?, 1);
    app.command("queue:work --queue=procedures,default --stop-when-empty")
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
    events.assert_dispatched_where::<ProcedureError>(|event| event.committed);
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

/// Minor: a dispatched procedure whose step quotes the token hands Laravel the error redacted.
#[laravel::test(app = app)]
async fn a_dispatched_procedure_hands_laravel_a_redacted_error(app: Application) {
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

// ------------------------------------------------------------------ v2: job options, overrides, debouncing (ADR 0008)

/// The rest of Laravel's job options: `connection` (applied at each dispatch), `retry_for` and
/// `max_errors` (passed to `#[job]`).
#[cerebra::action(queued, connection = "database", retry_for = 1.hours(), max_errors = 2)]
pub async fn archive(order: &Order) -> laravel::Result<()> {
    deliver("archive", order).await
}

#[cerebra::procedure]
pub struct Archive;

impl Procedure for Archive {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![archive]
    }
}

fn email_of(order: &Order) -> String {
    order.email.clone()
}

/// Debounced per email: of the dispatches for one email within 10 seconds, only the latest runs.
#[cerebra::action(queued, debounce_for = 10.seconds(), max_wait = 1.minutes(), debounce_id = email_of)]
pub async fn reindex(order: &Order) -> laravel::Result<()> {
    deliver(&format!("reindex {} r{}", order.email, order.revision), order).await
}

/// Debounced with a fixed delay, which replaces the 10-second wait (ADR 0008 D1).
#[cerebra::action(queued, debounce_for = 10.seconds(), delay = 3.seconds(), debounce_id = email_of)]
pub async fn reindex_soon(order: &Order) -> laravel::Result<()> {
    deliver(&format!("soon r{}", order.revision), order).await
}

/// Debounced with Laravel's default ID: every dispatch shares one.
#[cerebra::action(queued, debounce_for = 10.seconds())]
pub async fn reindex_all(order: &Order) -> laravel::Result<()> {
    deliver(&format!("all r{}", order.revision), order).await
}

/// A debounce ID built from a secret, exposed: Cerebra stores only its keyed digest.
#[cerebra::action(queued, debounce_for = 10.seconds(), debounce_id = |order: &Order| order.token.expose().to_owned())]
pub async fn reindex_by_token(_order: &Order) {}

/// The review's case: a reversibly encoded secret, which substring redaction couldn't catch.
#[cerebra::action(queued, debounce_for = 10.seconds(), debounce_id = |order: &Order| order.token.expose().chars().rev().collect::<String>())]
pub async fn reindex_by_reversed_token(_order: &Order) {}

/// A debounce ID that shows the secret masked: every payload would share `[redacted]`.
#[cerebra::action(queued, debounce_for = 10.seconds(), debounce_id = |order: &Order| order.token.clone())]
pub async fn reindex_by_masked_token(_order: &Order) {}

/// An absolute delay on a queue-only action (ADR 0004 D3, Brain's `runIn()` with a date).
#[cerebra::action(queued, delay = in_an_hour())]
pub async fn notify_later(order: &Order) -> laravel::Result<()> {
    deliver("later", order).await
}

fn in_an_hour() -> laravel::time::Timestamp {
    laravel::now().timestamp() + std::time::Duration::from_secs(3600)
}

/// User types named like the jobs Cerebra generated before v2 (`<PascalName>Job`): the jobs now
/// live in the actions' companion modules, so these compile next to `notify` and
/// `send_receipt` (ADR 0008 D2).
pub struct NotifyJob;
pub struct SendReceiptJob {
    pub id: i64,
}

/// ADR 0008 D2: `<action>::Job` is the job, and a user type with the old generated name lives
/// next to it.
#[laravel::test(app = app)]
async fn a_user_type_can_take_the_old_job_name(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _ = (NotifyJob, SendReceiptJob { id: 1 }.id);
    notify::dispatch(order()).await?;
    queue.assert_pushed_times::<notify::Job>(1);
    assert_eq!(<notify::Job as queue::Job>::NAME, "queue::notify::Job");
    Ok(())
}

/// `retry_for` and `max_errors` reach Laravel's job options.
#[laravel::test]
fn retry_for_and_max_errors_are_job_options() {
    let options = <archive::Job as queue::Job>::options();
    assert_eq!(options.max_errors, Some(2));
    assert_eq!(options.retry_for, Some(1.hours().into()));
    assert_eq!(options.debounce_for, None);
    let plain = <notify::Job as queue::Job>::options();
    assert_eq!((plain.max_errors, plain.retry_for), (None, None));
}

/// `connection` applies to every dispatch: standalone and from a procedure; `ActionQueued` says
/// where the job went.
#[laravel::test(app = app)]
async fn the_action_connection_applies_to_every_dispatch(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let events = event::fake();
    archive::dispatch(order()).await?;
    Archive::run(order()).await?;
    notify::dispatch(order()).await?;
    queue.assert_pushed_times::<archive::Job>(2);
    queue.assert_pushed_where::<archive::Job>(|job| job.connection() == "database");
    queue.assert_not_pushed_where::<archive::Job>(|job| job.connection() != "database");
    queue.assert_pushed_where::<notify::Job>(|job| job.connection() == "sync");
    let queued = events.dispatched::<ActionQueued>();
    assert_eq!(queued.len(), 3);
    assert_eq!(queued[0].connection.as_deref(), Some("database"));
    assert_eq!(queued[1].connection.as_deref(), Some("database"));
    assert_eq!(queued[2].connection, None);
    Ok(())
}

/// `dispatch_with` overrides the connection, the queue and the delay of one dispatch, and
/// `ActionQueued` reports the overrides.
#[laravel::test(app = app)]
async fn dispatch_with_overrides_one_dispatch(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let events = event::fake();
    send_receipt::dispatch_with(order(), |options| {
        assert_eq!(options.queue(), Some("mail"), "the action's own queue first");
        assert_eq!(options.delay_until(), Some(10.minutes().into()));
        options.on_connection("database").on_queue("urgent").delay(1.minutes())
    })
    .await?
    .expect("queued");
    send_receipt::dispatch(order()).await?.expect("queued");
    queue.assert_pushed_times::<send_receipt::Job>(2);
    queue.assert_pushed_where::<send_receipt::Job>(|job| {
        job.connection() == "database" && job.queue() == "urgent" && job.delay() == 1.minutes()
    });
    queue.assert_pushed_where::<send_receipt::Job>(|job| {
        job.connection() == "sync" && job.queue() == "mail" && job.delay() == 10.minutes()
    });
    let queued = events.dispatched::<ActionQueued>();
    assert_eq!(
        (queued[0].connection.as_deref(), queued[0].queue.as_deref()),
        (Some("database"), Some("urgent"))
    );
    assert_eq!(
        (queued[1].connection.as_deref(), queued[1].queue.as_deref()),
        (None, Some("mail"))
    );
    Ok(())
}

/// The overrides run after validation and `run_if`: an invalid or skipped payload never reaches
/// them, and nothing is queued.
#[laravel::test(app = app)]
async fn dispatch_with_keeps_validation_and_run_if(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let invalid = Order {
        email: "nope".into(),
        ..order()
    };
    let error = notify::dispatch_with(invalid, |_| panic!("not reached"))
        .await
        .expect_err("invalid");
    assert_eq!(error.status().as_u16(), 422);
    assert_eq!(
        notify_priority::dispatch_with(order(), |_| panic!("not reached")).await?,
        None
    );
    queue.assert_nothing_pushed();
    Ok(())
}

/// A dispatch override can't leak a secret: the job still carries `Stored<P>`, and a failing
/// override connection is the queue's error, with no payload in it.
#[laravel::test(app = app)]
async fn dispatch_with_keeps_the_payload_encrypted(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    notify::dispatch_with(order(), |options| options.on_queue("urgent")).await?;
    let pushed = queue.pushed::<notify::Job>();
    let serialized = serde_json::to_string(&pushed[0].job().payload)?;
    assert!(!serialized.contains(SECRET), "{serialized}");
    assert!(serialized.contains("$cerebra_sensitive"), "{serialized}");

    let error = notify::dispatch_with(order(), |options| options.on_connection("nowhere"))
        .await
        .expect_err("unknown connection");
    assert!(!format!("{error:#}").contains(SECRET), "{error:#}");
    Ok(())
}

/// The real queue, but outside the `testing` environment, where Laravel sends every job to the
/// default connection: a `sync` override then really runs inline.
fn real_routes() -> Application {
    database::on_a_file(
        base()
            .with_env("QUEUE_CONNECTION", "database")
            .with_env("APP_ENV", "local"),
        "queue-routes",
    )
    .create()
}

/// A job's debounce ID, as Laravel reads it.
fn debounce_id_of<J: queue::Job>(job: &J) -> String {
    queue::Job::debounce_id(job)
}

/// `debounce_for`, `max_wait` and the payload's `debounce_id` reach Laravel: the job's options,
/// and an ID that is a keyed digest, the same for one email and distinct for another.
#[laravel::test(app = real)]
async fn a_debounced_action_takes_its_id_from_the_payload(_app: Application) -> laravel::Result<()> {
    let options = <reindex::Job as queue::Job>::options();
    assert_eq!(options.debounce_for, Some(10.seconds().into()));
    assert_eq!(options.max_wait, Some(1.minutes().into()));

    let queue = queue::fake();
    reindex::dispatch(order()).await?;
    reindex::dispatch(order()).await?;
    reindex::dispatch(Order {
        email: "jane@example.com".into(),
        ..order()
    })
    .await?;
    let pushed = queue.pushed::<reindex::Job>();
    let ids: Vec<String> = pushed.iter().map(|job| debounce_id_of(job.job())).collect();
    assert_eq!(ids[0], ids[1], "one email, one ID");
    assert_ne!(ids[0], ids[2], "distinct emails stay distinct");
    assert_eq!(ids[0].len(), 64);
    assert!(!ids[0].contains("john"), "{}", ids[0]);
    assert_eq!(pushed[0].delay(), 10.seconds(), "held for `debounce_for`");
    Ok(())
}

/// A debounce ID built from a secret, even encoded, is stored only as its keyed digest: the
/// job's ID and its stored data never hold or encode the secret, and two secrets stay distinct.
#[laravel::test(app = real)]
async fn a_debounce_id_never_holds_a_secret(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    reindex_by_token::dispatch(order()).await?;
    reindex_by_token::dispatch(Order {
        token: "another-synthetic-token".into(),
        ..order()
    })
    .await?;
    reindex_by_reversed_token::dispatch(order()).await?;
    let reversed: String = SECRET.chars().rev().collect();
    let by_token = queue.pushed::<reindex_by_token::Job>();
    let by_reversed = queue.pushed::<reindex_by_reversed_token::Job>();
    let ids = [
        debounce_id_of(by_token[0].job()),
        debounce_id_of(by_token[1].job()),
        debounce_id_of(by_reversed[0].job()),
    ];
    assert_ne!(ids[0], ids[1], "two secrets, two IDs");
    for (id, job) in ids.iter().zip([
        serde_json::to_string(&by_token[0].job().debounce)?,
        serde_json::to_string(&by_reversed[0].job().debounce)?,
        serde_json::to_string(&by_reversed[0].job().debounce)?,
    ]) {
        for leak in [SECRET, reversed.as_str()] {
            assert!(!id.contains(leak) && !job.contains(leak), "{id}");
        }
    }
    Ok(())
}

/// A debounce ID that shows the secret masked (`[redacted]`) would merge every payload's
/// dispatches: it is refused, before `ActionQueued` and before anything is queued.
#[laravel::test(app = real)]
async fn a_masked_debounce_id_is_refused(_app: Application) {
    let queue = queue::fake();
    let events = event::fake();
    let error = reindex_by_masked_token::dispatch(order()).await.expect_err("masked");
    assert!(
        format!("{error:#}").contains("shows a sensitive value masked"),
        "{error:#}"
    );
    queue.assert_nothing_pushed();
    events.assert_not_dispatched::<ActionQueued>();
}

/// End to end on a real worker: of three dispatches for one email, only the latest revision
/// runs; a different email is debounced on its own.
#[laravel::test(app = real)]
async fn a_worker_runs_only_the_latest_debounced_dispatch(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    for revision in 1..=3 {
        reindex::dispatch(Order { revision, ..order() }).await?;
    }
    reindex::dispatch(Order {
        email: "jane@example.com".into(),
        revision: 9,
        ..order()
    })
    .await?;
    assert_eq!(count("jobs").await?, 4);
    app.travel(11.seconds());
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(
        deliveries().await?,
        ["reindex john@example.com r3", "reindex jane@example.com r9"]
    );
    assert_eq!(count("jobs").await?, 0);
    Ok(())
}

/// Laravel's default debounce ID (no `debounce_id`) is shared by every dispatch, as in Laravel.
#[laravel::test(app = real)]
async fn the_default_debounce_id_is_shared(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    for revision in 1..=2 {
        reindex_all::dispatch(Order { revision, ..order() }).await?;
    }
    app.travel(11.seconds());
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["all r2"]);
    Ok(())
}

/// Review minor: `delay` with `debounce_for` is allowed. The delay replaces the wait (3 seconds,
/// not 10), and only the latest dispatch runs.
#[laravel::test(app = real)]
async fn a_delay_replaces_the_debounce_wait(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    for revision in 1..=3 {
        reindex_soon::dispatch(Order { revision, ..order() }).await?;
    }
    app.travel(4.seconds());
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["soon r3"]);
    assert_eq!(count("jobs").await?, 0);
    Ok(())
}

/// Review major: a dispatch routed to a `sync` connection runs inline and doesn't debounce, so it
/// must not claim the ID of a job waiting on the database queue, which the worker would then
/// discard. Both run.
#[laravel::test(app = real_routes)]
async fn an_inline_dispatch_leaves_waiting_jobs_alone(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    reindex::dispatch(Order { revision: 1, ..order() }).await?;
    reindex::dispatch_with(Order { revision: 2, ..order() }, |options| {
        options.on_connection("sync")
    })
    .await?;
    assert_eq!(deliveries().await?, ["reindex john@example.com r2"], "ran inline");
    app.travel(11.seconds());
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(
        deliveries().await?,
        ["reindex john@example.com r2", "reindex john@example.com r1"]
    );
    Ok(())
}

/// Review blocker: a connection or queue holding a payload secret is refused before
/// `ActionQueued`, its log line or Laravel's error could quote it; the error doesn't quote it.
#[laravel::test(app = app)]
async fn a_route_holding_a_secret_is_refused(_app: Application) {
    let queue = queue::fake();
    let events = event::fake();
    for error in [
        notify::dispatch_with(order(), |options| options.on_connection(SECRET))
            .await
            .expect_err("secret connection"),
        notify::dispatch_with(order(), |options| options.on_queue(format!("queue-{SECRET}")))
            .await
            .expect_err("secret queue"),
    ] {
        let text = format!("{error:#} {error:?}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(text.contains("was refused"), "{text}");
    }
    queue.assert_nothing_pushed();
    events.assert_not_dispatched::<ActionQueued>();
}

/// Review minor: an absolute delay on a queue-only action.
#[laravel::test(app = app)]
async fn an_absolute_delay_is_a_time(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    notify_later::dispatch(order()).await?;
    let pushed = queue.pushed::<notify_later::Job>();
    let delay = std::time::Duration::from(pushed[0].delay());
    assert!(
        (std::time::Duration::from_secs(3500)..=std::time::Duration::from_secs(3600)).contains(&delay),
        "{delay:?}"
    );
    Ok(())
}

/// An inline dispatch gets a debounce ID of its own, never the waiting jobs' one.
#[laravel::test(app = app)]
async fn an_inline_dispatch_gets_its_own_debounce_id(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    reindex::dispatch(order()).await?;
    reindex::dispatch(order()).await?;
    let pushed = queue.pushed::<reindex::Job>();
    let ids: Vec<String> = pushed.iter().map(|job| debounce_id_of(job.job())).collect();
    assert!(ids.iter().all(|id| id.starts_with("inline:")), "{ids:?}");
    assert_ne!(ids[0], ids[1]);
    Ok(())
}

// ------------------------------------------------------------------ v2 batch 3: typed job failures (ADR 0010)

/// Declines the card for good: `cerebra::fatal`, quoting the token.
#[cerebra::action(queued, tries = 3, failed = declined_hook)]
pub async fn charge_for_good(order: &Order) -> laravel::Result<()> {
    laravel::db::query!("INSERT INTO attempts (action) VALUES ('charge')")
        .insert()
        .await?;
    Err(cerebra::fatal(laravel::abort_with(
        402,
        format!("card {} declined", order.token.expose()),
    )))
}

/// The `failed` hook: it receives the payload and the typed, redacted failure.
pub async fn declined_hook(order: &Order, failure: &cerebra::JobFailure) -> laravel::Result<()> {
    let line = format!(
        "failed {} {} fatal={} {}",
        failure.status,
        failure.message,
        failure.fatal,
        failure.type_name.rsplit("::").next().unwrap_or_default()
    );
    deliver(&line, order).await
}

/// A hook that fails, quoting the token: Laravel reports its error, redacted.
#[cerebra::action(queued, tries = 1, failed = leaky_hook)]
pub async fn fails_then_leaks(_order: &Order) -> laravel::Result<()> {
    Err(laravel::abort_with(500, "boom"))
}

pub async fn leaky_hook(order: &Order, _failure: &cerebra::JobFailure) -> laravel::Result<()> {
    Err(laravel::abort_with(500, format!("hook saw {}", order.token.expose())))
}

/// ADR 0010 D5: the job hands Laravel a `cerebra::JobFailure` it can match on: the status, the
/// redacted message, the original type and whether it was fatal.
#[laravel::test(app = app)]
async fn a_failed_job_hands_laravel_a_typed_failure(app: Application) {
    let result = app
        .job(leak::Job {
            payload: cerebra::Stored(order()),
            run: None,
        })
        .await;
    let error = result.error().expect("the action fails");
    let failure = error.downcast_ref::<cerebra::JobFailure>().expect("typed");
    assert_eq!(failure.status, 500);
    assert_eq!(failure.message, "leaked [redacted]");
    assert!(!failure.fatal);
    assert_eq!(
        failure.type_name,
        laravel::abort_with(500, "probe").type_name(),
        "the original error's type"
    );
    assert_eq!(error.status().as_u16(), 500);
}

/// The card was declined: an error type of the application's.
#[derive(Debug, thiserror::Error)]
#[error("card {0} declined")]
pub struct Declined(String);

#[cerebra::action]
pub async fn decline_card(order: &mut Order) -> laravel::Result<()> {
    Err(cerebra::fatal(laravel::Error::new(
        402,
        Declined(order.token.expose().to_owned()),
    )))
}

#[cerebra::procedure(queued)]
pub struct Declining;

impl Procedure for Declining {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![decline_card]
    }
}

/// Review m1: a dispatched procedure's failure is classified before it is redacted: it is
/// `fatal`, and names the action's own error type.
#[laravel::test(app = app)]
async fn a_dispatched_procedure_keeps_fatal_and_the_type(app: Application) {
    let result = app
        .job(DecliningJob {
            payload: cerebra::Stored(order()),
        })
        .await;
    let error = result.error().expect("declined");
    let failure = error.downcast_ref::<cerebra::JobFailure>().expect("typed");
    assert!(failure.fatal);
    assert_eq!(failure.type_name, std::any::type_name::<Declined>());
    assert_eq!(failure.status, 402);
    assert_eq!(failure.message, "card [redacted] declined");

    // An invalid payload fails the job before the procedure runs, typed too.
    let result = app
        .job(DecliningJob {
            payload: cerebra::Stored(Order {
                email: "nope".into(),
                ..order()
            }),
        })
        .await;
    let error = result.error().expect("invalid");
    let failure = error.downcast_ref::<cerebra::JobFailure>().expect("typed");
    assert_eq!(failure.status, 422);
    assert!(!failure.fatal);
}

/// What a generic action needs of a payload.
pub trait HasEmail {
    fn email(&self) -> &String;
}

impl HasEmail for Order {
    fn email(&self) -> &String {
        &self.email
    }
}

/// A queued action generic over its payload (ADR 0010 D4), with a generic `failed` hook.
#[cerebra::action(queued, tries = 1, payloads = [Order], failed = generic_hook)]
pub async fn fails_generically(_payload: &impl HasEmail) -> laravel::Result<()> {
    Err(laravel::abort_with(409, "conflict"))
}

pub async fn generic_hook<P: HasEmail>(payload: &P, failure: &cerebra::JobFailure) -> laravel::Result<()> {
    let line = format!("generic hook {} {}", failure.status, payload.email());
    laravel::db::query!("INSERT INTO deliveries (action, email) VALUES ({line}, 'hook')")
        .insert()
        .await?;
    Ok(())
}

/// Review test gap: a generic action's `failed` hook really runs, on a real worker.
#[laravel::test(app = real)]
async fn a_generic_failed_hook_runs(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    fails_generically::dispatch(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["generic hook 409 john@example.com"]);
    assert_eq!(count("failed_jobs").await?, 1);
    Ok(())
}

/// On a real worker, a `fatal` failure isn't retried despite `tries = 3`, and the action's
/// `failed` hook receives the typed failure, redacted.
#[laravel::test(app = real)]
async fn a_fatal_failure_skips_the_retries_and_reaches_the_hook(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    charge_for_good::dispatch(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let attempts = laravel::db::query!("SELECT id FROM attempts").select().await?.len();
    assert_eq!(attempts, 1, "fatal: no retry");
    assert_eq!(count("failed_jobs").await?, 1);
    let lines = deliveries().await?;
    assert_eq!(lines.len(), 1, "{lines:?}");
    let probe = laravel::abort_with(402, "probe");
    let type_name = probe.type_name().rsplit("::").next().unwrap_or_default();
    assert_eq!(
        lines[0],
        format!("failed 402 card [redacted] declined fatal=true {type_name}"),
        "the type name of the error `cerebra::fatal` wraps"
    );
    assert!(!lines[0].contains(SECRET));
    let stored = laravel::db::query!("SELECT error FROM failed_jobs").select().await?[0].try_get::<String>("error")?;
    assert!(
        stored.contains("card [redacted] declined") && !stored.contains(SECRET),
        "{stored}"
    );
    Ok(())
}

/// A failing hook's error is redacted before Laravel reports it: the worker still records the
/// job as failed, and the error the hook path returns holds no secret.
#[laravel::test(app = real)]
async fn a_failing_hook_is_redacted(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    fails_then_leaks::dispatch(order()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(count("failed_jobs").await?, 1);

    let failure = laravel::abort_with(500, "boom");
    let error = cerebra::__private::failed_hook(&order(), &failure, |failure| async move {
        assert_eq!(failure.message, "boom");
        leaky_hook(&order(), &failure).await
    })
    .await
    .expect_err("the hook fails");
    assert_eq!(error.to_string(), "hook saw [redacted]");
    Ok(())
}
