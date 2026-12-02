//! Regressions from the independent Phase 2 review (`.reference/codex/review-phase2.md`), each
//! ported from its probe. All credentials are synthetic. ADR 0002 records the resolutions.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::unused_async,
    clippy::trivially_copy_pass_by_ref,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;

use cerebra::events::{ActionError, ProcedureError};
use cerebra::prelude::*;
use cerebra::{Error, REDACTED, Sensitive, SensitiveString, Stored, WITHHELD};
use laravel::event::{self, Event};
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

const SECRET: &str = "synthetic-review-token";

#[track_caller]
fn assert_hidden(text: &str) {
    assert!(!text.contains(SECRET), "leaked: {text}");
    assert!(!text.contains("old-synthetic-token"), "leaked: {text}");
}

#[derive(Debug, Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Input {
    pub token: SensitiveString,
}

// ------------------------------------------------------------------ blocker: enum payloads

/// A sensitive field in any enum variant is a key, is collected and stays redacted; a plain
/// `#[sensitive]` field in a variant doesn't compile (`tests/ui/payload_enum_sensitive_plain_type.rs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub enum Login {
    Password {
        email: String,
        #[sensitive]
        #[serde(skip_serializing, default)]
        password: SensitiveString,
    },
    Token(String, SensitiveString),
    Anonymous,
}

#[laravel::test(app = common::create)]
async fn enum_payloads_redact_every_variant(_app: Application) -> serde_json::Result<()> {
    assert_eq!(Login::sensitive_keys(), ["Password.password", "Token.1"]);
    let password = Login::Password {
        email: "john@example.com".into(),
        password: SECRET.into(),
    };
    let token = Login::Token("api".into(), SECRET.into());
    for login in [&password, &token] {
        assert_hidden(&login.snapshot().to_string());
        assert_hidden(&format!("{login:?}"));
        assert_eq!(cerebra::redact(&format!("bad {SECRET}"), login), "bad [redacted]");
    }
    assert_eq!(token.snapshot(), json!({ "Token": ["api", REDACTED] }));
    let stored = serde_json::to_string(&Stored(token.clone()))?;
    assert_hidden(&stored);
    assert_eq!(serde_json::from_str::<Stored<Login>>(&stored)?.0, token);
    assert_eq!(
        cerebra::redact(SECRET, &Login::Anonymous),
        SECRET,
        "no secrets, nothing to redact"
    );
    Ok(())
}

// ------------------------------------------------------------------ blocker: re-entrant serialization

