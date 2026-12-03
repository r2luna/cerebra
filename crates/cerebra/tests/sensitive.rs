//! Sensitive data, ported from PHP Brain's `tests/Feature/SensitiveTest.php` (ADR 0002).
//!
//! Brain test names are quoted in each doc comment. Not ported: the `Process`/`Task` variants
//! (deprecated, never ported) and the `Context::add('brain.sensitive_keys')` merge tests, whose
//! runtime key merging doesn't exist here: a procedure and its actions share one payload type, so
//! they share its keys by construction.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

mod common;

use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use cerebra::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, ProcedureError, ProcedureProcessed,
    ProcedureProcessing,
};
use cerebra::prelude::*;
use cerebra::{Error, REDACTED, Sensitive, SensitiveString, Stored};
use laravel::event;
use laravel::queue::{self, Queueable, job};
use laravel::testing::prelude::*;
use laravel::validation::Validate;
use laravel::workflow::{Run, workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// ------------------------------------------------------------------ fixtures

const PASSWORD: &str = "secret123";
const CARD: &str = "4111111111111111";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct SignUp {
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8))]
    pub password: SensitiveString,
    #[serde(default)]
    pub credit_card: Option<SensitiveString>,
    #[serde(default)]
    pub user_id: Option<i64>,
}

fn sign_up() -> SignUp {
    SignUp {
        email: "john@example.com".into(),
        password: PASSWORD.into(),
        credit_card: Some(SensitiveString::new(CARD)),
        user_id: None,
    }
}

/// Fails if any secret of [`sign_up`] or [`checkout`] appears in `text`.
#[track_caller]
fn assert_hidden(text: &str) {
    // Secrets that can't occur by chance in a UUID (hex) or a timestamp: a short one such as
    // `4242` once matched a run ID and failed this check about once in 40 runs.
    for secret in [
        PASSWORD,
        CARD,
        "new_password",
        "hunter22",
        "backup-code-1",
        "vault-pin-zz",
    ] {
        assert!(!text.contains(secret), "`{secret}` leaked: {text}");
    }
}

#[cerebra::action]
pub async fn create_user(payload: &mut SignUp) {
    payload.user_id = Some(1);
}

#[cerebra::action]
pub async fn change_password(payload: &mut SignUp) {
    payload.password = "new_password".into();
}

#[cerebra::action]
pub async fn leaky(payload: &mut SignUp) -> laravel::Result<()> {
    Err(laravel::abort_with(
        401,
        format!("Invalid credentials: {}", payload.password.expose()),
    ))
}

#[cerebra::action]
pub async fn cancelling(_payload: &mut SignUp) -> Flow {
    Flow::Cancel
}

#[cerebra::action(run_if = never)]
pub async fn conditional(_payload: &mut SignUp) {}

fn never(_: &SignUp) -> bool {
    false
}

macro_rules! sign_up_procedure {
    ($($name:ident => [$($step:tt)*];)*) => {$(
        #[cerebra::procedure]
        pub struct $name;

        impl Procedure for $name {
            type Payload = SignUp;

            fn steps() -> Steps<SignUp> {
                steps![$($step)*]
            }
        }
    )*};
}

sign_up_procedure! {
    Register => [create_user, change_password];
    Leaky => [leaky];
    CancelBeforeSecret => [cancelling, create_user];
    Child => [create_user, conditional];
    Parent => [Child];
}

/// Structured secrets: a generic `Sensitive<T>`, so the payload has no `Validate` rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub number: u64,
    pub cvv: String,
    pub active: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub name: String,
    pub password: SensitiveString,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Checkout {
    pub email: String,
    pub card: Sensitive<Card>,
    #[sensitive]
    pub pin: SensitiveString,
    pub user: User,
    #[sensitive]
    pub backup_codes: Vec<SensitiveString>,
}

fn checkout() -> Checkout {
    Checkout {
        email: "john@example.com".into(),
        card: Sensitive::new(Card {
            number: 4_111_111_111_111_111,
            cvv: "41".into(),
            active: true,
            note: String::new(),
        }),
        pin: "4111".into(),
        user: User {
            name: "John".into(),
            password: "hunter22".into(),
        },
        backup_codes: vec!["backup-code-1".into()],
    }
}

/// Sensitive values inside a sensitive value: a nested `SensitiveString` and a list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Vault {
    pub owner: Sensitive<User>,
    pub codes: Sensitive<Vec<String>>,
}

fn vault() -> Vault {
    Vault {
        owner: Sensitive::new(User {
            name: "John".into(),
            password: "hunter22".into(),
        }),
        codes: Sensitive::new(vec!["backup-code-1".into(), "vault-pin-zz".into()]),
    }
}

