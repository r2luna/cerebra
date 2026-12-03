//! Data-quality tests (ADR 0012 D4): validation at every entry point, decoding at the
//! boundaries (`cerebra:run`, the queue), the all-or-nothing of a sync procedure, exactly-once
//! side effects of a durable one, and payloads that survive storage unchanged.
//!
//! Async properties draw their cases from proptest strategies with a deterministic RNG
//! (`samples`): no shrinking, but the same cases on every run, so a failure reproduces.

#![allow(
    clippy::unused_async,
    clippy::missing_errors_doc,
    reason = "fixtures stand in for user code"
)]

mod common;

use std::collections::BTreeSet;

use cerebra::events::ActionProcessing;
use cerebra::prelude::*;
use cerebra::{Error, SensitiveString, Stored};
use common::arbitrary::{Account, any_account};
use laravel::testing::prelude::*;
use proptest::prelude::*;
use proptest::strategy::ValueTree as _;
use proptest::test_runner::TestRunner;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// `count` values of `strategy`, the same on every run.
fn samples<S: Strategy>(strategy: S, count: usize) -> Vec<S::Value> {
    let mut runner = TestRunner::deterministic();
    (0..count)
        .map(|_| strategy.new_tree(&mut runner).expect("a value").current())
        .collect()
}

/// The jobs, workflow and effects tables; `migrations!` may only be expanded once per crate.
fn quality_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/quality")
}

fn configure(envs: &[(&'static str, &'static str)]) -> laravel::foundation::ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_envs(envs.iter().copied())
        .with_migrations(quality_migrations())
        .with_providers(|providers| {
            providers.add(cerebra::CerebraServiceProvider);
        })
        .refresh_database()
}

/// Laravel's test defaults: the `sync` queue and the memory workflow store.
fn app() -> Application {
    configure(&[]).create()
}

/// The `database` queue and workflow store, so the test reads the rows they write.
fn stored() -> Application {
    configure(&[("QUEUE_CONNECTION", "database"), ("WORKFLOW_STORE", "database")]).create()
}

// ================================================================== validation

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Order {
    #[validate(required, email)]
    pub email: String,
    #[validate(min_length(3), max_length(12))]
    pub code: String,
    #[validate(min_value(1), max_value(99))]
    pub quantity: i64,
    #[validate(one_of("small", "large"))]
    pub size: String,
    #[validate(min_length(8))]
    pub card: SensitiveString,
    #[serde(default)]
    pub ran: Vec<String>,
}

#[cerebra::action]
pub async fn mark(order: &mut Order) {
    order.ran.push("mark".into());
}

#[cerebra::action(queued)]
pub async fn ship(_order: &Order) {}

#[cerebra::procedure]
pub struct Place;

impl Procedure for Place {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mark]
    }
}

#[cerebra::procedure(queued)]
pub struct PlaceLater;

impl Procedure for PlaceLater {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mark]
    }
}

#[cerebra::procedure(durable, name = "quality.place")]
pub struct PlaceDurably;

impl Procedure for PlaceDurably {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![mark]
    }
}

/// Which fields of an order are broken, and how.
#[derive(Debug, Clone)]
struct Broken {
    email: Option<&'static str>,
    code: Option<&'static str>,
    quantity: Option<i64>,
    size: Option<&'static str>,
    card: Option<&'static str>,
}

impl Broken {
    fn order(&self) -> Order {
        Order {
            email: self.email.unwrap_or("john@example.com").into(),
            code: self.code.unwrap_or("abcd").into(),
            quantity: self.quantity.unwrap_or(5),
            size: self.size.unwrap_or("small").into(),
            card: self.card.unwrap_or("4111111111111111").into(),
            ran: Vec::new(),
        }
    }

    fn fields(&self) -> BTreeSet<String> {
        [
            ("email", self.email.is_some()),
            ("code", self.code.is_some()),
            ("quantity", self.quantity.is_some()),
            ("size", self.size.is_some()),
            ("card", self.card.is_some()),
        ]
        .into_iter()
        .filter(|(_, broken)| *broken)
        .map(|(name, _)| name.to_owned())
        .collect()
    }
}