thread_local! {
    static DIAGNOSTIC: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A serde hook that writes its own JSON while Cerebra is walking the payload.
fn serialize_with_diagnostic<S: Serializer>(token: &SensitiveString, serializer: S) -> Result<S::Ok, S::Error> {
    DIAGNOSTIC.with_borrow_mut(|lines| lines.push(serde_json::to_string(token).expect("JSON")));
    token.serialize(serializer)
}

#[derive(Serialize, Deserialize)]
pub struct Hooked {
    #[serde(serialize_with = "serialize_with_diagnostic")]
    pub token: SensitiveString,
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Nested {
    pub inner: Sensitive<Hooked>,
}

/// JSON written from inside a hook during collection or storage stays redacted, while the walk
/// itself still collects and encrypts the real value.
#[laravel::test(app = common::create)]
async fn a_serde_hook_never_sees_plaintext(_app: Application) -> serde_json::Result<()> {
    let payload = Nested {
        inner: Sensitive::new(Hooked { token: SECRET.into() }),
    };
    assert_eq!(cerebra::redact(SECRET, &payload), REDACTED);
    let stored = serde_json::to_string(&Stored(Sensitive::new(Hooked { token: SECRET.into() })))?;
    assert_hidden(&stored);
    let restored: Stored<Sensitive<Hooked>> = serde_json::from_str(&stored)?;
    assert_eq!(restored.expose().token.expose(), SECRET);
    let diagnostics = DIAGNOSTIC.with_borrow_mut(std::mem::take);
    assert!(diagnostics.len() >= 2, "{diagnostics:?}");
    assert!(
        diagnostics.iter().all(|line| line == "\"[redacted]\""),
        "{diagnostics:?}"
    );
    Ok(())
}

/// A hook that runs a whole `cerebra::redact` of another payload.
fn serialize_reentrant<S: Serializer>(after: &bool, serializer: S) -> Result<S::Ok, S::Error> {
    let other = Input {
        token: "another-token".into(),
    };
    assert_eq!(cerebra::redact("another-token", &other), REDACTED);
    after.serialize(serializer)
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Reentrant {
    pub before: SensitiveString,
    #[serde(serialize_with = "serialize_reentrant")]
    pub after: bool,
}

/// Each collection owns its frame: a nested one can't erase the outer one.
#[laravel::test]
fn a_nested_redaction_keeps_the_outer_secrets() {
    let payload = Reentrant {
        before: SECRET.into(),
        after: false,
    };
    assert_eq!(cerebra::redact(SECRET, &payload), REDACTED);
}

// ------------------------------------------------------------------ collection contract

fn failing<S: Serializer>(_: &u8, _: S) -> Result<S::Ok, S::Error> {
    Err(serde::ser::Error::custom("this field can't be serialized"))
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Skipping {
    #[serde(serialize_with = "failing")]
    pub broken: u8,
    #[serde(skip_serializing)]
    pub token: SensitiveString,
    pub other: Option<SensitiveString>,
}

/// A skipped sensitive field is still collected (explicitly, not through serde), and a
/// sibling whose serializer fails doesn't stop the others from being visited.
#[laravel::test]
fn skipped_fields_and_failing_siblings_are_still_collected() {
    let payload = Skipping {
        broken: 1,
        token: SECRET.into(),
        other: Some("old-synthetic-token".into()),
    };
    assert_eq!(
        cerebra::redact(&format!("{SECRET} and old-synthetic-token"), &payload),
        "[redacted] and [redacted]"
    );
    assert_eq!(payload.snapshot(), json!({ "broken": null, "other": REDACTED }));
}

/// A nested struct with a skipped sensitive field: it derives `cerebra::Payload`, the explicit
/// collection contract, so the outer payload collects it through `__secrets` (ADR 0009 D5).
#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Card {
    pub brand: String,
    #[serde(skip_serializing)]
    pub number: SensitiveString,
}

/// A user's own `Vec`, with no `iter()`: dispatch is by type, so it isn't mistaken for the
/// standard one (review major).
pub mod domain {
    #[derive(serde::Serialize)]
    pub struct Vec<T>(pub T);
}

/// Nested cards: directly, in an `Option`, a `Vec` and a `Box`, nested containers, a map and an
/// array, and in an enum variant.
#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Wallet {
    pub main: Card,
    pub spare: Option<Card>,
    pub old: Vec<Card>,
    pub boxed: Box<Card>,
    pub label: String,
    pub deep: Vec<Option<Box<Card>>>,
    pub named: std::collections::BTreeMap<String, Card>,
    pub pair: [Card; 1],
    pub custom: domain::Vec<u32>,
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub enum Charge {
    Card(Card, u32),
    Cash { amount: u32 },
}

fn card(number: &str) -> Card {
    Card {
        brand: "visa".into(),
        number: number.into(),
    }
}

/// ADR 0002 known limitation 5, fixed: a nested struct's `#[serde(skip_serializing)]`
/// sensitive field is collected, wherever the nested payload sits.
#[laravel::test]
fn nested_skipped_fields_are_collected() {
    let wallet = Wallet {
        main: card("synthetic-main-1111"),
        spare: Some(card("synthetic-spare-2222")),
        old: vec![card("synthetic-old-3333"), card("synthetic-old-4444")],
        boxed: Box::new(card("synthetic-boxed-5555")),
        label: "mine".into(),
        deep: vec![None, Some(Box::new(card("synthetic-deep-7777")))],
        named: [("work".to_owned(), card("synthetic-map-8888"))].into(),
        pair: [card("synthetic-array-9999")],
        custom: domain::Vec(42),
    };
    let message = "synthetic-main-1111 synthetic-spare-2222 synthetic-old-3333 synthetic-old-4444 \
                   synthetic-boxed-5555 synthetic-deep-7777 synthetic-map-8888 synthetic-array-9999 mine";
    assert_eq!(
        cerebra::redact(message, &wallet),
        "[redacted] [redacted] [redacted] [redacted] [redacted] [redacted] [redacted] [redacted] mine"
    );
    let charge = Charge::Card(card("synthetic-enum-6666"), 3);
    assert_eq!(cerebra::redact("synthetic-enum-6666", &charge), REDACTED);
    let cash = Charge::Cash { amount: 3 };
    assert_eq!(cerebra::redact("3", &cash), "3");
    assert_eq!(wallet.snapshot()["main"], json!({ "brand": "visa" }));
}

#[derive(Serialize)]
pub struct HalfBroken {
    #[serde(serialize_with = "failing")]
    pub first: u8,
    pub second: String,
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Incomplete {
    pub secret: Sensitive<HalfBroken>,
}

/// When a sensitive value's own serialization fails part-way, some plaintext may be unknown,
/// so messages are withheld rather than redacted with what was found.
#[laravel::test]
fn an_incomplete_collection_withholds_the_message() {
    let payload = Incomplete {
        secret: Sensitive::new(HalfBroken {
            first: 1,
            second: SECRET.into(),
        }),
    };
    assert_eq!(cerebra::redact(&format!("value {SECRET}"), &payload), WITHHELD);
}

/// A payload whose own `Serialize` fails is withheld too; its snapshot is `null`.
pub struct Unserializable;

impl Serialize for Unserializable {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("no"))
    }
}

impl cerebra::Payload for Unserializable {
    fn snapshot(&self) -> Value {
        cerebra::__private::snapshot(self)
    }

    fn __secrets(&self) -> cerebra::__private::Secrets {
        cerebra::__private::Secrets::of(self)
    }
}

#[laravel::test]
fn a_failing_payload_serializer_withholds_messages() {
    assert_eq!(cerebra::redact("anything", &Unserializable), WITHHELD);
    assert_eq!(Unserializable.snapshot(), Value::Null);
}

// ------------------------------------------------------------------ Stored inside a payload

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Embedded {
    pub inner: Stored<Input>,
}

/// A `Stored` field inside a payload is treated as the payload it holds: snapshots redact it
/// (no ciphertext, no `null` outside the app) and redaction collects it.
#[laravel::test]
fn a_stored_field_is_redacted_not_encrypted_in_diagnostics() {
    let payload = Embedded {
        inner: Stored(Input { token: SECRET.into() }),
    };
    assert_eq!(payload.snapshot(), json!({ "inner": { "token": REDACTED } }));
    assert_eq!(cerebra::redact(SECRET, &payload), REDACTED);
}

/// Storing a payload that holds a `Stored` field encrypts once, and restores.
#[laravel::test(app = common::create)]
async fn a_stored_field_is_stored_once(_app: Application) -> serde_json::Result<()> {
    #[derive(Serialize, Deserialize)]
    struct Outer {
        inner: Stored<Inner>,
    }
    #[derive(Serialize, Deserialize)]
    struct Inner {
        token: SensitiveString,
    }
    let stored = serde_json::to_value(Stored(Outer {
        inner: Stored(Inner { token: SECRET.into() }),
    }))?;
    assert_eq!(stored["inner"]["token"]["$cerebra_sensitive"], 1, "{stored}");
    let restored: Stored<Outer> = serde_json::from_value(stored)?;
    assert_eq!(restored.inner.token.expose(), SECRET);

    // The same `Stored` field: redacted in the payload's snapshot, encrypted when stored.
    let embedded = Embedded {
        inner: Stored(Input { token: SECRET.into() }),
    };
    assert_eq!(embedded.snapshot()["inner"]["token"], REDACTED);
    let stored = serde_json::to_value(&embedded.inner)?;
    assert_eq!(stored["token"]["$cerebra_sensitive"], 1, "{stored}");
    Ok(())
}

// ------------------------------------------------------------------ messages: values over time

#[cerebra::action]
pub async fn rotate_and_fail(input: &mut Input) -> laravel::Result<()> {
    let previous = std::mem::replace(&mut input.token, "replacement-token".into());
    Err(laravel::abort_with(
        500,
        format!("revoking {} failed", previous.expose()),
    ))
}

#[cerebra::procedure]
pub struct Rotate;

impl Procedure for Rotate {
    type Payload = Input;

    fn steps() -> Steps<Input> {
        steps![rotate_and_fail]
    }
}

/// An action that replaces a token, then reports the old one, is redacted in both events.
#[laravel::test(app = common::create)]
async fn both_error_events_hide_a_replaced_token(_app: Application) {
    let events = event::fake();
    let error = Rotate::run(Input { token: SECRET.into() })
        .await
        .expect_err("revocation failed");
    assert_eq!(error.status().as_u16(), 500);
    assert_eq!(
        events.dispatched::<ActionError>()[0].message,
        "revoking [redacted] failed"
    );
    assert_eq!(
        events.dispatched::<ProcedureError>()[0].message,
        "revoking [redacted] failed"
    );
    let standalone = event::fake();
    let error = rotate_and_fail::run(&mut Input { token: SECRET.into() })
        .await
        .expect_err("revocation failed");
    assert_eq!(error.status().as_u16(), 500);
    assert_eq!(
        standalone.dispatched::<ActionError>()[0].message,
        "revoking [redacted] failed"
    );
}

#[cerebra::action]
pub async fn rotate_later(input: &mut Input) -> laravel::Result<()> {
    let previous = std::mem::replace(&mut input.token, "replacement-token".into());
    let message = format!("revoking {} after commit failed", previous.expose());
    laravel::db::after_commit(move || async move { Err(laravel::abort_with(500, message)) }).await
}

#[cerebra::action]
pub async fn touch(_input: &mut Input) {}

#[cerebra::procedure]
pub struct RotateLater;

impl Procedure for RotateLater {
    type Payload = Input;

    fn steps() -> Steps<Input> {
        steps![rotate_later, touch]
    }
}

/// An after-commit callback that captured a token replaced by an earlier step is redacted
/// with every value the run has seen.
#[laravel::test(app = common::create)]
async fn a_committed_follow_up_hides_an_earlier_token(_app: Application) {
    let events = event::fake();
    let error = RotateLater::run(Input { token: SECRET.into() })
        .await
        .expect_err("after commit");
    assert!(error.is::<laravel::db::AfterCommitError>(), "{error}");
    let procedure = events.dispatched::<ProcedureError>();
    assert!(procedure[0].committed);
    assert_hidden(&procedure[0].message);
}

// ------------------------------------------------------------------ validation messages

struct RejectToken;

impl laravel::validation::ValidationRule for RejectToken {
    async fn validate(&self, field: &laravel::validation::Field<'_>) -> Result<(), laravel::validation::RuleError> {
        std::future::ready(()).await;
        let text = field.value.and_then(|value| value.as_str()).unwrap_or_default();
        Err(laravel::validation::RuleError::invalid(format!(
            "invalid token: {text}"
        )))
    }
}

#[derive(Serialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Validating {
    #[validate(RejectToken)]
    pub token: SensitiveString,
}

#[cerebra::action]
pub async fn validated_action(_payload: &mut Validating) {}

/// A custom rule quoting the value: Cerebra's own 422 carries the message redacted.
#[laravel::test(app = common::create)]
async fn custom_rule_messages_are_scrubbed(_app: Application) {
    let error = validated_action::run(&mut Validating { token: SECRET.into() })
        .await
        .expect_err("rejected");
    assert_eq!(error.status().as_u16(), 422);
    let Some(Error::InvalidPayload { errors, .. }) = error.downcast_ref::<Error>() else {
        panic!("expected InvalidPayload, got {error}");
    };
    assert_eq!(errors.errors()["token"], ["invalid token: [redacted]"]);
    assert_hidden(&format!("{error:?} {error}"));
}

// ------------------------------------------------------------------ secondary listener errors

static REPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn with_a_leaky_error_listener() -> Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(async |_: Event<ActionError>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, format!("tracker rejected {SECRET}")))
            });
        })
        .with_errors(|errors, _| {
            errors.report_all(|error| {
                REPORTED.lock().unwrap().push(format!("{error} {error:?}"));
            });
        })
        .create()
}

