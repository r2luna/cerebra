//! Durable procedures (ADR 0005): `#[cerebra::procedure(durable)]`, Brain's `$chain = true`.
//! Ports the chain cases of PHP Brain's `ProcedureTest.php` and `ProcessTest.php`, then
//! proves the replay rules on Laravel's workflow engine: completed actions run once and keep
//! their changes across suspend and resume, in the test store and in a real database.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

#[path = "common/database.rs"]
mod database;

use cerebra::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, ProcedureError, ProcedureProcessed,
    ProcedureProcessing,
};
use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, Error, SensitiveString, Stored};
use laravel::event;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel::validation::Validate;
use laravel::workflow;
use serde::{Deserialize, Serialize};

const SECRET: &str = "synthetic-durable-token";

// ------------------------------------------------------------------ fixtures

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Order {
    #[validate(required, email)]
    pub email: String,
    #[sensitive]
    pub token: SensitiveString,
    #[serde(default)]
    pub reserved: u32,
    #[serde(default)]
    pub priority: bool,
    #[serde(default)]
    pub cancel: bool,
    #[serde(default)]
    pub keys: Vec<String>,
}

fn order() -> Order {
    Order {
        email: "john@example.com".into(),
        token: SECRET.into(),
        reserved: 0,
        priority: false,
        cancel: false,
        keys: Vec::new(),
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

/// Brain's `SimpleAction`: changes the payload, which the next step must see.
#[cerebra::action]
pub async fn reserve(order: &mut Order) -> laravel::Result<()> {
    order.reserved += 1;
    deliver("reserve", order).await
}

/// Keeps the step's idempotency key, as a payment gateway would receive it.
#[cerebra::action(tries = 1, timeout = 1.minutes())]
pub async fn charge(order: &mut Order) -> laravel::Result<()> {
    let run = cerebra::current_run().expect("inside a run");
    if let Some(key) = run.step_key {
        order.keys.push(key);
    }
    deliver("charge", order).await
}

fn is_priority(order: &Order) -> bool {
    order.priority
}

#[cerebra::action(queued, run_if = is_priority)]
pub async fn notify_priority(order: &Order) -> laravel::Result<()> {
    deliver("priority", order).await
}

/// A queued action: a step of its own in a durable procedure, after its delay.
#[cerebra::action(queued, queue = "mail", delay = 1.hours())]
pub async fn notify(order: &Order) -> laravel::Result<()> {
    deliver("notify", order).await
}

/// Fails on its first try, succeeds on the second, a minute later.
#[cerebra::action(tries = 2, backoff = [1.minutes()])]
pub async fn flaky(order: &mut Order) -> laravel::Result<()> {
    // A failed try rolls its step's transaction back, so the try number comes from Laravel.
    if workflow::current_step().attempt() == 1 {
        return Err(laravel::abort_with(503, "not yet"));
    }
    deliver("flaky", order).await
}

#[cerebra::action(tries = 1)]
pub async fn fail_loudly(order: &mut Order) -> laravel::Result<()> {
    deliver("fail", order).await?;
    Err(laravel::abort_with(
        500,
        format!("token {} was rejected", order.token.expose()),
    ))
}

/// A fatal error without a secret reaches Laravel as it is, so the step isn't retried.
#[cerebra::action]
pub async fn decline(_order: &mut Order) -> laravel::Result<()> {
    Err(workflow::fatal(laravel::abort_with(402, "card declined")))
}

#[cerebra::action(tries = 1)]
pub async fn panics(order: &mut Order) -> laravel::Result<()> {
    panic!("token {} leaked", order.token.expose());
}

#[cerebra::action(tries = 1, timeout = 10.milliseconds())]
pub async fn slow(_order: &mut Order) -> laravel::Result<()> {
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    Ok(())
}

#[cerebra::action]
pub async fn cancel_when_asked(order: &mut Order) -> laravel::Result<Flow> {
    deliver("cancel?", order).await?;
    Ok(if order.cancel { Flow::Cancel } else { Flow::Continue })
}

/// Brain's "procedure can chain actions": the same action twice, in order, on one payload.
#[cerebra::procedure(durable, name = "cerebra.tests.chain")]
pub struct Chain;

impl Procedure for Chain {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, charge, reserve, notify_priority, notify]
    }
}

/// An absolute delay in a durable procedure: a `sleep_until` (ADR 0008 D1).
#[cerebra::action(queued, delay = in_an_hour())]
pub async fn notify_later(order: &Order) -> laravel::Result<()> {
    deliver("later", order).await
}

fn in_an_hour() -> laravel::time::Timestamp {
    laravel::now().timestamp() + std::time::Duration::from_secs(3600)
}

#[cerebra::procedure(durable, name = "cerebra.tests.later")]
pub struct Later;

impl Procedure for Later {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, notify_later]
    }
}

/// Whether `Shifting::steps()` returns its second list: a step list that isn't stable between
/// replays, as a `steps()` reading the clock or the environment would be (ADR 0008 D3).
static SHIFTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cerebra::procedure(durable, name = "cerebra.tests.shifting")]
pub struct Shifting;

impl Procedure for Shifting {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        if SHIFTED.load(std::sync::atomic::Ordering::SeqCst) {
            steps![reserve, charge, notify]
        } else {
            steps![reserve, notify, charge]
        }
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.retrying")]
pub struct Retrying;

impl Procedure for Retrying {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, flaky, charge]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.cancelling")]
pub struct Cancelling;

impl Procedure for Cancelling {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, cancel_when_asked, charge]
    }
}

/// A plain procedure nested in a durable one: one step, with its own cancel scope.
#[cerebra::procedure]
pub struct Inner;

impl Procedure for Inner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![cancel_when_asked, reserve]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.outer")]
pub struct Outer;

impl Procedure for Outer {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, Inner, charge]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.failing")]
pub struct Failing;

impl Procedure for Failing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, fail_loudly, charge]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.declining")]
pub struct Declining;

impl Procedure for Declining {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![decline]
    }
}

/// `cerebra::fatal` on an error that quotes the token (ADR 0010 D2).
#[cerebra::action]
pub async fn decline_secretly(order: &mut Order) -> laravel::Result<()> {
    Err(cerebra::fatal(laravel::abort_with(
        402,
        format!("card {} declined", order.token.expose()),
    )))
}

/// Laravel's own `workflow::fatal` on an error that quotes the token.
#[cerebra::action]
pub async fn decline_secretly_with_laravel(order: &mut Order) -> laravel::Result<()> {
    Err(workflow::fatal(laravel::abort_with(
        402,
        format!("card {} declined", order.token.expose()),
    )))
}

/// `cerebra::retry_after` on an error that quotes the token: try again in ten minutes, not
/// after the 10-second backoff.
#[cerebra::action]
pub async fn rate_limited_secretly(order: &mut Order) -> laravel::Result<()> {
    if workflow::current_step().attempt() == 1 {
        return Err(cerebra::retry_after(
            10.minutes(),
            laravel::abort_with(429, format!("token {} rate limited", order.token.expose())),
        ));
    }
    deliver("synced", order).await
}

#[cerebra::procedure(durable, name = "cerebra.tests.secret_fatal")]
pub struct SecretFatal;