#[derive(Debug, Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Plain {
    pub email: String,
}

// ------------------------------------------------------------------ keys (the attribute)

/// "returns the correct keys from the Sensitive attribute", "returns declared keys from
/// getSensitiveKeys", and the deduplication test: `pin` is both `#[sensitive]` and typed.
#[laravel::test]
fn a_payload_declares_its_sensitive_keys() {
    assert_eq!(SignUp::sensitive_keys(), ["password", "credit_card"]);
    assert_eq!(Checkout::sensitive_keys(), ["card", "pin", "backup_codes"]);
}

/// "returns empty array when no Sensitive attribute is present" (and for an Action).
#[laravel::test]
fn a_payload_without_sensitive_fields_has_no_keys() {
    assert_eq!(Plain::sensitive_keys(), [] as [&str; 0]);
    assert_eq!(<() as cerebra::Payload>::sensitive_keys(), [] as [&str; 0]);
    assert_eq!(().snapshot(), Value::Null);
    assert_eq!(cerebra::redact("nothing to hide", &()), "nothing to hide");
}

/// "inherits sensitive keys from the procedure to actions without #[Sensitive]", "merges
/// procedure-level and action-level sensitive keys", and F6 "flags inherited sensitive
/// properties in the brain map": the registry reports the same keys for both.
#[laravel::test]
fn actions_inherit_their_procedure_s_sensitive_keys() {
    let procedure = cerebra::registry::procedures()
        .into_iter()
        .find(|info| info.path == Register::NAME)
        .expect("registered");
    let action = cerebra::registry::actions()
        .into_iter()
        .find(|info| info.path == create_user::NAME)
        .expect("registered");
    assert_eq!((procedure.sensitive)(), ["password", "credit_card"]);
    assert_eq!((action.sensitive)(), (procedure.sensitive)());
}

// ------------------------------------------------------------------ SensitiveValue

/// "redacts sensitive values when cast to string", "... when json serialized", "... in debug
/// info", and F5 "hides the real value from VarDumper and print_r".
#[laravel::test]
fn sensitive_values_never_show_themselves() -> serde_json::Result<()> {
    let password = SensitiveString::from(PASSWORD.to_owned());
    let card = checkout().card;
    for shown in [
        password.to_string(),
        format!("{password:?}"),
        format!("{password:#?}"),
        card.to_string(),
        format!("{card:?}"),
        serde_json::to_string(&password)?,
        serde_json::to_string(&card)?,
        format!("{:#?}", checkout()),
        format!("{:?}", sign_up()),
    ] {
        assert_hidden(&shown);
        assert!(shown.contains(REDACTED), "{shown}");
    }
    assert_eq!(serde_json::to_string(&password)?, "\"[redacted]\"");
    Ok(())
}

/// "returns the real value via value()" and "unwraps SensitiveValue transparently via __get".
#[laravel::test]
fn expose_returns_the_real_value() {
    let password = SensitiveString::new(PASSWORD);
    assert_eq!(password.expose(), PASSWORD);
    assert_eq!(password.clone().into_inner(), PASSWORD);
    let card = checkout().card;
    assert_eq!(card.expose().number, 4_111_111_111_111_111);
    assert_eq!(card.clone().into_inner().cvv, "41");
    assert_eq!(SensitiveString::default().expose(), "");
}

/// "unwraps nested arrays and objects without touching the original".
#[laravel::test]
fn unwrapping_leaves_the_original_sensitive() {
    let original = checkout();
    let unwrapped = original.card.clone().into_inner();
    assert_eq!(unwrapped.cvv, "41");
    assert_hidden(&format!("{original:?}"));
}

/// "auto-wraps when setting a sensitive key via __set" (Task and Action): a new value assigned
/// to a sensitive field is sensitive, because the field's type is.
#[laravel::test(app = common::create)]
async fn a_new_value_for_a_sensitive_field_stays_sensitive(_app: Application) -> laravel::Result<()> {
    let mut payload = sign_up();
    change_password::run(&mut payload).await?;
    assert_eq!(payload.password.expose(), "new_password");
    assert_hidden(&format!("{payload:?}"));
    Ok(())
}

/// "validates rules against the unwrapped sensitive values": `SensitiveString` derives
/// `laravel::Newtype`, so `min_length(8)` sees the real value.
#[laravel::test(app = common::create)]
async fn rules_validate_the_real_value(_app: Application) -> laravel::Result<()> {
    assert_eq!(Register::run(sign_up()).await?.user_id, Some(1));

    let too_short = SignUp {
        password: "secret1".into(),
        ..sign_up()
    };
    let error = Register::run(too_short).await.expect_err("7 characters");
    let Some(Error::InvalidPayload { errors, .. }) = error.downcast_ref::<Error>() else {
        panic!("expected InvalidPayload, got {error}");
    };
    assert!(errors.errors().contains_key("password"), "{errors:?}");
    Ok(())
}