/// Broken values for each field. An empty `code` or `size` isn't broken: as in Laravel, a rule
/// other than `required` skips an empty value (ADR 0012 D4).
fn broken() -> impl Strategy<Value = Broken> {
    (
        prop::option::of(prop::sample::select(vec!["", "not-an-email", "john@", "@example.com"])),
        prop::option::of(prop::sample::select(vec!["ab", "abcdefghijklm"])),
        prop::option::of(prop::sample::select(vec![0_i64, -5, 100, i64::MAX])),
        prop::option::of(prop::sample::select(vec!["medium", "SMALL", "small "])),
        prop::option::of(prop::sample::select(vec!["zqxjzq", "zq", "qzxjqzx"])),
    )
        .prop_map(|(email, code, quantity, size, card)| Broken {
            email,
            code,
            quantity,
            size,
            card,
        })
}

/// The fields `error` rejected, after checking it is an `InvalidPayload` that quotes no card.
fn rejected(error: &laravel::Error, card: &str, entry: &str) -> BTreeSet<String> {
    assert_eq!(error.status().as_u16(), 422, "{entry}: {error}");
    let Some(Error::InvalidPayload { errors, .. }) = error.downcast_ref::<Error>() else {
        panic!("{entry}: expected InvalidPayload, got {error:#}");
    };
    let text = format!("{error:#} {errors:?}");
    assert!(!text.contains(card), "{entry} quoted the card: {text}");
    errors.errors().keys().map(ToString::to_string).collect()
}

/// Every way into Cerebra validates the same way: an order with any set of broken fields is
/// rejected with exactly those fields, before anything runs or is sent; a valid one passes.
#[laravel::test(app = app)]
async fn every_entry_point_rejects_exactly_the_broken_fields(_app: Application) -> laravel::Result<()> {
    let runner = cerebra::registry::procedures()
        .into_iter()
        .find(|info| info.path == "data_quality::Place")
        .and_then(|info| (info.runner)())
        .expect("Place runs from JSON");
    for case in samples(broken(), 96) {
        let order = case.order();
        let card = order.card.expose().to_owned();
        let expected = case.fields();
        let events = laravel::event::fake().only::<ActionProcessing>();
        let queue = laravel::queue::fake();
        let workflows = laravel::workflow::fake();
        let input = json!({
            "email": order.email, "code": order.code, "quantity": order.quantity,
            "size": order.size, "card": card,
        });
        let outcomes: Vec<(&str, laravel::Result<()>)> = vec![
            ("run", Place::run(order.clone()).await.map(drop)),
            ("action", mark::run(&mut order.clone()).await.map(drop)),
            ("dispatch", ship::dispatch(order.clone()).await.map(drop)),
            ("queued procedure", PlaceLater::dispatch(order.clone()).await.map(drop)),
            ("durable", PlaceDurably::start(order.clone()).await.map(drop)),
            ("cerebra:run", runner.run(input).await.map(drop)),
        ];
        let mut messages = BTreeSet::new();
        for (entry, outcome) in outcomes {
            match outcome {
                Ok(()) => assert!(expected.is_empty(), "{entry} accepted {case:?}"),
                // `cerebra:run` hands back a redacted copy of the error (ADR 0002 D7): the same
                // message and status, not the typed error.
                Err(error) if entry == "cerebra:run" => {
                    assert_eq!(error.status().as_u16(), 422, "{error:#}");
                    assert!(!format!("{error:#}").contains(&card), "{error:#}");
                    messages.insert(error.to_string());
                }
                Err(error) => {
                    assert_eq!(rejected(&error, &card, entry), expected, "{entry}: {case:?}");
                    messages.insert(error.to_string().replace("data_quality::mark", "data_quality::Place"));
                }
            }
        }
        // One message for every entry point, naming the target each was given to.
        let targets = ["Place", "PlaceLater", "PlaceDurably", "quality.place", "ship"];
        let normalized: BTreeSet<String> = messages
            .iter()
            .map(|message| {
                targets.iter().fold(message.clone(), |message, target| {
                    message
                        .replace(&format!("`data_quality::{target}`"), "`target`")
                        .replace(&format!("`{target}`"), "`target`")
                })
            })
            .collect();
        assert!(normalized.len() <= 1, "{normalized:?}");
        if expected.is_empty() {
            queue.assert_pushed_times::<ship::Job>(1);
        } else {
            events.assert_nothing_dispatched();
            queue.assert_nothing_pushed();
            workflows.assert_nothing_started();
        }
    }
    Ok(())
}

