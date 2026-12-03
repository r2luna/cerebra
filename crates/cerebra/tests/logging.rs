//! The log listeners (ADR 0006 D3), ported from PHP Brain's `BrainServiceProviderTest.php`
//! ("make sure the LogEventListener works", "if config brain log is (not) enabled …").
//!
//! One test, in a test binary of its own: `tracing` caches per callsite, process-wide, whether
//! a subscriber listens, so a capturing subscriber in a binary whose other tests run on
//! parallel threads can miss lines (see `tests/tracing.rs`).

#![allow(
    clippy::unused_async,
    clippy::missing_errors_doc,
    reason = "fixtures stand in for user code"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

mod common;

use std::sync::{Arc, Mutex};

use cerebra::SensitiveString;
use cerebra::prelude::*;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use tracing_subscriber::layer::SubscriberExt as _;

const SECRET: &str = "synthetic-log-token";

#[derive(Clone, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Order {
    pub email: String,
    #[sensitive]
    pub token: SensitiveString,
    pub cancel: bool,
}

fn order(cancel: bool) -> Order {
    Order {
        email: "john@example.com".into(),
        token: SECRET.into(),
        cancel,
    }
}

#[cerebra::action]
pub async fn reserve(_order: &mut Order) {}

fn never(_order: &Order) -> bool {
    false
}

#[cerebra::action(run_if = never)]
pub async fn skipped(_order: &mut Order) {}

#[cerebra::action(queued)]
pub async fn notify(_order: &Order) {}

#[cerebra::action]
pub async fn cancel(order: &mut Order) -> Flow {
    if order.cancel { Flow::Cancel } else { Flow::Continue }
}

#[cerebra::action]
pub async fn charge(order: &mut Order) -> laravel::Result<()> {
    Err(laravel::abort_with(
        402,
        format!("card {} declined", order.token.expose()),
    ))
}

#[cerebra::procedure]
pub struct Checkout;

impl Procedure for Checkout {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve, skipped, notify, cancel, charge]
    }
}

#[cerebra::procedure]
pub struct Inner;

impl Procedure for Inner {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![reserve]
    }
}

#[cerebra::procedure]
pub struct Parent;

impl Procedure for Parent {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![Inner]
    }
}

/// One captured event: its level, target, message and fields.
#[derive(Debug, Clone)]
struct Logged {
    level: tracing::Level,
    target: String,
    message: String,
    fields: Vec<(String, String)>,
}

impl Logged {
    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(field, _)| field == name)
            .map_or("", |(_, value)| value.as_str())
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Logged>>>);

impl Capture {
    fn cerebra(&self) -> Vec<Logged> {
        let logged = self.0.lock().unwrap();
        logged.iter().filter(|line| line.target == "cerebra").cloned().collect()
    }

    /// Check every record of the batch for the secret, then start a new batch. Every record,
    /// fields included, of every batch is checked, not only the last one.
    fn clear(&self) {
        let mut logged = self.0.lock().unwrap();
        let batch = format!("{logged:?}");
        assert!(!batch.contains(SECRET), "a plaintext secret was logged: {batch}");
        logged.clear();
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Capture {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Fields(Vec<(String, String)>);
        impl tracing::field::Visit for Fields {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.push((field.name().to_owned(), value.to_owned()));
            }

            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push((field.name().to_owned(), format!("{value:?}")));
            }
        }
        let mut fields = Fields(Vec::new());
        event.record(&mut fields);
        let message = fields
            .0
            .iter()
            .find(|(name, _)| name == "message")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        self.0.lock().unwrap().push(Logged {
            level: *event.metadata().level(),
            target: event.metadata().target().to_owned(),
            message,
            fields: fields.0,
        });
    }
}

fn logging() -> Application {
    common::configure().with_env("CEREBRA_LOG_ENABLED", "true").create()
}

fn event_name(line: &Logged) -> &str {
    line.message.rsplit("Event: ").next().unwrap_or_default()
}