// ------------------------------------------------------------------ events

/// "fires events with SensitiveValue in payload" and "redacts sensitive values when event
/// payload is json encoded".
#[laravel::test(app = common::create)]
async fn action_events_carry_a_redacted_snapshot(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    Register::run(sign_up()).await?;
    let processing = events.dispatched::<ActionProcessing>();
    let snapshot = &processing[0].payload;
    assert_eq!(snapshot["email"], "john@example.com");
    assert_eq!(snapshot["password"], REDACTED);
    assert_eq!(snapshot["credit_card"], REDACTED);
    assert_hidden(&snapshot.to_string());
    let processed = events.dispatched::<ActionProcessed>();
    assert_eq!(processed[1].payload["password"], REDACTED, "after `change_password`");
    Ok(())
}

/// F1 "merges the parent sensitive keys into a sub-flow without #[Sensitive]".
#[laravel::test(app = common::create)]
async fn a_nested_procedure_redacts_with_the_same_keys(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    Parent::run(sign_up()).await?;
    let processing = events.dispatched::<ActionProcessing>();
    assert_eq!(processing[0].procedure.as_deref(), Some(Child::NAME));
    assert_eq!(processing[0].payload["password"], REDACTED);
    assert_hidden(&format!("{:?}", events.dispatched::<ActionSkipped>()[0]));
    Ok(())
}

/// F2 "redacts the error event payload when validation fails inside a flow". Intentionally
/// different from PHP (ADR 0002, port inventory): validation runs before the first step
/// (ADR 0003 D2), so no event fires at all; the 422 itself must not show the value.
#[laravel::test(app = common::create)]
async fn a_validation_failure_never_shows_the_value(_app: Application) {
    let events = event::fake();
    let mut invalid = SignUp {
        password: "secret1".into(),
        ..sign_up()
    };
    let error = Register::run(invalid.clone()).await.expect_err("too short");
    let standalone = create_user::run(&mut invalid).await.expect_err("too short");
    for error in [error, standalone] {
        assert_eq!(error.status().as_u16(), 422);
        let Some(Error::InvalidPayload { errors, .. }) = error.downcast_ref::<Error>() else {
            panic!("expected InvalidPayload, got {error}");
        };
        assert_eq!(errors.errors().keys().collect::<Vec<_>>(), ["password"]);
        for shown in [error.to_string(), format!("{error:?}"), format!("{errors:?}")] {
            assert!(!shown.contains("secret1"), "{shown}");
        }
    }
    events.assert_nothing_dispatched();
}

/// F3 "redacts keys declared by later actions in earlier and cancelled events".
#[laravel::test(app = common::create)]
async fn cancelled_and_earlier_events_are_redacted(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    CancelBeforeSecret::run(sign_up()).await?;
    let processing = events.dispatched::<ActionProcessing>();
    let cancelled = events.dispatched::<ActionCancelled>();
    assert_eq!((processing.len(), cancelled.len()), (1, 1));
    assert_hidden(&format!("{:?} {:?}", processing[0], cancelled[0]));
    assert_eq!(cancelled[0].payload["password"], REDACTED);
    Ok(())
}

/// F10 "redacts sensitive values from error messages in event meta": the caller keeps the
/// original error; both error events carry it redacted.
#[laravel::test(app = common::create)]
async fn error_messages_in_events_are_redacted(_app: Application) {
    let events = event::fake();
    let error = Leaky::run(sign_up()).await.expect_err("invalid credentials");
    assert_eq!(error.to_string(), format!("Invalid credentials: {PASSWORD}"));
    let action = events.dispatched::<ActionError>();
    let procedure = events.dispatched::<ProcedureError>();
    assert_eq!(action[0].message, "Invalid credentials: [redacted]");
    assert_eq!(procedure[0].message, "Invalid credentials: [redacted]");
    assert_hidden(&format!("{:?} {:?}", action[0], procedure[0]));
}

/// F10 "... in the finalize middleware": an action run on its own.
#[laravel::test(app = common::create)]
async fn a_standalone_action_error_is_redacted(_app: Application) {
    let events = event::fake();
    assert!(leaky::run(&mut sign_up()).await.is_err());
    let action = events.dispatched::<ActionError>();
    assert_eq!(action[0].message, "Invalid credentials: [redacted]");
    assert!(action[0].procedure.is_none());
    assert_hidden(&format!("{:?}", action[0]));
}