// ================================================================== boundaries

/// `cerebra:run`'s input and a queued job's stored payload decode strictly: no coercion between
/// types, a missing field is named, and a wrong value is never quoted. An unknown field is
/// ignored, as serde does by default, so a job queued by a newer deploy still restores.
#[laravel::test(app = app)]
async fn boundaries_decode_strictly_and_quote_no_value(_app: Application) -> laravel::Result<()> {
    let runner = cerebra::registry::procedures()
        .into_iter()
        .find(|info| info.path == "data_quality::Place")
        .and_then(|info| (info.runner)())
        .expect("Place runs from JSON");
    let valid = json!({
        "email": "john@example.com", "code": "abcd", "quantity": 5, "size": "small",
        "card": "4111111111111111",
    });
    let with = |key: &str, value: Value| {
        let mut input = valid.clone();
        input[key] = value;
        input
    };

    let mut unknown = valid.clone();
    unknown["coupon"] = json!("SPRING");
    assert_eq!(runner.run(unknown).await?["ran"], json!(["mark"]));

    for (input, expected) in [
        (with("quantity", json!("5")), "a value has the wrong type"),
        (with("quantity", json!(5.0)), "a value has the wrong type"),
        (with("quantity", json!(1e30)), "a value has the wrong type"),
        (with("quantity", json!(true)), "a value has the wrong type"),
        (with("quantity", Value::Null), "a value has the wrong type"),
        (with("email", json!(42)), "a value has the wrong type"),
        (
            with("card", json!(4_111_111_111_111_111_u64)),
            "a value has the wrong type",
        ),
        (with("card", json!(["4111111111111111"])), "a value has the wrong type"),
        (json!({ "email": "john@example.com" }), "missing field `code`"),
        (json!("4111111111111111"), "a value has the wrong type"),
        (json!([]), "a value has the wrong type"),
    ] {
        let error = runner.run(input.clone()).await.expect_err("refused");
        let text = format!("{error:#}");
        assert_eq!(error.status().as_u16(), 422, "{input}: {text}");
        assert!(text.contains(expected), "{input}: {text}");
        assert!(!text.contains("4111111111111111"), "{input} quoted the card: {text}");
        assert!(!text.contains("john@example.com"), "{input} quoted a value: {text}");
    }

    // A queued job's payload: an unknown field is ignored, a missing one fails without a value.
    let mut stored = serde_json::to_value(Stored(Broken::order(&valid_case())))?;
    stored["coupon"] = json!("SPRING");
    assert_eq!(
        serde_json::from_value::<Stored<Order>>(stored.clone())?.0,
        valid_case().order()
    );
    stored.as_object_mut().expect("an object").remove("size");
    let error = serde_json::from_value::<Stored<Order>>(stored)
        .expect_err("a missing field")
        .to_string();
    assert!(error.contains("couldn't be restored"), "{error}");
    assert!(
        !error.contains("4111111111111111") && !error.contains("john@"),
        "{error}"
    );
    Ok(())
}

fn valid_case() -> Broken {
    Broken {
        email: None,
        code: None,
        quantity: None,
        size: None,
        card: None,
    }
}

// ================================================================== atomicity

/// A batch of writes, with a random failure point.
#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Batch {
    pub case: i64,
    /// The step that fails, by number; `None`: none does.
    pub fail_at: Option<u8>,
    /// Steps whose `run_if` is false.
    pub skip: Vec<u8>,
    /// Whether the after-commit work fails.
    pub after_commit_fails: bool,
    #[serde(default)]
    pub done: Vec<u8>,
}

async fn write(batch: &mut Batch, step: u8) -> laravel::Result<()> {
    let (case, name) = (batch.case, step.to_string());
    laravel::db::query!("INSERT INTO effects (case_id, step) VALUES ({case}, {name})")
        .insert()
        .await?;
    batch.done.push(step);
    if batch.fail_at == Some(step) {
        return Err(laravel::abort_with(500, "the step failed after its write"));
    }
    Ok(())
}