/// A failing `ActionError` listener is reported redacted, without its causes.
#[laravel::test(app = with_a_leaky_error_listener)]
async fn a_failing_error_listener_is_reported_redacted(_app: Application) {
    let error = rotate_and_fail::run(&mut Input { token: SECRET.into() })
        .await
        .expect_err("revocation failed");
    assert_eq!(error.status().as_u16(), 500);
    let reported = REPORTED.lock().unwrap().clone();
    let ours: Vec<_> = reported
        .iter()
        .filter(|line| line.contains("tracker rejected"))
        .collect();
    assert!(!ours.is_empty(), "{reported:?}");
    for line in ours {
        assert!(line.contains("tracker rejected [redacted]"), "{line}");
        assert_hidden(line);
    }
}

// ------------------------------------------------------------------ numbers and markers

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Measurement {
    pub pin: Sensitive<f64>,
}

/// A float is found in its `Display` form (`48291`) as well as its JSON form (`48291.0`).
#[laravel::test]
fn a_float_is_redacted_in_its_display_form() {
    let payload = Measurement {
        pin: Sensitive::new(48291.0),
    };
    let message = format!("invalid code {} ({:?})", payload.pin.expose(), payload.pin.expose());
    assert_eq!(
        cerebra::redact(&message, &payload),
        "invalid code [redacted] ([redacted])"
    );
}

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Markers {
    pub long: SensitiveString,
    pub word: SensitiveString,
}