/// Every recorded event of every Cerebra type, in `Debug`.
fn recorded(events: &event::EventFake) -> Vec<String> {
    fn each<T: Debug + Clone + Send + Sync + 'static>(events: &event::EventFake, into: &mut Vec<String>) {
        into.extend(events.dispatched::<T>().iter().map(|event| format!("{:?}", **event)));
    }
    let mut shown = Vec::new();
    each::<ProcedureProcessing>(events, &mut shown);
    each::<ProcedureProcessed>(events, &mut shown);
    each::<ProcedureError>(events, &mut shown);
    each::<ActionProcessing>(events, &mut shown);
    each::<ActionProcessed>(events, &mut shown);
    each::<ActionSkipped>(events, &mut shown);
    each::<ActionCancelled>(events, &mut shown);
    each::<ActionError>(events, &mut shown);
    shown
}

/// Every event type, and Cerebra's own error, in `Debug`: no secret, ever. Each run is checked
/// on its own, with its outcome and the events it must have produced.
#[laravel::test(app = common::create)]
async fn no_event_or_error_ever_shows_a_secret(_app: Application) {
    let mut shown = Vec::new();

    let events = event::fake();
    assert_eq!(Register::run(sign_up()).await.expect("registers").user_id, Some(1));
    events.assert_dispatched_times::<ProcedureProcessing>(1);
    events.assert_dispatched_times::<ActionProcessing>(2);
    events.assert_dispatched_times::<ActionProcessed>(2);
    events.assert_dispatched_times::<ProcedureProcessed>(1);
    shown.extend(recorded(&events));
    drop(events);

    let events = event::fake();
    Parent::run(sign_up()).await.expect("runs");
    events.assert_dispatched_times::<ActionSkipped>(1);
    events.assert_dispatched_times::<ProcedureProcessing>(2);
    shown.extend(recorded(&events));
    drop(events);

    let events = event::fake();
    CancelBeforeSecret::run(sign_up()).await.expect("cancels");
    events.assert_dispatched_times::<ActionCancelled>(1);
    shown.extend(recorded(&events));
    drop(events);

    let events = event::fake();
    assert_eq!(Leaky::run(sign_up()).await.expect_err("fails").status().as_u16(), 401);
    events.assert_dispatched_times::<ActionError>(1);
    events.assert_dispatched_times::<ProcedureError>(1);
    shown.extend(recorded(&events));
    drop(events);

    let events = event::fake();
    assert_eq!(
        leaky::run(&mut sign_up()).await.expect_err("fails").status().as_u16(),
        401
    );
    events.assert_dispatched_times::<ActionError>(1);
    shown.extend(recorded(&events));
    drop(events);

    let invalid = Register::run(SignUp {
        email: "nope".into(),
        ..sign_up()
    })
    .await
    .expect_err("invalid email");
    assert_eq!(invalid.status().as_u16(), 422);
    shown.extend([format!("{invalid:?}"), invalid.to_string()]);

    assert!(shown.len() >= 20, "{} events and errors checked", shown.len());
    for text in shown {
        assert_hidden(&text);
    }
}

// ------------------------------------------------------------------ value-aware redaction

/// "redacts nested sensitive scalars, longest first, ignoring non-sensitive values".
#[laravel::test]
fn redaction_replaces_nested_secrets_longest_first() {
    let message = "card 4111111111111111 pin 4111 for john@example.com";
    assert_eq!(
        cerebra::redact(message, &checkout()),
        "card [redacted] pin [redacted] for john@example.com"
    );
    // `true` and the empty note are not secrets.
    assert_eq!(
        cerebra::redact("active: true, note: ''", &checkout()),
        "active: true, note: ''"
    );
}

/// Secrets nested inside a sensitive value are found, redacted, encrypted and restored.
#[laravel::test(app = common::create)]
async fn secrets_nested_in_a_sensitive_value(_app: Application) -> serde_json::Result<()> {
    assert_eq!(
        cerebra::redact("John: hunter22, codes backup-code-1 and vault-pin-zz", &vault()),
        "[redacted]: [redacted], codes [redacted] and [redacted]"
    );
    let json = serde_json::to_string(&Stored(vault()))?;
    assert_hidden(&json);
    let stored: Stored<Vault> = serde_json::from_str(&json)?;
    assert_eq!(stored.0, vault());
    Ok(())
}

/// F11 "wraps sensitive keys declared with dot notation": a nested struct's own sensitive
/// field stays redacted inside the payload's snapshot.
#[laravel::test]
fn nested_sensitive_fields_are_redacted_in_snapshots() {
    let snapshot = checkout().snapshot();
    assert_eq!(snapshot["user"]["name"], "John");
    assert_eq!(snapshot["user"]["password"], REDACTED);
    assert_eq!(snapshot["card"], REDACTED);
    assert_eq!(snapshot["backup_codes"], json!([REDACTED]));
    assert_hidden(&snapshot.to_string());
}