impl Procedure for SecretFatal {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![decline_secretly]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.secret_laravel_fatal")]
pub struct SecretLaravelFatal;

impl Procedure for SecretLaravelFatal {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![decline_secretly_with_laravel]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.secret_retry")]
pub struct SecretRetry;

impl Procedure for SecretRetry {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![rate_limited_secretly]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.panicking")]
pub struct Panicking;

impl Procedure for Panicking {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![panics]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.slow")]
pub struct Slow;

impl Procedure for Slow {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![slow]
    }
}

/// Brain's "should apply procedure #[OnQueue] to chained actions".
#[cerebra::procedure(durable, name = "cerebra.tests.on_queue", queue = "strava")]
pub struct OnQueue;

impl Procedure for OnQueue {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, notify_priority]
    }
}

/// A short real delay, for the real worker.
#[cerebra::action(queued, delay = 1.seconds())]
pub async fn soon(order: &Order) -> laravel::Result<()> {
    deliver("soon", order).await
}

#[cerebra::procedure(durable, name = "cerebra.tests.resumable")]
pub struct Resumable;

impl Procedure for Resumable {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, charge, soon, reserve]
    }
}

/// Writes a row, then registers after-commit work (a mail send) that fails, quoting the secret.
#[cerebra::action]
pub async fn place(order: &mut Order) -> laravel::Result<()> {
    deliver("place", order).await?;
    let token = order.token.expose().to_owned();
    laravel::db::after_commit(move || async move { Err(laravel::abort_with(503, format!("mailer down for {token}"))) })
        .await
}

#[cerebra::procedure(durable, name = "cerebra.tests.placing")]
pub struct Placing;

impl Procedure for Placing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![place, reserve]
    }
}

/// Two charges in a plain procedure, nested in one durable step.
#[cerebra::procedure]
pub struct Billing;

impl Procedure for Billing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![charge, charge]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.checkout")]
pub struct Checkout;

impl Procedure for Checkout {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![charge, Billing]
    }
}

/// A plain procedure with a queued action, nested in a durable step: the action is a job.
#[cerebra::procedure]
pub struct Mailing;

impl Procedure for Mailing {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![soon]
    }
}

/// Runs the plain `Mailing` procedure from inside its step, as an action's code may: that run
/// isn't a step of the durable run, so its queued action is a job.
#[cerebra::action]
pub async fn mail_now(order: &mut Order) -> laravel::Result<()> {
    Mailing::run(order.clone()).await.map(drop)
}

#[cerebra::procedure(durable, name = "cerebra.tests.mailer")]
pub struct Mailer;

impl Procedure for Mailer {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mail_now]
    }
}

/// A nested procedure whose action fails once: retried as its own step (ADR 0010 D1).
#[cerebra::procedure]
pub struct FlakyInner;

impl Procedure for FlakyInner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, flaky]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.flaky_outer")]
pub struct FlakyOuter;

impl Procedure for FlakyOuter {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![charge, FlakyInner, FlakyInner]
    }
}

/// Two levels of nesting: `Middle` runs `reserve`, then `Inner` (review test gap).
#[cerebra::procedure]
pub struct Middle;

impl Procedure for Middle {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, Inner]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.two_levels")]
pub struct TwoLevels;

impl Procedure for TwoLevels {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![charge, Middle]
    }
}

/// Never runs: `Inner` is skipped by `run_if`.
fn never(_order: &Order) -> bool {
    false
}

#[cerebra::procedure(durable, name = "cerebra.tests.skips_nested")]
pub struct SkipsNested;

impl Procedure for SkipsNested {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, Inner.run_if(never), charge]
    }
}

/// A nested procedure whose action fails for good.
#[cerebra::procedure]
pub struct FailingInner;

impl Procedure for FailingInner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![fail_loudly]
    }
}

/// `FailingInner` one level further down.
#[cerebra::procedure]
pub struct FailingMiddle;

impl Procedure for FailingMiddle {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![FailingInner]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.failing_deep")]
pub struct FailingDeep;

impl Procedure for FailingDeep {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![FailingMiddle]
    }
}

#[cerebra::procedure(durable, name = "cerebra.tests.failing_outer")]
pub struct FailingOuter;

impl Procedure for FailingOuter {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, FailingInner, charge]
    }
}

/// The same delayed queued action twice: two named sleeps.
#[cerebra::procedure(durable, name = "cerebra.tests.twice")]
pub struct Twice;

impl Procedure for Twice {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![notify, notify]
    }
}

/// The jobs, procedure and fixture tables; `migrations!` may only be expanded once per crate.
fn durable_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/durable")
}

fn base() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_migrations(durable_migrations())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
}

/// In-memory SQLite, the memory workflow store and the `sync` queue (Laravel's test defaults).
fn app() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .refresh_database()
        .create()
}

/// Laravel's `database` workflow store, so the test can read the rows it writes.
fn stored() -> Application {
    base()
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("WORKFLOW_STORE", "database"),
        ])
        .refresh_database()
        .create()
}

/// The `database` queue and workflow store, for a real SQLite file. Two applications on the
/// same file stand for two processes.
fn real(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_envs([
        ("QUEUE_CONNECTION", "database"),
        ("WORKFLOW_STORE", "database"),
        // Both processes of a deployment share the key that encrypts stored payloads.
        ("APP_KEY", "base64:J63qRTDLub5NuZvP+kb8YIorGS6qFYHKVo6u7179stY="),
    ])
}

/// A fresh SQLite file, deleted when the application is dropped (`common/database.rs`).
fn queue_process() -> Application {
    database::on_a_file(real(base()), "durable").create()
}

/// How many times the listener of `with_a_processed_listener_failing_once` ran.
static PROCESSED_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A `ProcedureProcessed` listener that fails on its first call, quoting the secret.
fn with_a_processed_listener_failing_once() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_events(|events, _| {
            events.listen(async |_: event::Event<ProcedureProcessed>| -> laravel::Result<()> {
                if PROCESSED_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    return Err(laravel::abort_with(500, format!("processed listener failed: {SECRET}")));
                }
                Ok(())
            });
        })
        .refresh_database()
        .create()
}

/// A `ProcedureProcessed` listener that fails for the nested procedure `Inner` only.
fn with_a_failing_nested_processed_listener() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_events(|events, _| {
            events.listen(async |event: event::Event<ProcedureProcessed>| -> laravel::Result<()> {
                if event.procedure == Inner::NAME {
                    return Err(laravel::abort_with(500, "nested listener failed"));
                }
                Ok(())
            });
        })
        .refresh_database()
        .create()
}

/// A `ProcedureProcessing` listener that panics, quoting the secret.
fn with_a_panicking_processing_listener() -> Application {
    base()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_events(|events, _| {
            events.listen(async |event: event::Event<ProcedureProcessing>| {
                assert!(event.procedure.is_empty(), "processing listener saw {SECRET}");
            });
        })
        .refresh_database()
        .create()
}

fn adapter<W>(payload: Order) -> W
where
    W: From<Stored<Order>>,
{
    W::from(Stored(payload))
}

impl From<Stored<Order>> for ChainWorkflow {
    fn from(payload: Stored<Order>) -> Self {
        Self { payload }
    }
}