#[cerebra::action]
pub async fn write_0(batch: &mut Batch) -> laravel::Result<()> {
    write(batch, 0).await
}

#[cerebra::action]
pub async fn write_1(batch: &mut Batch) -> laravel::Result<()> {
    write(batch, 1).await
}

#[cerebra::action]
pub async fn write_2(batch: &mut Batch) -> laravel::Result<()> {
    write(batch, 2).await
}

#[cerebra::action]
pub async fn write_3(batch: &mut Batch) -> laravel::Result<()> {
    write(batch, 3).await
}

#[cerebra::action]
pub async fn write_4(batch: &mut Batch) -> laravel::Result<()> {
    write(batch, 4).await
}

#[cerebra::action(queued)]
pub async fn announce(_batch: &Batch) {}

/// Registers after-commit work, which fails when the batch says so.
#[cerebra::action]
pub async fn follow_up(batch: &mut Batch) -> laravel::Result<()> {
    let fails = batch.after_commit_fails;
    laravel::db::after_commit(async move || {
        if fails {
            Err(laravel::Error::msg("the follow-up failed"))
        } else {
            Ok(())
        }
    })
    .await
}

/// Steps 2 and 3, in a savepoint of their own.
#[cerebra::procedure]
pub struct Inner;

impl Procedure for Inner {
    type Payload = Batch;

    fn steps() -> Steps<Batch> {
        steps![write_2, write_3.run_if(|batch: &Batch| !batch.skip.contains(&3))]
    }
}

#[cerebra::procedure]
pub struct Writes;

impl Procedure for Writes {
    type Payload = Batch;

    fn steps() -> Steps<Batch> {
        steps![
            write_0,
            write_1.run_if(|batch: &Batch| !batch.skip.contains(&1)),
            announce,
            Inner,
            write_4.run_if(|batch: &Batch| !batch.skip.contains(&4)),
            follow_up,
        ]
    }
}

async fn effects(case: i64) -> laravel::Result<Vec<String>> {
    laravel::db::query!("SELECT step FROM effects WHERE case_id = {case} ORDER BY id")
        .select_as::<String>()
        .await
}

async fn jobs() -> laravel::Result<i64> {
    Ok(laravel::db::query!("SELECT COUNT(*) FROM jobs")
        .scalar::<i64>()
        .await?
        .unwrap_or(0))
}

/// For random skips and failure points, including inside a nested procedure and after the
/// commit, a sync procedure's writes are all kept or none is, and its queued job is pushed
/// only when its data was committed.
#[laravel::test(app = stored)]
async fn a_sync_procedure_commits_everything_or_nothing(_app: Application) -> laravel::Result<()> {
    let strategy = (
        prop::option::of(0..6u8),
        prop::collection::vec(prop::sample::select(vec![1_u8, 3, 4]), 0..3),
        any::<bool>(),
    );
    for (case, (fail_at, skip, after_commit_fails)) in (1..).zip(samples(strategy, 96)) {
        let jobs_before = jobs().await?;
        let batch = Batch {
            case,
            fail_at,
            skip: skip.clone(),
            after_commit_fails,
            done: Vec::new(),
        };
        let ran: Vec<u8> = [0_u8, 1, 2, 3, 4]
            .into_iter()
            .filter(|step| !skip.contains(step))
            .collect();
        let failing = fail_at.filter(|step| ran.contains(step));
        let result = Writes::run(batch).await;
        let written = effects(case).await?;
        let pushed = jobs().await? - jobs_before;
        if failing.is_some() {
            assert!(result.is_err(), "case {case}");
            assert!(written.is_empty(), "case {case}: a failed run kept {written:?}");
            assert_eq!(pushed, 0, "case {case}: a rolled-back run pushed a job");
            continue;
        }
        let expected: Vec<String> = ran.iter().map(ToString::to_string).collect();
        assert_eq!(
            written, expected,
            "case {case}: a committed run kept only part of its writes"
        );
        if after_commit_fails {
            let error = result.expect_err("the follow-up failed");
            assert!(
                error.downcast_ref::<laravel::db::AfterCommitError>().is_some(),
                "{error:#}"
            );
            assert!(pushed <= 1, "case {case}");
        } else {
            assert_eq!(result?.done, ran, "case {case}");
            assert_eq!(pushed, 1, "case {case}: a committed run's job wasn't pushed");
        }
    }
    Ok(())
}