/// Values recorded through `tracing` fields go through `Display`/`Debug`, which redact.
#[laravel::test]
fn tracing_fields_never_show_a_secret() {
    use tracing_subscriber::layer::SubscriberExt as _;

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<String>>);
    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Lines {
        fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
            struct Fields<'a>(&'a mut String);
            impl tracing::field::Visit for Fields<'_> {
                fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn Debug) {
                    use std::fmt::Write as _;
                    write!(self.0, "{}={value:?} ", field.name()).expect("writing to a String");
                }
            }
            event.record(&mut Fields(&mut self.0.lock().unwrap()));
        }
    }

    let lines = Lines::default();
    let payload = sign_up();
    tracing::subscriber::with_default(tracing_subscriber::registry().with(lines.clone()), || {
        // Callsite interest is cached globally; see `steps_run_inside_a_procedure_span`.
        tracing::callsite::rebuild_interest_cache();
        tracing::info!(
            email = %payload.email,
            password = %payload.password,
            card = ?payload.credit_card,
            ?payload,
            "signing up"
        );
    });
    let recorded = lines.0.lock().unwrap().clone();
    assert!(
        recorded.contains("email=john@example.com"),
        "public fields survive: {recorded}"
    );
    assert!(recorded.contains("password=[redacted]"), "{recorded}");
    assert!(recorded.contains("card=Some([redacted])"), "{recorded}");
    assert!(
        recorded.contains(
            "payload=SignUp { email: \"john@example.com\", password: [redacted], credit_card: Some([redacted])"
        ),
        "{recorded}"
    );
    assert_hidden(&recorded);
}

/// F11 "wraps sensitive keys declared with dot notation", with input: nested plain JSON is
/// deserialized, the action reads the real values, and its events show only the marker.
#[laravel::test(app = common::create)]
async fn nested_input_reaches_the_action_and_stays_redacted(_app: Application) -> laravel::Result<()> {
    let mut input: Checkout = serde_json::from_value(json!({
        "email": "john@example.com",
        "card": { "number": 4_111_111_111_111_111_u64, "cvv": "41", "active": true, "note": "" },
        "pin": "4111",
        "user": { "name": "John", "password": "hunter22" },
        "backup_codes": ["backup-code-1"],
    }))?;
    assert_eq!(input, checkout());
    let events = event::fake();
    inspect_checkout::run(&mut input).await?;
    let processing = events.dispatched::<ActionProcessing>();
    assert_eq!(processing[0].payload["user"]["name"], "John");
    assert_eq!(processing[0].payload["user"]["password"], REDACTED);
    assert_hidden(&format!("{:?}", processing[0]));
    Ok(())
}

#[cerebra::action]
pub async fn inspect_checkout(payload: &mut Checkout) {
    assert_eq!(payload.user.password.expose(), "hunter22");
    assert_eq!(payload.card.expose().number, 4_111_111_111_111_111);
}

// ------------------------------------------------------------------ stored form (F4)

/// `base64:` + 32 bytes of `a` and of `b`: two valid AES-256 keys.
const KEY_A: &str = "base64:YWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWE=";
const KEY_B: &str = "base64:YmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmI=";

/// A stored sensitive value's plaintext, checking the envelope's exact shape and decrypting it
/// independently with Laravel.
#[track_caller]
fn opened(envelope: &Value) -> Value {
    let object = envelope.as_object().expect("an envelope object");
    assert_eq!(object.len(), 2, "{envelope}");
    assert_eq!(object["$cerebra_sensitive"], 1, "{envelope}");
    let ciphertext = object["ciphertext"].as_str().expect("a ciphertext");
    laravel::crypt::decrypt::<Value>(ciphertext).expect("Laravel decrypts it")
}

/// The stored JSON of [`sign_up`]: public fields as they are, each sensitive field its own envelope.
#[track_caller]
fn assert_stored_sign_up(stored: &Value) {
    assert_hidden(&stored.to_string());
    assert_eq!(stored["email"], "john@example.com");
    assert_eq!(stored["user_id"], Value::Null);
    assert_eq!(opened(&stored["password"]), json!(PASSWORD));
    assert_eq!(opened(&stored["credit_card"]), json!(CARD));
}

