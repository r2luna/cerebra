//! The `cerebra.procedure` span, in a test binary of its own.
//!
//! tracing caches per callsite, process-wide, whether any subscriber listens. Under `cargo test`
//! the other tests of a binary run on parallel threads and reach the span's callsite while only
//! Laravel's default subscriber exists, so a thread-local test subscriber can miss the span
//! (about 1 run in 20 when this test lived in `procedure.rs`). Alone in its binary, nothing races.

#![allow(
    clippy::unused_async,
    reason = "fixtures stand in for user code; actions are `async fn`"
)]

mod common;

use std::sync::{Arc, Mutex};

use cerebra::prelude::*;
use cerebra::{CurrentRun, current_run};
use laravel::testing::prelude::*;
use tracing_subscriber::layer::SubscriberExt as _;

#[derive(Debug, Default)]
pub struct Traced {
    pub seen: Vec<CurrentRun>,
    pub spans: Vec<Option<&'static str>>,
}

impl cerebra::Payload for Traced {}

#[cerebra::action]
pub async fn record_run(payload: &mut Traced) {
    payload.seen.extend(current_run());
    payload
        .spans
        .push(tracing::Span::current().metadata().map(tracing::Metadata::name));
}

#[cerebra::procedure]
pub struct Recorded;

impl Procedure for Recorded {
    type Payload = Traced;

    fn steps() -> Steps<Traced> {
        steps![record_run]
    }
}

/// Captures each new span's name and fields.
#[derive(Clone, Default)]
struct Spans(Arc<Mutex<Vec<(String, String)>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Spans {
    fn on_new_span(
        &self,
        attributes: &tracing::span::Attributes<'_>,
        _: &tracing::span::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                write!(self.0, "{}={value:?} ", field.name()).expect("writing to a String");
            }
        }
        let mut fields = Fields(String::new());
        attributes.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .push((attributes.metadata().name().to_owned(), fields.0));
    }
}

#[laravel::test(app = common::create)]
async fn steps_run_inside_a_procedure_span(_app: Application) -> laravel::Result<()> {
    let spans = Spans::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(spans.clone()));
    tracing::callsite::rebuild_interest_cache();
    let traced = Recorded::run(Traced::default()).await?;
    assert_eq!(
        traced.spans,
        [Some("cerebra.procedure")],
        "the step runs inside the span"
    );
    let expected = format!("procedure=\"{}\" run_id={} ", Recorded::NAME, traced.seen[0].run_id);
    let recorded = spans.0.lock().unwrap();
    assert!(
        recorded
            .iter()
            .any(|(name, fields)| name == "cerebra.procedure" && *fields == expected),
        "{recorded:?}"
    );
    Ok(())
}

/// Captures each event's fields, formatted as `tracing` formats them.
#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Events {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                write!(self.0, "{}={value:?} ", field.name()).expect("writing to a String");
            }
        }
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

/// A payload logged through `tracing`, as a `Debug` or `Display` field, carries none of its
/// secrets: the log line is the same for any secrets of the same shape (ADR 0012 D1).
#[test]
fn traced_payloads_never_depend_on_secrets() {
    use common::arbitrary::{account, config, plain, secret_pair};
    use proptest::strategy::Strategy as _;

    let events = Events::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(events.clone()));
    tracing::callsite::rebuild_interest_cache();
    let mut runner = proptest::test_runner::TestRunner::new(config(128));
    let strategy = (plain(), secret_pair()).prop_map(|(plain, (first, second))| (plain, first, second));
    let result = runner.run(&strategy, |(plain, first, second)| {
        let lines: Vec<String> = [account(&plain, &first), account(&plain, &second)]
            .iter()
            .map(|account| {
                events.0.lock().unwrap().clear();
                tracing::info!(
                    payload = ?account,
                    password = %account.password,
                    pin = %account.pin,
                    tokens = ?account.tokens,
                    "a payload"
                );
                events.0.lock().unwrap().join("|")
            })
            .collect();
        proptest::prop_assert!(!lines[0].is_empty(), "the event was captured");
        proptest::prop_assert_eq!(&lines[0], &lines[1]);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
}