macro_rules! adapters {
    ($($adapter:ident),*) => {$(
        impl From<Stored<Order>> for $adapter {
            fn from(payload: Stored<Order>) -> Self {
                Self { payload }
            }
        }
    )*};
}

adapters!(
    PlacingWorkflow,
    CheckoutWorkflow,
    MailerWorkflow,
    TwiceWorkflow,
    RetryingWorkflow,
    CancellingWorkflow,
    OuterWorkflow,
    FailingWorkflow,
    DecliningWorkflow,
    PanickingWorkflow,
    SlowWorkflow,
    ShiftingWorkflow,
    LaterWorkflow,
    FlakyOuterWorkflow,
    FailingOuterWorkflow,
    TwoLevelsWorkflow,
    SkipsNestedWorkflow,
    FailingDeepWorkflow,
    SecretFatalWorkflow,
    SecretLaravelFatalWorkflow,
    SecretRetryWorkflow
);

/// The final payload a completed run kept as its output.
fn output(run: &laravel::testing::TestRun) -> Order {
    run.info()
        .expect("the run")
        .output::<Stored<Order>>()
        .expect("an output")
        .expect("it decodes")
        .0
}

// ------------------------------------------------------------------ Brain's chain cases

/// ProcedureTest / ProcessTest "procedure can chain actions": every action runs in order on one
/// payload, each a recorded step with a unique name.
#[laravel::test(app = app)]
async fn a_durable_procedure_chains_its_actions(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app.workflow(adapter::<ChainWorkflow>(order())).await;
    run.assert_step_ran(cerebra::__private::STARTED)
        .assert_step_ran(reserve::NAME)
        .assert_step_ran(charge::NAME)
        .assert_step_ran(&format!("{}#2", reserve::NAME))
        .assert_step_ran(notify_priority::NAME)
        .assert_sleeping();
    run.assert_step_not_ran(notify::NAME);
    assert_eq!(deliveries().await?, ["reserve", "charge", "reserve"]);
    events.assert_dispatched_times::<ActionSkipped>(1);
    events.assert_dispatched_times::<ProcedureProcessing>(1);
    Ok(())
}

/// "should be possible to set the procedure as chain": the registry knows a durable procedure.
#[test]
fn the_registry_marks_durable_procedures() {
    let procedures = cerebra::registry::procedures();
    let chain = procedures
        .iter()
        .find(|info| info.path == "cerebra.tests.chain")
        .unwrap();
    assert!(chain.durable);
    assert_eq!(chain.job, None);
    let inner = procedures.iter().find(|info| info.path == Inner::NAME).unwrap();
    assert!(!inner.durable);
    assert_eq!(
        <ChainWorkflow as laravel::workflow::Workflow>::NAME,
        "cerebra.tests.chain"
    );
}

/// "when procedure is set as chain we need to dispatch a chained bus": `start` validates, then
/// starts one Laravel run whose input is the encrypted payload.
#[laravel::test(app = app)]
async fn start_starts_a_laravel_run(_app: Application) -> laravel::Result<()> {
    let workflows = workflow::fake();
    Chain::start(order()).await?;
    workflows.assert_started_times::<ChainWorkflow>(1);
    workflows.assert_started_where::<ChainWorkflow>(|run| run.payload.token.expose() == SECRET);
    Ok(())
}

/// "should apply procedure #[OnQueue] to chained actions": every advance of the run, and so
/// every action, is a job on the procedure's queue. A real worker that only reads `strava`
/// finishes the run.
#[laravel::test(app = queue_process)]
async fn the_procedure_queue_is_the_run_s_queue(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    assert_eq!(<ChainWorkflow as laravel::workflow::Workflow>::queue(), None);
    OnQueue::start(order()).await?;
    assert_eq!(job_queues().await?, ["strava"]);
    app.command("queue:work --queue=strava --stop-when-empty")
        .await
        .assert_successful();
    assert_eq!(deliveries().await?, ["reserve"]);
    assert_eq!(job_queues().await?, [] as [&str; 0]);
    let status = laravel::db::query!("SELECT status, queue FROM workflow_runs")
        .select()
        .await?;
    assert_eq!(status[0].try_get::<String>("status")?, "completed");
    assert_eq!(status[0].try_get::<String>("queue")?, "strava");
    Ok(())
}

async fn job_queues() -> laravel::Result<Vec<String>> {
    let rows = laravel::db::query!("SELECT queue FROM jobs").select().await?;
    rows.iter().map(|row| row.try_get::<String>("queue")).collect()
}

/// An invalid payload never starts a run.
#[laravel::test(app = app)]
async fn start_validates_the_payload(_app: Application) -> laravel::Result<()> {
    let workflows = workflow::fake();
    let error = Chain::start(Order {
        email: "not an email".into(),
        ..order()
    })
    .await
    .unwrap_err();
    assert_eq!(error.status().as_u16(), 422);
    assert!(error.downcast_ref::<Error>().is_some());
    workflows.assert_nothing_started();
    Ok(())
}

/// `run` still runs a durable procedure at once, in one transaction, as a plain one.
#[laravel::test(app = app)]
async fn run_still_runs_a_durable_procedure_now(_app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let payload = Cancelling::run(order()).await?;
    assert_eq!(payload.reserved, 1);
    assert_eq!(deliveries().await?, ["reserve", "cancel?", "charge"]);
    queue.assert_nothing_pushed();
    Ok(())
}

// ------------------------------------------------------------------ replay

/// Suspend, advance the clock, resume: every completed action ran exactly once, with its
/// events emitted once, and its changes are what the next steps and the output see.
#[laravel::test(app = app)]
async fn resumed_runs_replay_completed_actions_without_running_them(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app.workflow(adapter::<ChainWorkflow>(order())).await;
    run.assert_sleeping();

    app.travel(1.hours());
    run.advance().await;
    run.assert_completed().assert_step_ran(notify::NAME);
    run.assert_step_ran(cerebra::__private::FINISHED);

    assert_eq!(deliveries().await?, ["reserve", "charge", "reserve", "notify"]);
    events.assert_dispatched_times::<ActionProcessing>(4);
    events.assert_dispatched_times::<ActionProcessed>(4);
    events.assert_dispatched_times::<ActionSkipped>(1);
    events.assert_dispatched_times::<ProcedureProcessing>(1);
    events.assert_dispatched_times::<ProcedureProcessed>(1);

    let payload = output(&run);
    assert_eq!(payload.reserved, 2, "both reservations kept across the resume");
    assert_eq!(payload.token.expose(), SECRET);
    let run_id = run.id().to_string();
    assert_eq!(
        payload.keys,
        [format!("{run_id}:{}", charge::NAME)],
        "Laravel's step key"
    );
    let processing = events.dispatched::<ActionProcessing>();
    assert!(
        processing
            .iter()
            .all(|event| event.run_id.map(|id| id.to_string()) == Some(run_id.clone())),
        "the run ID is Laravel's"
    );
    Ok(())
}