/// A replacement is never scanned again, even when a secret is part of the marker.
#[laravel::test]
fn a_replacement_is_never_rescanned() {
    let payload = Markers {
        long: "very-private".into(),
        word: "redacted".into(),
    };
    assert_eq!(
        cerebra::redact("very-private, redacted", &payload),
        "[redacted], [redacted]"
    );
}

// ------------------------------------------------------------------ Newtype access paths

/// Documented, not hidden (ADR 0002, "Known limitations"): `laravel::Newtype` gives
/// `SensitiveString` a route-parameter form, and it is the real value. This pins the behaviour
/// so a change to it is noticed.
#[laravel::test]
fn route_parameters_use_the_real_value_as_documented() {
    use laravel::url::RouteParam as _;
    assert_eq!(SensitiveString::new(SECRET).to_route_param(), SECRET);
}

/// ADR 0009 D4: the query bindings `laravel::Newtype` generates use the real value too. They
/// can't be removed: `Validate` needs `laravel::validation::__private::Project` on every field,
/// which only `Newtype` implements publicly, and its binding impls are unconditional. Pinned, so a
/// Laravel release that changes this is noticed.
#[laravel::test]
fn query_bindings_use_the_real_value_as_documented() {
    let token = SensitiveString::new(SECRET);
    assert_eq!(
        <laravel::db::Value<'_> as From<&SensitiveString>>::from(&token),
        laravel::db::Value::Text(Some(SECRET.into()))
    );
}