#[allow(
    clippy::cognitive_complexity,
    reason = "one assertion per case: each `assert!` expands to a branch"
)]
#[laravel::test(app = logging)]
async fn lifecycle_events_are_logged_only_when_enabled(_app: Application) -> laravel::Result<()> {
    let capture = Capture::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(capture.clone()));
    tracing::callsite::rebuild_interest_cache();
    let _queue = laravel::queue::fake();

    // A run that cancels: every non-error event, at `info`.
    Checkout::run(order(true)).await?;
    let lines = capture.cerebra();
    let names: Vec<&str> = lines.iter().map(event_name).collect();
    assert_eq!(
        names,
        [
            "cerebra::events::ProcedureProcessing",
            "cerebra::events::ActionProcessing",
            "cerebra::events::ActionProcessed",
            "cerebra::events::ActionSkipped",
            "cerebra::events::ActionQueued",
            "cerebra::events::ActionProcessing",
            "cerebra::events::ActionProcessed",
            "cerebra::events::ActionCancelled",
            "cerebra::events::ProcedureProcessed",
        ]
    );
    let run_id = lines[0].field("run_id").to_owned();
    assert_eq!(run_id.len(), 36, "a UUID: {run_id}");
    for line in &lines {
        assert_eq!(line.level, tracing::Level::INFO, "{line:?}");
        assert_eq!(line.field("run_id"), run_id, "{line:?}");
        assert_eq!(line.field("procedure"), Checkout::NAME, "{line:?}");
        assert!(!line.field("timestamp").is_empty(), "{line:?}");
    }
    // Brain's message and context keys.
    assert_eq!(
        lines[0].message,
        format!("(id: {run_id}) Procedure Event: cerebra::events::ProcedureProcessing")
    );
    assert_eq!(
        lines[1].message,
        format!("(id: {run_id}) Action Event: cerebra::events::ActionProcessing")
    );
    assert_eq!(lines[1].field("action"), reserve::NAME);
    assert!(
        lines[1].field("payload").contains("\"token\":\"[redacted]\""),
        "{:?}",
        lines[1]
    );
    assert_eq!(lines[4].field("queue"), "", "the connection's default queue");
    assert_eq!(lines[7].field("action"), charge::NAME, "the next action was cancelled");

    // A failing run: `ActionError` and `ProcedureError` at `error`, redacted.
    capture.clear();
    assert!(Checkout::run(order(false)).await.is_err());
    let errors: Vec<Logged> = capture
        .cerebra()
        .into_iter()
        .filter(|line| line.level == tracing::Level::ERROR)
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(event_name(&errors[0]), "cerebra::events::ActionError");
    assert_eq!(errors[0].field("error"), "card [redacted] declined");
    assert_eq!(errors[0].field("status"), "402");
    assert_eq!(event_name(&errors[1]), "cerebra::events::ProcedureError");
    assert_eq!(errors[1].field("committed"), "false");
    assert_eq!(errors[1].field("error"), "card [redacted] declined");
    assert_eq!(errors[1].field("status"), "402");

    // A standalone action has no run: Brain's `(id: )`.
    capture.clear();
    reserve::run(&mut order(false)).await?;
    let lines = capture.cerebra();
    assert_eq!(
        lines[0].message,
        "(id: ) Action Event: cerebra::events::ActionProcessing"
    );
    assert_eq!(lines[0].field("procedure"), "");

    // A nested run names its parent run.
    capture.clear();
    Parent::run(order(false)).await?;
    let lines = capture.cerebra();
    let parent = lines
        .iter()
        .find(|line| line.field("procedure") == Parent::NAME)
        .unwrap();
    let nested = lines
        .iter()
        .find(|line| line.field("procedure") == Inner::NAME)
        .unwrap();
    assert_eq!(event_name(nested), "cerebra::events::ProcedureProcessing");
    assert_eq!(nested.field("parent_run_id"), parent.field("run_id"));
    assert_eq!(parent.field("parent_run_id"), "");

    // Logging off (the default): the listeners are registered, but write nothing.
    capture.clear();
    let quiet = common::create();
    quiet
        .scope(async || {
            Checkout::run(order(true)).await?;
            assert!(Checkout::run(order(false)).await.is_err());
            Ok::<_, laravel::Error>(())
        })
        .await?;
    assert_eq!(capture.cerebra().len(), 0, "{:?}", capture.cerebra());
    capture.clear();
    Ok(())
}