/// A failing try is retried after its backoff: earlier steps aren't run again, and their
/// changes reach the retry.
#[laravel::test(app = app)]
async fn a_retried_step_sees_the_recorded_payload(app: Application) -> laravel::Result<()> {
    let events = event::fake()
        .only::<ActionProcessing>()
        .only::<ActionProcessed>()
        .only::<ActionError>()
        .only::<ProcedureError>();
    let run = app.workflow(adapter::<RetryingWorkflow>(order())).await;
    run.assert_retrying(flaky::NAME);
    assert_eq!(deliveries().await?, ["reserve"]);

    app.travel(1.minutes());
    run.advance().await;
    run.assert_completed().assert_step_tries(flaky::NAME, 2);
    assert_eq!(deliveries().await?, ["reserve", "flaky", "charge"]);
    assert_eq!(output(&run).reserved, 1);
    // Events describe tries (ADR 0005 D2): the failed try ended in `ActionError`, the retry in
    // `ActionProcessed`; the run didn't fail.
    let flaky_events = |action: &str| action == flaky::NAME;
    assert_eq!(
        events
            .dispatched::<ActionProcessing>()
            .iter()
            .filter(|event| flaky_events(event.action))
            .count(),
        2
    );
    events.assert_dispatched_where::<ActionError>(|event| event.action == flaky::NAME && event.message == "not yet");
    events.assert_dispatched_times::<ActionError>(1);
    events.assert_dispatched_times::<ActionProcessed>(3);
    events.assert_not_dispatched::<ProcedureError>();
    Ok(())
}

/// A stubbed step doesn't run: its recorded payload is used instead.
#[laravel::test(app = app)]
async fn a_step_can_be_stubbed(app: Application) -> laravel::Result<()> {
    let stub = serde_json::json!({
        "payload": serde_json::to_value(Stored(Order { reserved: 40, ..order() }))?,
    });
    let run = app
        .workflow(adapter::<RetryingWorkflow>(order()))
        .with_step(reserve::NAME, stub)
        .with_step(
            flaky::NAME,
            serde_json::json!({ "payload": serde_json::to_value(Stored(Order { reserved: 41, ..order() }))? }),
        )
        .await;
    run.assert_completed().assert_step_tries(reserve::NAME, 0);
    assert_eq!(deliveries().await?, ["charge"]);
    assert_eq!(output(&run).reserved, 41);
    Ok(())
}

/// A recorded payload that no longer restores (its type changed while the run was in flight)
/// fails the run with Cerebra's safe message, which quotes nothing it read. No step failed,
/// so there's no `ProcedureError`.
#[laravel::test(app = app)]
async fn a_recorded_payload_that_no_longer_restores_fails_the_run(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app
        .workflow(adapter::<RetryingWorkflow>(order()))
        .with_step(reserve::NAME, serde_json::json!({ "payload": { "email": SECRET } }))
        .await;
    run.assert_failed_with("a stored `durable::Order` couldn't be restored");
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    events.assert_not_dispatched::<ProcedureError>();
    assert_eq!(deliveries().await?, [] as [&str; 0]);
    Ok(())
}

/// ADR 0008 D3: `cerebra:processing` records the step list a run started with, and a replay
/// whose `steps()` gives another list fails the run (in a debug build) with an error naming
/// the first step that differs, instead of running `charge` where `notify` was.
#[cfg(debug_assertions)]
#[laravel::test(app = app)]
async fn a_changed_step_list_fails_the_replay(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<ShiftingWorkflow>(order())).await;
    run.assert_sleeping();
    assert_eq!(deliveries().await?, ["reserve"]);

    SHIFTED.store(true, std::sync::atomic::Ordering::SeqCst);
    app.travel(1.hours());
    run.advance().await;
    SHIFTED.store(false, std::sync::atomic::Ordering::SeqCst);
    run.assert_failed_with(&format!(
        "step 2 was `{}` when the run started and is `{}` now",
        notify::NAME,
        charge::NAME
    ));
    run.assert_failed_with("the steps of the durable procedure `cerebra.tests.shifting` changed while run");
    run.assert_step_not_ran(charge::NAME);
    assert_eq!(deliveries().await?, ["reserve"], "nothing ran on the changed list");
    events.assert_not_dispatched::<ProcedureError>();
    Ok(())
}

/// The recorded list is the step names, `#n` suffixes included; a run recorded before the list
/// was (`null`) isn't checked, and a list that lost a step names it.
#[cfg(debug_assertions)]
#[laravel::test(app = app)]
async fn the_recorded_step_list_is_checked_by_name(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<ChainWorkflow>(order())).await;
    run.assert_sleeping();
    let planned = serde_json::json!([
        reserve::NAME,
        charge::NAME,
        format!("{}#2", reserve::NAME),
        notify_priority::NAME,
        notify::NAME,
    ]);
    let recorded = run
        .info()
        .unwrap()
        .steps()
        .iter()
        .find(|step| step.name() == cerebra::__private::STARTED)
        .map(laravel::workflow::StepInfo::status);
    assert_eq!(recorded, Some(workflow::store::EntryStatus::Completed));

    let old = app
        .workflow(adapter::<ChainWorkflow>(order()))
        .with_step(cerebra::__private::STARTED, serde_json::Value::Null)
        .await;
    old.assert_sleeping();

    let longer = app
        .workflow(adapter::<ChainWorkflow>(order()))
        .with_step(cerebra::__private::STARTED, {
            let mut longer = planned.as_array().unwrap().clone();
            longer.push(serde_json::json!("gone::step"));
            serde_json::Value::from(longer)
        })
        .await;
    longer.assert_failed_with("step 6, `gone::step`, was removed");
    let same = app
        .workflow(adapter::<ChainWorkflow>(order()))
        .with_step(cerebra::__private::STARTED, planned)
        .await;
    same.assert_sleeping();
    Ok(())
}

// ------------------------------------------------------------------ cancel and nesting

/// `Flow::Cancel` stops the run for good, across a replay. The run is forced to advance again
/// after the cancel: a `ProcedureProcessed` listener fails once (with the secret in its
/// message), which fails the run with `committed: true`; `workflow:retry` then replays it from
/// the top. The cancelled action never runs, and nothing recorded is emitted again.
#[laravel::test(app = with_a_processed_listener_failing_once)]
async fn cancel_survives_a_replay(app: Application) -> laravel::Result<()> {
    let events = event::fake()
        .only::<ActionCancelled>()
        .only::<ActionProcessing>()
        .only::<ProcedureError>();
    let run = app
        .workflow(adapter::<CancellingWorkflow>(Order {
            cancel: true,
            ..order()
        }))
        .await;
    run.assert_failed_with("processed listener failed: [redacted]")
        .assert_step_tries(cerebra::__private::FINISHED, 1)
        .assert_step_not_ran(charge::NAME);
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    events.assert_dispatched_where::<ProcedureError>(|event| event.committed);

    app.command(&format!("workflow:retry {}", run.id()))
        .await
        .assert_successful();
    run.advance().await;
    run.assert_completed().assert_step_not_ran(charge::NAME);
    assert_eq!(deliveries().await?, ["reserve", "cancel?"], "nothing ran again");
    assert_eq!(PROCESSED_CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);
    let cancelled = events.dispatched::<ActionCancelled>();
    assert_eq!(cancelled.len(), 1, "not emitted again by the replay");
    assert_eq!(cancelled[0].action, charge::NAME);
    events.assert_dispatched_times::<ActionProcessing>(2);
    events.assert_dispatched_times::<ProcedureError>(1);
    Ok(())
}