// ------------------------------------------------------------------ the whole serde data model

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unit;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pair(pub u8, pub String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Empty,
    Wrapped(String),
    Pair(i16, String),
    Named { label: String, size: u16 },
}

fn as_bytes<S: Serializer>(value: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(value)
}

/// Every kind of value serde knows, to walk inside a secret, a snapshot and storage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Everything {
    pub flag: bool,
    pub small: (i8, i16, i32, i64, i128),
    pub unsigned: (u8, u16, u32, u64, u128),
    pub floats: (f32, f64),
    pub letter: char,
    #[serde(serialize_with = "as_bytes")]
    pub bytes: Vec<u8>,
    pub none: Option<u8>,
    pub some: Option<u8>,
    pub unit: (),
    pub unit_struct: Unit,
    pub pair: Pair,
    pub shapes: Vec<Shape>,
    pub map: BTreeMap<u32, String>,
    pub flags: BTreeMap<bool, String>,
    pub text: String,
}

fn everything() -> Everything {
    Everything {
        flag: true,
        small: (-8, -16, -32, -64, -128),
        unsigned: (8, 16, 32, 64, 128),
        floats: (1.5, 2.25),
        letter: 'z',
        bytes: b"raw-bytes".to_vec(),
        none: None,
        some: Some(7),
        unit: (),
        unit_struct: Unit,
        pair: Pair(1, "pair-text".into()),
        shapes: vec![
            Shape::Empty,
            Shape::Wrapped("wrapped-text".into()),
            Shape::Pair(2, "tuple-text".into()),
            Shape::Named {
                label: "named-text".into(),
                size: 3,
            },
        ],
        map: BTreeMap::from([(1, "map-text".into())]),
        flags: BTreeMap::from([(true, "flag-text".into())]),
        text: SECRET.into(),
    }
}

