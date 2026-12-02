//! Actions on their own, ported from PHP Brain's `tests/Feature/ActionTest.php`.
//!
//! Not ported here: `runIn`/`#[OnQueue]`/`ShouldQueue` and the queue middleware are
//! Phase 3; `@property-read` keys, `__get`/`__set`, `toArray` and payload standardisation
//! are replaced by typed payload fields, which the compiler checks.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::unused_async,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]

mod common;

use cerebra::events::{ActionError, ActionProcessed, ActionProcessing, ActionSkipped};
use cerebra::prelude::*;
use cerebra::{Error, StepKind};
use laravel::event;
use laravel::testing::prelude::*;
use laravel::validation::Validate;

#[derive(Debug, Clone, serde::Serialize, Validate, cerebra::Payload)]
pub struct Person {
    #[validate(required)]
    pub name: String,
    #[validate(min_value(18))]
    pub age: i64,
    pub greeted: bool,
}

fn person(name: &str, age: i64) -> Person {
    Person {
        name: name.into(),
        age,
        greeted: false,
    }
}

fn is_named_john(person: &Person) -> bool {
    person.name.starts_with("John")
}

#[cerebra::action(run_if = is_named_john)]
pub async fn greet(payload: &mut Person) -> laravel::Result<Flow> {
    payload.greeted = true;
    Ok(Flow::Continue)
}

#[cerebra::action]
pub async fn stop(_payload: &mut Person) -> Flow {
    Flow::Cancel
}

#[cerebra::action]
pub async fn rename(payload: &mut Person) {
    payload.name = "John Doe".into();
}

#[cerebra::action]
pub(crate) async fn inspect(payload: &Person) -> laravel::Result<()> {
    assert_eq!(payload.name, "John Doe");
    Ok(())
}

#[cerebra::action]
pub async fn explode(_payload: &mut Person) -> Result<(), std::io::Error> {
    Err(std::io::Error::other("boom"))
}

/// "should run synchronously using the static run method" and "fires Processed event".
#[laravel::test(app = common::create)]
async fn an_action_runs_on_its_own(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut payload = person("John Doe", 30);
    assert_eq!(greet::run(&mut payload).await?, Flow::Continue);
    assert!(payload.greeted);
    events.assert_dispatched_where::<ActionProcessing>(|event| {
        event.action == greet::NAME && event.procedure.is_none() && event.run_id.is_none()
    });
    events.assert_dispatched_times::<ActionProcessed>(1);
    Ok(())
}

/// "should add cancelProcedure to the payload when cancelProcedure method is called".
#[laravel::test(app = common::create)]
async fn an_action_can_ask_to_cancel(_app: Application) -> laravel::Result<()> {
    assert_eq!(stop::run(&mut person("Jane", 30)).await?, Flow::Cancel);
    Ok(())
}

/// "should be able to set any property in the payload" (`__set`) and read it (`__get`).
#[laravel::test(app = common::create)]
async fn actions_write_and_read_payload_fields(_app: Application) -> laravel::Result<()> {
    let mut payload = person("Jane", 30);
    rename::run(&mut payload).await?;
    inspect::run(&mut payload).await?;
    assert_eq!(payload.name, "John Doe");
    Ok(())
}

/// "should be able to conditionally run outside a procedure".
#[laravel::test(app = common::create)]
async fn run_if_applies_to_standalone_actions(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut payload = person("Jane", 30);
    assert_eq!(greet::run(&mut payload).await?, Flow::Continue);
    assert!(!payload.greeted);
    events.assert_dispatched_where::<ActionSkipped>(|event| event.action == greet::NAME);
    events.assert_not_dispatched::<ActionProcessing>();
    Ok(())
}

/// "should return true by default when runIf is called directly on action".
#[laravel::test]
fn run_if_is_optional() {
    assert!(!rename::step().is_conditional());
    assert!(greet::step().is_conditional());
    assert_eq!(greet::step().kind(), StepKind::Action);
}

/// "should be able to pass rules to the action to be validated using Validator facade".
#[laravel::test(app = common::create)]
async fn the_payload_is_validated_before_the_action(_app: Application) -> laravel::Result<()> {
    rename::run(&mut person("John Doe", 30)).await?;

    for (payload, field) in [(person("", 30), "name"), (person("Jane", 12), "age")] {
        let mut payload = payload;
        let error = rename::run(&mut payload).await.expect_err("the payload is invalid");
        let Some(Error::InvalidPayload { target, errors, .. }) = error.downcast_ref::<Error>() else {
            panic!("expected InvalidPayload, got {error}");
        };
        assert_eq!(*target, rename::NAME);
        assert!(errors.errors().contains_key(field), "{field}: {errors:?}");
        assert_ne!(payload.name, "John Doe", "the action didn't run");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_failing_action_emits_an_error_event(_app: Application) {
    let events = event::fake();
    let error = explode::run(&mut person("John", 30))
        .await
        .expect_err("the action fails");
    assert!(error.is::<std::io::Error>());
    assert_eq!(error.status().as_u16(), 500, "not mistaken for a Cerebra error");
    events.assert_dispatched_where::<ActionError>(|event| event.action == explode::NAME && event.status == 500);
    events.assert_not_dispatched::<ActionProcessed>();
}

#[laravel::test]
fn actions_are_registered() {
    let actions = cerebra::registry::actions();
    let greet = actions
        .iter()
        .find(|info| info.path == greet::NAME)
        .expect("registered");
    assert_eq!(greet.name, "greet");
    assert_eq!(greet.path, "action::greet");
    assert_eq!((greet.payload)(), "action::Person");
    assert!(greet.conditional);
    assert_eq!(greet.services, [] as [&str; 0]);
    assert!(actions.iter().any(|info| info.path == inspect::NAME));
}