/// The last action may cancel too; there is no next action to report.
#[laravel::test(app = app)]
async fn cancel_in_the_last_step(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app.workflow(adapter::<CancellingWorkflow>(order())).await;
    run.assert_completed();
    assert_eq!(deliveries().await?, ["reserve", "cancel?", "charge"]);
    events.assert_not_dispatched::<ActionCancelled>();
    Ok(())
}

/// ADR 0010 D1: a nested procedure is flattened: its actions are steps of the outer run named
/// `<nested>/<action>`, its events are steps of their own, its cancel ends only its own steps,
/// and its run's parent is the durable run.
#[laravel::test(app = app)]
async fn a_nested_procedure_is_flattened(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app
        .workflow(adapter::<OuterWorkflow>(Order {
            cancel: true,
            ..order()
        }))
        .await;
    let nested = |step: &str| format!("{}/{step}", Inner::NAME);
    run.assert_completed()
        .assert_step_ran(&nested(cerebra::__private::STARTED))
        .assert_step_ran(&nested(cancel_when_asked::NAME))
        .assert_step_not_ran(&nested(reserve::NAME))
        .assert_step_ran(&nested(cerebra::__private::FINISHED))
        .assert_step_not_ran(Inner::NAME)
        .assert_step_ran(charge::NAME);
    assert_eq!(deliveries().await?, ["reserve", "cancel?", "charge"]);
    let payload = output(&run);
    assert_eq!(payload.reserved, 1, "the nested run cancelled before its own reserve");
    let processing = events.dispatched::<ProcedureProcessing>();
    let inner = processing.iter().find(|event| event.procedure == Inner::NAME).unwrap();
    assert_eq!(inner.parent_run_id.map(|id| id.to_string()), Some(run.id().to_string()));
    let cancelled = events.dispatched::<ActionProcessing>();
    let in_nested = cancelled
        .iter()
        .find(|event| event.action == cancel_when_asked::NAME)
        .unwrap();
    assert_eq!(
        in_nested.procedure.as_deref(),
        Some(Inner::NAME),
        "the nested run's events"
    );
    assert_eq!(in_nested.run_id, Some(inner.run_id));
    events.assert_dispatched_where::<ProcedureProcessed>(|event| {
        event.procedure == Inner::NAME && event.run_id == inner.run_id
    });
    events.assert_dispatched_where::<ActionCancelled>(|event| event.action == reserve::NAME);
    Ok(())
}

/// ADR 0010 D1: each nested action retries on its own: the second copy of the nested procedure
/// is `<nested>#2/..`, and a failed try of a nested action doesn't run its siblings again.
/// Each action has a key of its own, Laravel's for its step.
#[laravel::test(app = app)]
async fn nested_actions_retry_on_their_own(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<FlakyOuterWorkflow>(order())).await;
    let first = format!("{}/{}", FlakyInner::NAME, flaky::NAME);
    run.assert_retrying(&first);
    assert_eq!(deliveries().await?, ["charge", "reserve"]);
    app.travel(1.minutes());
    run.advance().await;
    let second = format!("{}#2/{}", FlakyInner::NAME, flaky::NAME);
    run.assert_retrying(&second);
    app.travel(1.minutes());
    run.advance().await;
    run.assert_completed()
        .assert_step_tries(&format!("{}/{}", FlakyInner::NAME, reserve::NAME), 1)
        .assert_step_tries(&first, 2)
        .assert_step_tries(&second, 2);
    assert_eq!(
        deliveries().await?,
        ["charge", "reserve", "flaky", "reserve", "flaky"],
        "each step ran once, but the failed tries"
    );
    assert_eq!(output(&run).reserved, 2);
    Ok(())
}

/// A failing nested action fails the run: `ProcedureError` for the nested procedure and for the
/// run, and the outer actions after it don't run.
#[laravel::test(app = app)]
async fn a_failing_nested_action_fails_both_procedures(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<FailingOuterWorkflow>(order())).await;
    run.assert_failed_with("token [redacted] was rejected")
        .assert_step_not_ran(charge::NAME);
    let nested_failure = format!("{}/{}", FailingInner::NAME, cerebra::__private::FAILED);
    assert!(
        run.info()
            .unwrap()
            .steps()
            .iter()
            .any(|step| step.name() == nested_failure)
    );
    let failed = events.dispatched::<ProcedureError>();
    let procedures: Vec<&str> = failed.iter().map(|event| event.procedure).collect();
    assert_eq!(procedures, [FailingInner::NAME, "cerebra.tests.failing_outer"]);
    assert!(failed.iter().all(|event| !event.message.contains(SECRET)));
    Ok(())
}

/// Review M1: a run started before flattening whose procedure changed since (a step appended)
/// keeps its layout: its recorded `Inner` step replays, `Inner`'s actions don't run again as
/// new steps, and the step-list check reports the change (in a debug build, by failing).
#[laravel::test(app = app)]
async fn an_old_run_with_a_changed_step_list_keeps_its_layout(app: Application) -> laravel::Result<()> {
    let recorded = serde_json::json!({
        "payload": serde_json::to_value(Stored(Order { reserved: 1, ..order() }))?,
    });
    let run = app
        .workflow(adapter::<OuterWorkflow>(order()))
        .with_step(
            cerebra::__private::STARTED,
            serde_json::json!([reserve::NAME, Inner::NAME]),
        )
        .with_step(reserve::NAME, recorded.clone())
        .with_step(Inner::NAME, recorded)
        .await;
    run.assert_failed_with(&format!("step 3, `{}`, was added", charge::NAME));
    run.assert_step_not_ran(&format!("{}/{}", Inner::NAME, cancel_when_asked::NAME));
    assert_eq!(deliveries().await?, [] as [&str; 0], "nothing ran again");
    Ok(())
}

/// Review test gap: two levels of nesting: names under both prefixes, both levels' events.
#[laravel::test(app = app)]
async fn two_levels_of_nesting_are_flattened(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureProcessing>();
    let run = app.workflow(adapter::<TwoLevelsWorkflow>(order())).await;
    let middle = |step: &str| format!("{}/{step}", Middle::NAME);
    let inner = |step: &str| format!("{}/{}/{step}", Middle::NAME, Inner::NAME);
    run.assert_completed()
        .assert_step_ran(charge::NAME)
        .assert_step_ran(&middle(reserve::NAME))
        .assert_step_ran(&inner(cerebra::__private::STARTED))
        .assert_step_ran(&inner(cancel_when_asked::NAME))
        .assert_step_ran(&inner(reserve::NAME))
        .assert_step_ran(&inner(cerebra::__private::FINISHED))
        .assert_step_ran(&middle(cerebra::__private::FINISHED));
    assert_eq!(output(&run).reserved, 2);
    let started = events.dispatched::<ProcedureProcessing>();
    let middle_run = started.iter().find(|event| event.procedure == Middle::NAME).unwrap();
    let inner_run = started.iter().find(|event| event.procedure == Inner::NAME).unwrap();
    assert_eq!(
        middle_run.parent_run_id.map(|id| id.to_string()),
        Some(run.id().to_string())
    );
    assert_eq!(
        inner_run.parent_run_id,
        Some(middle_run.run_id),
        "the middle run is the parent"
    );
    Ok(())
}