/// F4 "encrypts sensitive values when serialized": every sensitive value has its own envelope,
/// public fields stay readable, and it round-trips.
#[laravel::test(app = common::create)]
async fn stored_payloads_encrypt_each_sensitive_value(_app: Application) -> serde_json::Result<()> {
    let stored = serde_json::to_value(Stored(sign_up()))?;
    assert_stored_sign_up(&stored);
    assert_eq!(serde_json::from_value::<Stored<SignUp>>(stored)?.0, sign_up());

    let stored = serde_json::to_value(Stored(checkout()))?;
    assert_hidden(&stored.to_string());
    assert_eq!(stored["email"], "john@example.com");
    assert_eq!(stored["user"]["name"], "John");
    assert_eq!(opened(&stored["pin"]), json!("4111"));
    assert_eq!(opened(&stored["user"]["password"]), json!("hunter22"));
    assert_eq!(opened(&stored["card"])["cvv"], "41");
    assert_eq!(serde_json::from_value::<Stored<Checkout>>(stored)?.0, checkout());
    assert_hidden(&format!("{:?}", Stored(checkout())));
    Ok(())
}

/// Nested wrappers keep envelopes of their own, so the decrypted contents are used verbatim:
/// a literal `[redacted]`, an envelope-shaped value, and a number JSON can only just hold.
#[laravel::test(app = common::create)]
async fn nested_wrappers_round_trip_verbatim(_app: Application) -> serde_json::Result<()> {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Credentials {
        token: SensitiveString,
    }

    let marker = Stored(Sensitive::new(Credentials { token: REDACTED.into() }));
    let restored: Stored<Sensitive<Credentials>> = serde_json::from_str(&serde_json::to_string(&marker)?)?;
    assert_eq!(restored.expose().token.expose(), REDACTED);

    let shaped = json!({ "$cerebra_sensitive": 1, "ciphertext": "literal data" });
    let nested = Stored(Sensitive::new(Sensitive::new(shaped.clone())));
    let restored: Stored<Sensitive<Sensitive<Value>>> = serde_json::from_str(&serde_json::to_string(&nested)?)?;
    assert_eq!(restored.expose().expose(), &shaped);

    let big = Stored(Sensitive::new(u128::MAX));
    let restored: Stored<Sensitive<u128>> = serde_json::from_str(&serde_json::to_string(&big)?)?;
    assert_eq!(*restored.expose(), u128::MAX);
    Ok(())
}

/// F4 "unserializes values queued before encryption was added" (Brain `314e947`): plain values
/// (and plain HTTP input) still deserialize.
#[laravel::test]
fn plain_values_deserialize() -> serde_json::Result<()> {
    let payload: SignUp = serde_json::from_value(json!({
        "email": "john@example.com",
        "password": PASSWORD,
        "credit_card": CARD,
    }))?;
    assert_eq!(payload, sign_up());
    Ok(())
}

