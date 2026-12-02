//! Payload reuse across procedures (PLAN §7.4, ADR 0010 D4): one action written against a trait
//! serves several procedures with different payload types, the payloads implement the trait
//! with `#[payload(get = ..)]` and `#[payload(get_mut = ..)]`, and the action macro expands the
//! concrete wrappers (steps, jobs, durable steps, registry entries) per listed payload.

#![allow(
    clippy::missing_errors_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code"
)]

mod common;

use cerebra::SensitiveString;
use cerebra::prelude::*;
use laravel::queue::{self, Job as _};
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};

const SECRET: &str = "synthetic-reuse-card";

/// What the `charge` action needs of a payload.
pub trait HasCard {
    fn card(&self) -> &SensitiveString;
    fn charge_id_mut(&mut self) -> &mut Option<i64>;
}

/// A checkout: implements `HasCard` from its fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Checkout {
    pub email: String,
    #[payload(get = HasCard)]
    pub card: SensitiveString,
    #[payload(get_mut = HasCard)]
    pub charge_id: Option<i64>,
}

/// A renewal: another payload type, the same trait.
#[derive(Debug, Clone, Default, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Renewal {
    pub plan: String,
    #[payload(get = HasCard)]
    pub card: SensitiveString,
    #[payload(get_mut = HasCard)]
    pub charge_id: Option<i64>,
}

/// One action, written against the trait, for both payloads.
#[cerebra::action(payloads = [Checkout, Renewal])]
pub async fn charge(payload: &mut impl HasCard) -> laravel::Result<()> {
    let id = i64::try_from(payload.card().expose().len()).unwrap_or_default();
    *payload.charge_id_mut() = Some(id);
    Ok(())
}

/// A queued action, generic too, with a `failed` hook that is generic as well.
#[cerebra::action(queued, name = "reuse.receipt", payloads = [Checkout, Renewal], failed = receipt_failed)]
pub async fn receipt<P: HasCard>(payload: &P) -> laravel::Result<()> {
    if payload.card().expose().is_empty() {
        return Err(laravel::abort_with(422, "no card"));
    }
    Ok(())
}

pub async fn receipt_failed<P: HasCard>(_payload: &P, _failure: &cerebra::JobFailure) {}

#[cerebra::procedure]
pub struct CheckoutProcedure;

impl Procedure for CheckoutProcedure {
    type Payload = Checkout;

    fn steps() -> Steps<Checkout> {
        steps![charge, receipt]
    }
}

#[cerebra::procedure(durable, name = "reuse.renew")]
pub struct RenewProcedure;

impl Procedure for RenewProcedure {
    type Payload = Renewal;

    fn steps() -> Steps<Renewal> {
        steps![charge, receipt]
    }
}

fn checkout() -> Checkout {
    Checkout {
        email: "john@example.com".into(),
        card: SECRET.into(),
        charge_id: None,
    }
}

fn renewal() -> Renewal {
    Renewal {
        plan: "pro".into(),
        card: SECRET.into(),
        charge_id: None,
    }
}

/// The accessors the derive implements read and write the fields.
#[laravel::test]
fn the_derive_implements_the_accessors() {
    let mut payload = checkout();
    assert_eq!(payload.card().expose(), SECRET);
    *payload.charge_id_mut() = Some(7);
    assert_eq!(payload.charge_id, Some(7));
}

/// The same action runs in two procedures with different payloads: a plain one, and a durable
/// one, where it is a recorded step.
#[laravel::test(app = common::create)]
async fn one_action_serves_two_procedures(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let payload = CheckoutProcedure::run(checkout()).await?;
    assert_eq!(payload.charge_id, Some(20));
    queue.assert_pushed_times::<receipt::CheckoutJob>(1);
    queue.assert_not_pushed::<receipt::RenewalJob>();

    let run = app
        .workflow(RenewProcedureWorkflow {
            payload: cerebra::Stored(renewal()),
        })
        .await;
    run.assert_completed()
        .assert_step_ran(charge::NAME)
        .assert_step_ran(receipt::NAME);
    let output = run
        .info()
        .expect("the run")
        .output::<cerebra::Stored<Renewal>>()?
        .expect("an output")
        .0;
    assert_eq!(output.charge_id, Some(20));
    Ok(())
}

/// Run and dispatch on their own pick the payload's expansion; each payload has its own job,
/// with a name of its own.
#[laravel::test(app = common::create)]
async fn run_and_dispatch_pick_the_payload_s_expansion(_app: Application) -> laravel::Result<()> {
    let mut payload = renewal();
    charge::run(&mut payload).await?;
    assert_eq!(payload.charge_id, Some(20));

    let queue = queue::fake();
    receipt::dispatch(renewal()).await?.expect("queued");
    receipt::dispatch_with(checkout(), |options| options.on_queue("mail"))
        .await?
        .expect("queued");
    queue.assert_pushed_times::<receipt::RenewalJob>(1);
    queue.assert_pushed_where::<receipt::CheckoutJob>(|job| job.queue() == "mail");
    assert_eq!(receipt::CheckoutJob::NAME, "reuse.receipt<Checkout>");
    assert_eq!(receipt::RenewalJob::NAME, "reuse.receipt<Renewal>");
    Ok(())
}

/// A queued failure on a generic action is typed like any other. (`app.job` doesn't run the
/// `failed` hook; `tests/queue.rs` `a_generic_failed_hook_runs` runs it on a real worker.)
#[laravel::test(app = common::create)]
async fn a_generic_queued_action_fails_like_any_other(app: Application) {
    let result = app
        .job(receipt::RenewalJob {
            payload: cerebra::Stored(Renewal::default()),
            run: None,
        })
        .await;
    let failure = result.error().expect("no card");
    assert_eq!(
        failure
            .downcast_ref::<cerebra::JobFailure>()
            .map(|failure| failure.status),
        Some(422)
    );
}

/// The registry has one entry per payload: `charge<Checkout>` and `charge<Renewal>`, and
/// `cerebra:show` lists both.
#[laravel::test(app = common::create)]
async fn each_payload_is_registered(app: Application) {
    let actions = cerebra::registry::actions();
    let names: Vec<&str> = actions
        .iter()
        .filter(|action| action.path.contains("::charge<") || action.path.contains("::receipt<"))
        .map(|action| action.name)
        .collect();
    for expected in [
        "charge<Checkout>",
        "charge<Renewal>",
        "receipt<Checkout>",
        "receipt<Renewal>",
    ] {
        assert!(names.contains(&expected), "{expected}: {names:?}");
    }
    let shown = app.command("cerebra:show --actions").await.output().to_owned();
    assert!(shown.contains("ACTN  charge<Checkout>"), "{shown}");
    assert!(shown.contains("ACTN  receipt<Renewal>"), "{shown}");
}