/// Review test gap: a failure two levels down announces `ProcedureError` at every level, each in
/// its own failed `cerebra:failure` step.
#[laravel::test(app = app)]
async fn a_deep_failure_is_announced_at_every_level(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<FailingDeepWorkflow>(order())).await;
    run.assert_failed_with("token [redacted] was rejected");
    let failed = events.dispatched::<ProcedureError>();
    let procedures: Vec<&str> = failed.iter().map(|event| event.procedure).collect();
    assert_eq!(
        procedures,
        [FailingInner::NAME, FailingMiddle::NAME, "cerebra.tests.failing_deep"]
    );
    let info = run.info().unwrap();
    for step in [
        format!(
            "{}/{}/{}",
            FailingMiddle::NAME,
            FailingInner::NAME,
            cerebra::__private::FAILED
        ),
        format!("{}/{}", FailingMiddle::NAME, cerebra::__private::FAILED),
        cerebra::__private::FAILED.to_owned(),
    ] {
        assert!(info.steps().iter().any(|recorded| recorded.name() == step), "{step}");
    }
    Ok(())
}

/// Review test gap: a nested procedure skipped by `run_if` is one recorded skip, under its step
/// name, and none of its actions run.
#[laravel::test(app = app)]
async fn a_skipped_nested_procedure_is_one_skip(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ActionSkipped>();
    let run = app.workflow(adapter::<SkipsNestedWorkflow>(order())).await;
    run.assert_completed()
        .assert_step_ran(Inner::NAME)
        .assert_step_not_ran(&format!("{}/{}", Inner::NAME, cerebra::__private::STARTED))
        .assert_step_ran(charge::NAME);
    assert_eq!(deliveries().await?, ["reserve", "charge"]);
    events.assert_dispatched_where::<ActionSkipped>(|event| event.action == Inner::NAME);
    Ok(())
}

/// Review m4: a nested `ProcedureProcessed` listener fails after every nested action committed:
/// the nested procedure's `ProcedureError` says `committed: true`; the run's says `false`, since
/// its own later steps didn't run.
#[laravel::test(app = with_a_failing_nested_processed_listener)]
async fn a_nested_finish_failure_is_committed_for_the_nested_procedure(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<OuterWorkflow>(order())).await;
    run.assert_failed_with("nested listener failed")
        .assert_step_ran(&format!("{}/{}", Inner::NAME, reserve::NAME))
        .assert_step_not_ran(charge::NAME);
    let failed = events.dispatched::<ProcedureError>();
    let committed: Vec<(&str, bool)> = failed.iter().map(|event| (event.procedure, event.committed)).collect();
    assert_eq!(committed, [(Inner::NAME, true), ("cerebra.tests.outer", false)]);
    Ok(())
}

/// ADR 0010 D1: a run started before flattening, whose recorded step list has the nested
/// procedure as one step (or no list at all), keeps running it as one step.
#[laravel::test(app = app)]
async fn a_run_started_before_flattening_keeps_its_steps(app: Application) -> laravel::Result<()> {
    let legacy = serde_json::json!([reserve::NAME, Inner::NAME, charge::NAME]);
    for recorded in [legacy, serde_json::Value::Null] {
        let run = app
            .workflow(adapter::<OuterWorkflow>(order()))
            .with_step(cerebra::__private::STARTED, recorded)
            .await;
        run.assert_completed()
            .assert_step_ran(Inner::NAME)
            .assert_step_not_ran(&format!("{}/{}", Inner::NAME, reserve::NAME));
    }
    // Inside such a one-step nested run, actions keep the keys they had: `<step key>/<action>`,
    // then `#2` (ADR 0005 D7).
    let run = app
        .workflow(adapter::<CheckoutWorkflow>(order()))
        .with_step(
            cerebra::__private::STARTED,
            serde_json::json!([charge::NAME, Billing::NAME]),
        )
        .await;
    run.assert_completed().assert_step_ran(Billing::NAME);
    let billing = format!("{}:{}", run.id(), Billing::NAME);
    assert_eq!(
        output(&run).keys[1..],
        [
            format!("{billing}/{}", charge::NAME),
            format!("{billing}/{}#2", charge::NAME)
        ]
    );
    Ok(())
}

// ------------------------------------------------------------------ failures

/// A failing step fails the run: `ActionError` and `ProcedureError` once each, redacted, and the
/// error Laravel keeps holds no secret.
#[laravel::test(app = app)]
async fn a_failed_run_is_redacted(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let run = app.workflow(adapter::<FailingWorkflow>(order())).await;
    run.assert_failed_with("token [redacted] was rejected");
    run.assert_step_not_ran(charge::NAME);
    assert_eq!(deliveries().await?, ["reserve"], "the failed step rolled back");

    let info = run.info().unwrap();
    assert!(!info.error().unwrap().contains(SECRET));
    let action = events.dispatched::<ActionError>();
    assert_eq!(action.len(), 1);
    assert_eq!(action[0].message, "token [redacted] was rejected");
    let failed = events.dispatched::<ProcedureError>();
    assert_eq!(failed.len(), 1);
    assert!(!failed[0].committed);
    assert!(
        failed[0].message.contains("token [redacted] was rejected"),
        "{}",
        failed[0].message
    );
    assert!(!failed[0].message.contains(SECRET));

    // `workflow:retry` replays the run from the top and tries the failed step again: the
    // recorded steps and their events aren't repeated; the step's new try is (ADR 0005 D2).
    app.command(&format!("workflow:retry {}", run.id()))
        .await
        .assert_successful();
    run.advance().await;
    run.assert_failed_with("token [redacted] was rejected");
    assert_eq!(deliveries().await?, ["reserve"], "reserve didn't run again");
    let processing = events.dispatched::<ActionProcessing>();
    let reserved = processing.iter().filter(|event| event.action == reserve::NAME).count();
    let tried = processing
        .iter()
        .filter(|event| event.action == fail_loudly::NAME)
        .count();
    assert_eq!((reserved, tried), (1, 2));
    events.assert_dispatched_times::<ActionError>(2);
    events.assert_dispatched_times::<ProcedureProcessing>(1);
    // ADR 0008 D4: the second failure is announced again. `cerebra:failure` is recorded as a
    // failed step, which `workflow:retry` deletes with the step that failed.
    let failed = events.dispatched::<ProcedureError>();
    assert_eq!(failed.len(), 2, "each failure is announced");
    assert!(
        failed
            .iter()
            .all(|event| event.message.contains("token [redacted] was rejected") && !event.committed)
    );
    let info = run.info().unwrap();
    let announced = info
        .steps()
        .iter()
        .find(|step| step.name() == cerebra::__private::FAILED)
        .expect("the failed step");
    assert_eq!(announced.status(), workflow::store::EntryStatus::Failed);
    assert_eq!(announced.error(), Some(cerebra::__private::ANNOUNCED));
    Ok(())
}