// ================================================================== durable exactly-once

/// A ledger: three entries, each failing a planned number of tries, one maybe failing until an
/// outage is over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Ledger {
    pub case: i64,
    /// For each entry, how many of its tries fail (fewer than its 3 tries).
    pub fails: Vec<u32>,
    #[serde(default)]
    pub entries: Vec<String>,
}

/// An external service, outside every transaction, that deduplicates by idempotency key, as a
/// payment gateway does: for each case and step, the keys it was called with. A failed try
/// doesn't undo a call, so only a stable step key keeps the effect to one.
static GATEWAY: std::sync::Mutex<std::collections::BTreeMap<(i64, String), BTreeSet<String>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The distinct effects the gateway recorded for `case`, by step.
fn gateway_effects(case: i64) -> Vec<(String, usize)> {
    GATEWAY
        .lock()
        .unwrap()
        .iter()
        .filter(|((recorded, _), _)| *recorded == case)
        .map(|((_, step), keys)| (step.clone(), keys.len()))
        .collect()
}

/// One entry: calls the gateway with the step's idempotency key, then fails as many tries as
/// planned, or while an outage lasts.
async fn entry(ledger: &mut Ledger, index: usize) -> laravel::Result<()> {
    let name = format!("entry_{index}");
    let case = ledger.case;
    if let Some(key) = cerebra::current_run().and_then(|run| run.step_key) {
        let down = laravel::db::query!("SELECT COUNT(*) FROM outages WHERE case_id = {case} AND step = {name}")
            .scalar::<i64>()
            .await?
            .unwrap_or(0);
        GATEWAY
            .lock()
            .unwrap()
            .entry((case, name.clone()))
            .or_default()
            .insert(key);
        if down > 0 {
            return Err(laravel::abort_with(503, "an outage, after the call"));
        }
        if laravel::workflow::current_step().attempt() <= ledger.fails[index] {
            return Err(laravel::abort_with(503, "a planned failure, after the call"));
        }
    }
    ledger.entries.push(name);
    Ok(())
}

#[cerebra::action(tries = 3, backoff = [1.minutes()])]
pub async fn entry_0(ledger: &mut Ledger) -> laravel::Result<()> {
    entry(ledger, 0).await
}

#[cerebra::action(tries = 3, backoff = [1.minutes()])]
pub async fn entry_1(ledger: &mut Ledger) -> laravel::Result<()> {
    entry(ledger, 1).await
}

#[cerebra::action(tries = 3, backoff = [1.minutes()])]
pub async fn entry_2(ledger: &mut Ledger) -> laravel::Result<()> {
    entry(ledger, 2).await
}

#[cerebra::procedure(durable, name = "quality.ledger")]
pub struct Book;

impl Procedure for Book {
    type Payload = Ledger;

    fn steps() -> Steps<Ledger> {
        steps![entry_0, entry_1, entry_2]
    }
}

/// The same steps, run now.
#[cerebra::procedure]
pub struct BookNow;

impl Procedure for BookNow {
    type Payload = Ledger;

    fn steps() -> Steps<Ledger> {
        steps![entry_0, entry_1, entry_2]
    }
}