/// A redacted value can't silently become the secret, and errors never quote the input.
#[laravel::test]
fn redacted_or_mistyped_values_fail_without_echoing_them() {
    for (json, expected) in [
        (r#""[redacted]""#, "can't be restored"),
        (r#""secret123""#, "doesn't match its type"),
        ("{", "isn't valid JSON"),
    ] {
        let error = serde_json::from_str::<Sensitive<u32>>(json)
            .expect_err(json)
            .to_string();
        assert!(error.contains(expected), "{json}: {error}");
        assert_hidden(&error);
    }
}

/// Encryption needs the application's key: outside the application it fails, never panics,
/// and never falls back to plaintext.
#[laravel::test]
fn encryption_needs_the_application() {
    let error = serde_json::to_string(&Stored(sign_up())).expect_err("no APP_KEY here");
    assert!(error.to_string().contains("needs the application"), "{error}");
    let error =
        serde_json::from_value::<Stored<SensitiveString>>(json!({ "$cerebra_sensitive": 1, "ciphertext": "x" }))
            .expect_err("no APP_KEY here")
            .to_string();
    assert!(error.contains("needs the application"), "{error}");
}

/// A value JSON can't represent fails to store, and says so without the value.
#[laravel::test(app = common::create)]
async fn an_unserializable_sensitive_value_fails_to_store(_app: Application) {
    let keyed_by_list = Sensitive::new(std::collections::HashMap::from([(vec![4_u8, 2], 1_u8)]));
    let error = serde_json::to_string(&Stored(keyed_by_list)).expect_err("JSON keys are strings");
    assert!(error.to_string().contains("a map key must be a string"), "{error}");
}

fn with_a_broken_key() -> Application {
    common::configure().with_env("APP_KEY", "not-a-valid-key").create()
}

/// Without a usable `APP_KEY`, storing fails instead of falling back to plaintext.
#[laravel::test(app = with_a_broken_key)]
async fn a_broken_app_key_fails_to_store(_app: Application) {
    let error = serde_json::to_string(&Stored(sign_up())).expect_err("no usable key");
    assert_hidden(&error.to_string());
}

/// A real ciphertext with one byte of its authenticated, encrypted `value` changed.
fn tampered(ciphertext: &str) -> String {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    let mut parts: Value = serde_json::from_slice(&STANDARD.decode(ciphertext).expect("base64")).expect("JSON");
    let mut value = STANDARD
        .decode(parts["value"].as_str().expect("a value"))
        .expect("base64");
    value[0] ^= 1;
    parts["value"] = json!(STANDARD.encode(value));
    STANDARD.encode(parts.to_string())
}

/// A changed ciphertext, or an envelope that isn't exactly version 1 with a ciphertext, fails.
#[laravel::test(app = common::create)]
async fn a_tampered_or_malformed_envelope_fails(_app: Application) -> serde_json::Result<()> {
    let mut stored = serde_json::to_value(Stored(sign_up()))?;
    let ciphertext = stored["password"]["ciphertext"]
        .as_str()
        .expect("a ciphertext")
        .to_owned();
    stored["password"]["ciphertext"] = json!(tampered(&ciphertext));
    let error = serde_json::from_value::<Stored<SignUp>>(stored)
        .expect_err("tampered")
        .to_string();
    assert!(error.contains("couldn't be decrypted"), "{error}");

    for envelope in [
        json!({ "$cerebra_sensitive": 2, "ciphertext": ciphertext }),
        json!({ "$cerebra_sensitive": 1 }),
        json!({ "$cerebra_sensitive": 1, "ciphertext": ciphertext, "extra": true }),
        json!({ "$cerebra_sensitive": 1, "ciphertext": 5 }),
    ] {
        let error = serde_json::from_value::<Stored<SensitiveString>>(envelope.clone())
            .expect_err("malformed")
            .to_string();
        assert!(error.contains("isn't version 1"), "{error}");
        // Outside `Stored`, an envelope isn't opened at all (ADR 0012 D6).
        let error = serde_json::from_value::<SensitiveString>(envelope)
            .expect_err("an envelope from input")
            .to_string();
        assert!(error.contains("is reserved"), "{error}");
    }
    Ok(())
}

fn with_keys(key: &str, previous: &str) -> Application {
    common::configure()
        .with_envs([("APP_KEY", key), ("APP_PREVIOUS_KEYS", previous)])
        .create()
}

/// After a key rotation, values stored with the old key still restore while it is listed in
/// `APP_PREVIOUS_KEYS`, and stop restoring once it isn't.
#[laravel::test]
async fn a_rotated_app_key_still_restores_stored_values() -> laravel::Result<()> {
    let stored = with_keys(KEY_A, "")
        .scope(async || serde_json::to_string(&Stored(sign_up())))
        .await?;
    let restored = with_keys(KEY_B, KEY_A)
        .scope(async || serde_json::from_str::<Stored<SignUp>>(&stored))
        .await?;
    assert_eq!(restored.0, sign_up());
    let error = with_keys(KEY_B, "")
        .scope(async || serde_json::from_str::<Stored<SignUp>>(&stored))
        .await
        .expect_err("the old key is gone");
    assert!(error.to_string().contains("couldn't be decrypted"), "{error}");
    Ok(())
}

// F4 "does not store sensitive payload values in plain text in queued jobs": the real stored
// rows of Laravel's database queue and database workflow store.

#[derive(Queueable)]
pub struct Welcome {
    pub payload: Stored<SignUp>,
}

#[job]
impl Welcome {
    async fn handle(self) -> laravel::Result<()> {
        let password = self.payload.password.clone();
        std::future::ready(()).await;
        assert_eq!(password.expose(), PASSWORD);
        Ok(())
    }
}

/// A durable run whose first step's output is the rotated payload, stored encrypted and read
/// back on replay after a sleep.
#[derive(Queueable)]
pub struct Onboard {
    pub payload: Stored<SignUp>,
}

#[workflow(name = "cerebra.tests.onboard")]
impl Onboard {
    async fn handle(self, run: &Run) -> laravel::Result<usize> {
        let payload = self.payload.0;
        let rotated = run
            .step("rotate", async move {
                Ok(Stored(SignUp {
                    password: "new_password".into(),
                    ..payload
                }))
            })
            .await?;
        run.sleep(1.seconds()).await?;
        run.step("measure", async move { Ok(rotated.password.expose().len()) })
            .await
    }
}

/// The jobs and workflow tables; `migrations!` may only be expanded once per crate.
fn storage_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/storage")
}

fn with_stored_queue_and_workflows() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("QUEUE_CONNECTION", "database"),
            ("WORKFLOW_STORE", "database"),
        ])
        .with_migrations(storage_migrations())
        .with_providers(|providers| {
            providers.add(cerebra::CerebraServiceProvider);
        })
        .refresh_database()
        .create()
}