#[derive(Debug, Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Model {
    pub public: Everything,
    pub secret: Sensitive<Everything>,
}

#[laravel::test(app = common::create)]
async fn every_serde_shape_is_walked(_app: Application) -> serde_json::Result<()> {
    let model = Model {
        public: everything(),
        secret: Sensitive::new(everything()),
    };
    // A snapshot keeps the public copy as `serde_json` would write it (bytes as numbers).
    let mut expected = serde_json::to_value(everything())?;
    expected["bytes"] = json!(b"raw-bytes".to_vec());
    assert_eq!(model.snapshot()["public"], expected);
    assert_eq!(model.snapshot()["secret"], REDACTED);
    // Every string and number inside the secret is a secret, bytes as text.
    let redacted = cerebra::redact(
        "raw-bytes wrapped-text named-text map-text flag-text -128 2.25 z",
        &model,
    );
    assert_eq!(
        redacted,
        "[redacted] [redacted] [redacted] [redacted] [redacted] [redacted] [redacted] [redacted]"
    );
    // Storage encrypts the secret and keeps the public copy readable.
    let stored = serde_json::to_value(Stored(Sensitive::new(everything())))?;
    assert!(stored["$cerebra_sensitive"] == 1, "{stored}");
    let restored: Stored<Sensitive<Everything>> = serde_json::from_value(stored)?;
    assert_eq!(restored.expose().text, SECRET);
    Ok(())
}

/// A map keyed by something JSON can't name is written as JSON text in diagnostics.
#[laravel::test]
fn odd_map_keys_are_written_as_json_in_diagnostics() {
    #[derive(Serialize, cerebra::Payload)]
    #[payload(no_validate)]
    struct Keyed {
        map: BTreeMap<Vec<u8>, u8>,
    }
    let keyed = Keyed {
        map: BTreeMap::from([(vec![1, 2], 3)]),
    };
    assert_eq!(keyed.snapshot(), json!({ "map": { "[1,2]": 3 } }));
}