/// For random failure schedules, and an outage that fails a run until it is over and the run
/// is retried with `workflow:retry`, each external side effect of a durable run happens once
/// (its step key is the same on every try and after the retry), and the final payload is the
/// payload a sync run of the same steps leaves.
#[laravel::test(app = app)]
async fn durable_side_effects_happen_exactly_once(app: Application) -> laravel::Result<()> {
    let strategy = (prop::collection::vec(0..3u32, 3), prop::option::of(0..3usize));
    for (case, (fails, outage)) in (1..).zip(samples(strategy, 32)) {
        if let Some(step) = outage {
            let name = format!("entry_{step}");
            laravel::db::query!("INSERT INTO outages (case_id, step) VALUES ({case}, {name})")
                .insert()
                .await?;
        }
        let ledger = Ledger {
            case,
            fails: fails.clone(),
            entries: Vec::new(),
        };
        let run = app
            .workflow(BookWorkflow {
                payload: Stored(ledger.clone()),
            })
            .await;
        let mut retried = false;
        for _ in 0..20 {
            match run.info().expect("the run").status() {
                laravel::workflow::Status::Completed => break,
                laravel::workflow::Status::Failed => {
                    assert!(outage.is_some() && !retried, "case {case}: an unplanned failure");
                    laravel::db::query!("DELETE FROM outages WHERE case_id = {case}")
                        .delete()
                        .await?;
                    app.command(&format!("workflow:retry {}", run.id()))
                        .await
                        .assert_successful();
                    retried = true;
                }
                _ => {
                    app.travel(1.minutes());
                }
            }
            run.advance().await;
        }
        run.assert_completed();
        assert_eq!(
            gateway_effects(case),
            [
                ("entry_0".to_owned(), 1),
                ("entry_1".to_owned(), 1),
                ("entry_2".to_owned(), 1)
            ],
            "case {case}: {fails:?} {outage:?}"
        );
        let output = run
            .info()
            .expect("the run")
            .output::<Stored<Ledger>>()?
            .expect("an output")
            .0;
        let sync = BookNow::run(ledger).await?;
        assert_eq!(output, sync, "case {case}");
    }
    Ok(())
}

// ================================================================== round trips

#[cerebra::action(queued)]
pub async fn keep(_account: &Account) {}

#[cerebra::action]
pub async fn touch(_account: &mut Account) {}

#[cerebra::procedure(durable, name = "quality.round_trip")]
pub struct RoundTrip;

impl Procedure for RoundTrip {
    type Payload = Account;

    fn steps() -> Steps<Account> {
        steps![touch]
    }
}

/// Generated payloads (nested payloads, options, lists, enums, hostile strings) survive the
/// queue and the durable store unchanged: restored from the real `jobs`, `workflow_runs` and
/// `workflow_steps` rows, they equal what was sent.
#[laravel::test(app = stored)]
async fn payloads_survive_the_queue_and_the_durable_store(app: Application) -> laravel::Result<()> {
    for account in samples(any_account(), 32) {
        laravel::db::query!("DELETE FROM jobs").delete().await?;
        keep::dispatch(account.clone()).await?.expect("queued");
        let payload = laravel::db::query!("SELECT payload FROM jobs")
            .scalar::<String>()
            .await?
            .expect("a job");
        let job: Value = serde_json::from_str(&payload)?;
        let restored: Stored<Account> = serde_json::from_value(job["data"]["payload"].clone())?;
        assert_eq!(restored.0, account);

        let run = app
            .workflow(RoundTripWorkflow {
                payload: Stored(account.clone()),
            })
            .await;
        run.assert_completed();
        let id = run.id().to_string();
        let input = laravel::db::query!("SELECT input FROM workflow_runs WHERE id = {id}")
            .scalar::<String>()
            .await?
            .expect("the run's input");
        let input: Value = serde_json::from_str(&input)?;
        let restored: Stored<Account> = serde_json::from_value(input["payload"].clone())?;
        assert_eq!(restored.0, account);
        let outputs = laravel::db::query!(
            "SELECT output FROM workflow_steps WHERE run_id = {id} AND output IS NOT NULL AND name = 'data_quality::touch'"
        )
        .select_as::<String>()
        .await?;
        assert_eq!(outputs.len(), 1, "{outputs:?}");
        // A step records `{"payload": <Stored<P>>, "cancelled": ..}`.
        let recorded: Value = serde_json::from_str(&outputs[0])?;
        let restored: Stored<Account> = serde_json::from_value(recorded["payload"].clone())?;
        assert_eq!(restored.0, account);
        let output = run
            .info()
            .expect("the run")
            .output::<Stored<Account>>()?
            .expect("an output");
        assert_eq!(output.0, account);
    }
    Ok(())
}