/// The JSON stored in `column` of `table`, one value per row.
async fn stored_rows(table: &str) -> laravel::Result<Vec<Value>> {
    let rows = match table {
        "jobs" => {
            laravel::db::query!("SELECT payload AS stored FROM jobs")
                .select()
                .await?
        }
        "workflow_runs" => {
            laravel::db::query!("SELECT input AS stored FROM workflow_runs")
                .select()
                .await?
        }
        _ => {
            laravel::db::query!("SELECT output AS stored FROM workflow_steps WHERE name = 'rotate'")
                .select()
                .await?
        }
    };
    rows.iter()
        .map(|row| Ok(serde_json::from_str(&row.try_get::<String>("stored")?)?))
        .collect()
}

#[laravel::test(app = with_stored_queue_and_workflows)]
async fn a_queued_job_stores_each_sensitive_value_encrypted(_app: Application) -> laravel::Result<()> {
    Welcome {
        payload: Stored(sign_up()),
    }
    .dispatch()
    .await?;
    let rows = stored_rows("jobs").await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["job"], "sensitive::Welcome");
    let stored = &rows[0]["data"]["payload"];
    assert_stored_sign_up(stored);
    // Restore from the real row, as a worker does.
    assert_eq!(serde_json::from_value::<Stored<SignUp>>(stored.clone())?.0, sign_up());
    Ok(())
}

#[laravel::test(app = with_stored_queue_and_workflows)]
async fn a_durable_run_stores_its_input_and_step_output_encrypted(app: Application) -> laravel::Result<()> {
    app.workflow(Onboard {
        payload: Stored(sign_up()),
    })
    .await
    .assert_sleeping();
    let inputs = stored_rows("workflow_runs").await?;
    assert_eq!(inputs.len(), 1);
    assert_stored_sign_up(&inputs[0]["payload"]);

    let outputs = stored_rows("workflow_steps").await?;
    assert_eq!(outputs.len(), 1);
    assert_hidden(&outputs[0].to_string());
    assert_eq!(outputs[0]["email"], "john@example.com");
    assert_eq!(opened(&outputs[0]["password"]), json!("new_password"));
    Ok(())
}

/// The worker side: the queue fake and `app.job` restore jobs; a durable run restores its
/// encrypted step output when it replays after the sleep.
#[laravel::test(app = common::create)]
async fn workers_decrypt_stored_payloads(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Welcome {
        payload: Stored(sign_up()),
    }
    .dispatch()
    .await?;
    queue.assert_pushed_where::<Welcome>(|job| job.payload.password.expose() == PASSWORD);
    drop(queue);

    app.job(Welcome {
        payload: Stored(sign_up()),
    })
    .await
    .assert_succeeded();

    let run = app
        .workflow(Onboard {
            payload: Stored(sign_up()),
        })
        .await;
    run.assert_sleeping();
    app.travel(2.seconds());
    run.advance().await;
    run.assert_completed_with("new_password".len());
    Ok(())
}

/// A real database file (counter-named, deleted with the application), migrated with the jobs tables, and
/// the `database` queue: for running a real worker.
fn with_a_real_queue() -> Application {
    let builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("QUEUE_CONNECTION", "database")
        .with_migrations(storage_migrations())
        .with_providers(|providers| {
            providers.add(cerebra::CerebraServiceProvider);
        });
    common::database::on_a_file(builder, "sensitive").create()
}

/// Brain's F4 legacy case (`314e947`) restored plain values from a job row, as stored before
/// encryption. Cerebra has always stored envelopes, so a plain secret in a job row was put
/// there by someone without the key: the worker refuses it (strict restore, ADR 0012 D6), and
/// the failure quotes neither value.
#[laravel::test(app = with_a_real_queue)]
async fn a_plain_secret_in_a_job_row_is_refused(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    Welcome {
        payload: Stored(sign_up()),
    }
    .dispatch()
    .await?;
    let mut legacy = stored_rows("jobs").await?.remove(0);
    legacy["data"]["payload"] = json!({
        "email": "john@example.com",
        "password": PASSWORD,
        "credit_card": CARD,
        "user_id": null,
    });
    let legacy = legacy.to_string();
    laravel::db::query!("UPDATE jobs SET payload = {legacy}")
        .update()
        .await?;

    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(stored_rows("jobs").await?.len(), 0, "the job was taken");
    let failed = laravel::db::query!("SELECT error FROM failed_jobs")
        .select_as::<String>()
        .await?;
    assert_eq!(failed.len(), 1, "and failed");
    assert!(failed[0].contains("isn't an envelope"), "{}", failed[0]);
    assert_hidden(&failed[0]);
    Ok(())
}