/// Review major: a run that failed before ADR 0008 kept a **completed** `cerebra:failed` entry,
/// which `workflow:retry` doesn't delete. The step is now `cerebra:failure`, so the retried run's
/// next failure is still announced. The v1 entry is seeded as v1 left it, in Laravel's database
/// store, and the v2 one removed.
#[laravel::test(app = stored)]
async fn a_run_failed_before_v2_still_announces_its_next_failure(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<FailingWorkflow>(order())).await;
    run.assert_failed_with("token [redacted] was rejected");
    events.assert_dispatched_times::<ProcedureError>(1);
    let (v1, v2) = (cerebra::__private::FAILED_V1, cerebra::__private::FAILED);
    let seeded = laravel::db::query!(
        "UPDATE workflow_steps SET name = {v1}, status = 'completed', error = NULL WHERE name = {v2}"
    )
    .update()
    .await?;
    assert_eq!(seeded, 1);

    app.command(&format!("workflow:retry {}", run.id()))
        .await
        .assert_successful();
    run.advance().await;
    run.assert_failed_with("token [redacted] was rejected");
    events.assert_dispatched_times::<ProcedureError>(2);
    let info = run.info().unwrap();
    let status = |name: &str| {
        info.steps()
            .iter()
            .find(|step| step.name() == name)
            .map(laravel::workflow::StepInfo::status)
    };
    assert_eq!(status(v1), Some(workflow::store::EntryStatus::Completed), "left alone");
    assert_eq!(status(v2), Some(workflow::store::EntryStatus::Failed));
    Ok(())
}

/// Review minor: an absolute delay becomes a durable `sleep_until`.
#[laravel::test(app = app)]
async fn an_absolute_delay_sleeps_until_its_time(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<LaterWorkflow>(order())).await;
    run.assert_sleeping();
    assert_eq!(deliveries().await?, ["reserve"]);
    app.travel(30.minutes());
    run.advance().await;
    run.assert_sleeping();
    app.travel(31.minutes());
    run.advance().await;
    run.assert_completed();
    assert_eq!(deliveries().await?, ["reserve", "later"]);
    Ok(())
}

/// An error without a secret is handed to Laravel unchanged, so `workflow::fatal` still skips
/// the remaining tries.
#[laravel::test(app = app)]
async fn fatal_errors_stay_fatal(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<DecliningWorkflow>(order())).await;
    run.assert_failed_with("card declined")
        .assert_step_tries(decline::NAME, 1);
    Ok(())
}

/// ADR 0010 D2: an error that quotes a secret is redacted and stays fatal, whether Cerebra's
/// `fatal` or Laravel's marked it: one try, not three.
#[laravel::test(app = app)]
async fn a_redacted_fatal_error_stays_fatal(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<SecretFatalWorkflow>(order())).await;
    run.assert_failed_with("card [redacted] declined")
        .assert_step_tries(decline_secretly::NAME, 1);
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    let run = app.workflow(adapter::<SecretLaravelFatalWorkflow>(order())).await;
    run.assert_failed_with("card [redacted] declined")
        .assert_step_tries(decline_secretly_with_laravel::NAME, 1);
    Ok(())
}

/// ADR 0010 D2: Cerebra's `retry_after` keeps its time through redaction: the step waits ten
/// minutes, not its 10-second backoff.
#[laravel::test(app = app)]
async fn a_redacted_retry_after_keeps_its_time(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<SecretRetryWorkflow>(order())).await;
    run.assert_retrying(rate_limited_secretly::NAME);
    let step = run.info().unwrap();
    let step = step
        .steps()
        .iter()
        .find(|step| step.name() == rate_limited_secretly::NAME)
        .expect("the step")
        .clone();
    assert!(!step.error().unwrap_or_default().contains(SECRET));
    assert_eq!(step.error(), Some("token [redacted] rate limited"));
    app.travel(1.minutes());
    run.advance().await;
    run.assert_retrying(rate_limited_secretly::NAME);
    assert_eq!(deliveries().await?, [] as [&str; 0], "not after the backoff");
    app.travel(10.minutes());
    run.advance().await;
    run.assert_completed();
    assert_eq!(deliveries().await?, ["synced"]);
    Ok(())
}

/// A panic is a failed try whose message is redacted before Laravel records it.
#[laravel::test(app = app)]
async fn a_panic_is_redacted(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ActionError>();
    let run = app.workflow(adapter::<PanickingWorkflow>(order())).await;
    run.assert_failed_with("the step panicked: token [redacted] leaked");
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    // The try that panicked still ends in `ActionError` (ADR 0005 D2).
    let errors = events.dispatched::<ActionError>();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, "the step panicked: token [redacted] leaked");
    Ok(())
}

/// The action's `timeout` is the step's.
#[laravel::test(app = app)]
async fn the_action_timeout_is_the_step_s(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ActionError>().only::<ActionProcessed>();
    let run = app.workflow(adapter::<SlowWorkflow>(order())).await;
    run.assert_failed_with("the step ran longer than its timeout of")
        .assert_step_tries(slow::NAME, 1);
    // The try that timed out still ends in `ActionError` (ADR 0005 D2).
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == slow::NAME && event.message.contains("longer than its timeout")
    });
    events.assert_not_dispatched::<ActionProcessed>();
    Ok(())
}

// ------------------------------------------------------------------ review regressions

/// M1: the step's transaction committed, but its after-commit work failed. The step is
/// recorded, so a later advance doesn't run it again on top of its committed row. The run
/// goes on, then fails with `committed: true` and the follow-up's redacted error, as a plain
/// run does.
#[laravel::test(app = app)]
async fn an_after_commit_failure_records_the_step_and_fails_the_run_as_committed(
    app: Application,
) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>().only::<ProcedureProcessed>();
    let run = app.workflow(adapter::<PlacingWorkflow>(order())).await;
    run.assert_failed_with("mailer down for [redacted]")
        .assert_step_tries(place::NAME, 1)
        .assert_step_ran(reserve::NAME)
        .assert_step_ran(cerebra::__private::FINISHED);
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    app.travel(1.hours());
    run.advance().await;
    assert_eq!(deliveries().await?, ["place", "reserve"], "each committed once");
    events.assert_dispatched_times::<ProcedureProcessed>(1);
    let failed = events.dispatched::<ProcedureError>();
    assert_eq!(failed.len(), 1);
    assert!(failed[0].committed);
    assert_eq!(
        failed[0].message,
        "database transaction committed, but an after-commit callback failed: mailer down for [redacted]"
    );

    // ADR 0010 D3: `workflow:retry` acknowledges the lost follow-up work, redone by hand: the
    // run completes, no action runs again, and nothing is announced twice.
    app.command(&format!("workflow:retry {}", run.id()))
        .await
        .assert_successful();
    run.advance().await;
    run.assert_completed()
        .assert_step_tries(place::NAME, 1)
        .assert_step_ran(cerebra::__private::FOLLOW_UPS);
    assert_eq!(deliveries().await?, ["place", "reserve"], "nothing ran again");
    events.assert_dispatched_times::<ProcedureError>(1);
    events.assert_dispatched_times::<ProcedureProcessed>(1);
    Ok(())
}

/// M2: every action gets a key of its own. The action that is the step gets Laravel's key;
/// the two charges of the nested procedure get keys derived from their step's, each different.
#[laravel::test(app = app)]
async fn nested_actions_get_keys_of_their_own(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<CheckoutWorkflow>(order())).await;
    run.assert_completed();
    let id = run.id().to_string();
    let billing = format!("{id}:{}", Billing::NAME);
    assert_eq!(
        output(&run).keys,
        [
            format!("{id}:{}", charge::NAME),
            format!("{billing}/{}", charge::NAME),
            format!("{billing}/{}#2", charge::NAME),
        ]
    );
    Ok(())
}

/// M2: a queued job pushed from a plain run that an action starts in its durable step runs
/// outside the step, so it carries no step key.
#[laravel::test(app = app)]
async fn a_queued_job_carries_no_step_key(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    app.workflow(adapter::<MailerWorkflow>(order()))
        .await
        .assert_completed();
    queue.assert_pushed_times::<soon::Job>(1);
    queue.assert_pushed_where::<soon::Job>(|job| {
        job.job()
            .run
            .as_ref()
            .is_some_and(|run| run.procedure == Mailing::NAME && run.step_key.is_none())
    });
    Ok(())
}

/// m1: a panicking event listener fails its event step once, without a retry that would
/// dispatch the event again, and Laravel records the panic redacted.
#[laravel::test(app = with_a_panicking_processing_listener)]
async fn a_panicking_event_listener_is_redacted_and_not_retried(app: Application) -> laravel::Result<()> {
    let events = event::fake().only::<ProcedureError>();
    let run = app.workflow(adapter::<CancellingWorkflow>(order())).await;
    run.assert_failed_with("the step panicked: processing listener saw [redacted]")
        .assert_step_tries(cerebra::__private::STARTED, 1)
        .assert_step_not_ran(reserve::NAME);
    assert!(!run.info().unwrap().error().unwrap().contains(SECRET));
    events.assert_dispatched_where::<ProcedureError>(|event| !event.committed);
    Ok(())
}

/// A delayed queued action used twice sleeps twice, under `name:delay` and `name#2:delay`.
#[laravel::test(app = app)]
async fn a_repeated_delayed_action_sleeps_under_its_own_name(app: Application) -> laravel::Result<()> {
    let run = app.workflow(adapter::<TwiceWorkflow>(order())).await;
    run.assert_sleeping();
    app.travel(1.hours());
    run.advance().await;
    run.assert_sleeping().assert_step_ran(notify::NAME);
    app.travel(1.hours());
    run.advance().await;
    run.assert_completed().assert_step_ran(&format!("{}#2", notify::NAME));
    assert_eq!(deliveries().await?, ["notify", "notify"]);
    let names: Vec<String> = run
        .info()
        .unwrap()
        .steps()
        .iter()
        .map(|step| step.name().to_owned())
        .collect();
    for sleep in [format!("{}:delay", notify::NAME), format!("{}#2:delay", notify::NAME)] {
        assert!(names.contains(&sleep), "{sleep}: {names:?}");
    }
    Ok(())
}

/// m4: `start_with` validates like `start`, then hands Laravel's start options over.
#[laravel::test(app = app)]
async fn start_with_validates_then_takes_start_options(_app: Application) -> laravel::Result<()> {
    let workflows = workflow::fake();
    let error = Chain::start_with(
        Order {
            email: "not an email".into(),
            ..order()
        },
        |start| start.unique("orders.1"),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status().as_u16(), 422);
    workflows.assert_nothing_started();

    let started = Chain::start_with(order(), |start| start.unique("orders.1").purge_when_finished()).await?;
    assert!(matches!(started, workflow::Started::New(_)), "{started:?}");
    workflows.assert_started_times::<ChainWorkflow>(1);
    Ok(())
}

// ------------------------------------------------------------------ stored rows

async fn stored_text() -> laravel::Result<String> {
    let mut text = String::new();
    for row in laravel::db::query!("SELECT input, output, error FROM workflow_runs")
        .select()
        .await?
    {
        for column in ["input", "output", "error"] {
            text.push_str(&row.try_get::<Option<String>>(column)?.unwrap_or_default());
        }
    }
    for row in laravel::db::query!("SELECT name, output, error FROM workflow_steps")
        .select()
        .await?
    {
        for column in ["output", "error"] {
            text.push_str(&row.try_get::<Option<String>>(column)?.unwrap_or_default());
        }
    }
    Ok(text)
}

/// The real rows of Laravel's database workflow store hold no secret: the input, every step's
/// output, the run's output and the stored errors (ADR 0002 D7).
#[laravel::test(app = stored)]
async fn stored_procedure_rows_hold_no_secret(app: Application) -> laravel::Result<()> {
    let failed = app.workflow(adapter::<FailingWorkflow>(order())).await;
    failed.assert_failed();
    let completed = app.workflow(adapter::<RetryingWorkflow>(order())).await;
    app.travel(1.minutes());
    completed.advance().await.assert_completed();

    let text = stored_text().await?;
    assert_ne!(text, "");
    assert!(!text.contains(SECRET), "{text}");
    assert!(text.contains("$cerebra_sensitive"), "encrypted, not dropped: {text}");
    assert!(text.contains("token [redacted] was rejected"), "{text}");
    let error = laravel::db::query!("SELECT error FROM workflow_runs WHERE error IS NOT NULL")
        .select()
        .await?;
    assert_eq!(error.len(), 1);
    Ok(())
}

// ------------------------------------------------------------------ a real worker

/// The database of the crash-and-resume test, which two applications share. The first one owns
/// the file, which is deleted when it is dropped at the end of the test.
static RESUME_URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn first_process() -> Application {
    let file = database::TempDatabase::new("durable");
    RESUME_URL.set(file.url()).expect("one crash-and-resume test");
    database::owning(real(base()), file).create()
}

/// Crash and resume: a worker runs the first advance and the run sleeps; its wake-up job is
/// lost, as in a crash or a cleared queue. A second application on the same database (a new
/// process) recovers the run and finishes it from the store alone: the steps recorded before
/// the crash don't run again.
#[laravel::test(app = first_process)]
async fn a_run_resumes_in_a_new_process_after_its_job_is_lost(first: Application) -> laravel::Result<()> {
    first.command("migrate").await.assert_successful();
    let run_id = Resumable::start(order()).await?;
    first.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(deliveries().await?, ["reserve", "charge"]);
    let lost = laravel::db::query!("DELETE FROM jobs").delete().await?;
    assert_eq!(lost, 1, "the wake-up job");

    let second = real(base())
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", RESUME_URL.get().expect("the file")),
        ])
        .create();
    // The test clock is frozen: move the new process past the delay.
    second.travel(1.minutes());
    second.command("workflow:recover").await.assert_successful();
    second.command("queue:work --stop-when-empty").await.assert_successful();
    second
        .scope(async || {
            assert_eq!(deliveries().await?, ["reserve", "charge", "soon", "reserve"]);
            let info = workflow::find(run_id).await?.expect("the run");
            let payload = info.output::<Stored<Order>>()?.expect("an output").0;
            assert_eq!(payload.reserved, 2);
            assert_eq!(payload.keys.len(), 1);
            Ok::<_, laravel::Error>(())
        })
        .await?;
    drop(second);
    Ok(())
}
