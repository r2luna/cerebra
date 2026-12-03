//! The security audit's reproductions, inverted into regression tests (ADR 0012 D6–D9):
//! `.reference/security-audit/report.md` and `scratch/tests/{storage,redaction}.rs`. Panics
//! (M1) are in `tests/panics.rs`; generators in `tests/generator_paths.rs`.

#![allow(
    clippy::unused_async,
    clippy::missing_errors_doc,
    reason = "fixtures stand in for user code"
)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use cerebra::{REDACTED, Sensitive, SensitiveString, Stored};
use laravel::http::Request;
use laravel::testing::prelude::*;
use laravel::validation::Validate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct ResetPassword {
    pub email: String,
    pub reset_token: SensitiveString,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Webhook {
    pub url: String,
    pub signing_secret: SensitiveString,
}

fn leaked_envelope(token: &str) -> Value {
    serde_json::to_value(Stored(ResetPassword {
        email: "victim@example.com".into(),
        reset_token: token.into(),
    }))
    .expect("stored")["reset_token"]
        .clone()
}

// ================================================================== H1: no decryption oracle

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct ChangePin {
    #[validate(required, same(current_pin_check))]
    pub current_pin: SensitiveString,
    pub current_pin_check: String,
}

static CHANGED: AtomicUsize = AtomicUsize::new(0);

#[cerebra::action]
pub async fn change_pin(_payload: &mut ChangePin) {
    CHANGED.fetch_add(1, Ordering::SeqCst);
}

async fn store(request: Request) -> laravel::Result<&'static str> {
    let mut payload = request.parse::<ChangePin>()?;
    change_pin::run(&mut payload).await?;
    Ok("changed")
}

fn routed() -> Application {
    common::configure()
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route.post("/pin", store);
                })
                .api(|route| {
                    route.post("/pin", store);
                });
        })
        .create()
}

/// An envelope taken from a jobs or workflow row is refused as input, whatever carries it:
/// deserializing outside `Stored` never decrypts, so no rule can compare its plaintext and the
/// server can't be used to read or replay it. The audit recovered a PIN in 10k guesses.
#[laravel::test(app = routed)]
async fn an_envelope_in_input_is_never_opened(app: Application) {
    let leaked = leaked_envelope("4831");
    let body = json!({ "current_pin": leaked, "current_pin_check": "4831" });
    let error = serde_json::from_value::<ChangePin>(body.clone()).expect_err("an envelope from input");
    assert!(error.to_string().contains("is reserved"), "{error}");

    let before = CHANGED.load(Ordering::SeqCst);
    let response = app.post("/api/pin").json(&body).await;
    assert_eq!(response.status().as_u16(), 422, "{}", response.text());

    let ciphertext = leaked["ciphertext"].as_str().expect("a ciphertext").to_owned();
    let form = app
        .post("/pin")
        .from("/pin")
        .form([
            ("current_pin[$cerebra_sensitive]", "1"),
            ("current_pin[ciphertext]", ciphertext.as_str()),
            ("current_pin_check", "4831"),
        ])
        .await;
    assert!(
        form.status().is_redirection() || form.status().as_u16() == 422,
        "{}",
        form.status()
    );
    assert_eq!(CHANGED.load(Ordering::SeqCst), before, "the action never ran");

    // `cerebra:run` decodes its JSON input the same way.
    let runner = cerebra::registry::actions()
        .into_iter()
        .find(|info| info.path.ends_with("::change_pin"))
        .and_then(|info| (info.runner)())
        .expect("change_pin runs from JSON");
    let error = runner.run(body).await.expect_err("refused");
    assert!(!format!("{error:#}").contains("4831"), "{error:#}");
    assert_eq!(CHANGED.load(Ordering::SeqCst), before);
}

/// Inside `Stored`, envelopes still open: the queue and the durable store keep working.
#[laravel::test(app = common::create)]
async fn a_stored_payload_still_restores(_app: Application) -> serde_json::Result<()> {
    let stored = serde_json::to_value(Stored(ResetPassword {
        email: "a@b.c".into(),
        reset_token: "synthetic-token".into(),
    }))?;
    let restored: Stored<ResetPassword> = serde_json::from_value(stored)?;
    assert_eq!(restored.reset_token.expose(), "synthetic-token");
    Ok(())
}

// ================================================================== L3: strict restore

/// A plain value in place of a stored secret is refused: a stored secret can't be replaced
/// without the key.
#[laravel::test(app = common::create)]
async fn a_plain_value_never_replaces_a_stored_secret(_app: Application) {
    let plain = json!({ "email": "victim@example.com", "reset_token": "attacker-chosen" });
    let error = serde_json::from_value::<Stored<ResetPassword>>(plain)
        .expect_err("strict")
        .to_string();
    assert!(error.contains("isn't an envelope"), "{error}");
    assert!(!error.contains("attacker-chosen"), "{error}");
}

/// Known limitation (ADR 0012 D6): an envelope moved between fields or payload types of the
/// same application still opens, since serde gives a value no path to bind it to. It needs
/// write access to the jobs or workflow tables, which already allows replacing the job.
#[laravel::test(app = common::create)]
async fn an_envelope_moved_between_payloads_still_opens(_app: Application) {
    let forged = json!({ "url": "https://attacker.example/hook", "signing_secret": leaked_envelope("victim-token") });
    let restored: Stored<Webhook> = serde_json::from_value(forged).expect("not bound");
    assert_eq!(restored.signing_secret.expose(), "victim-token");
}

/// The job row's step key isn't read back: a forged one can't be chosen (L3).
#[test]
fn a_job_row_never_sets_the_step_key() {
    let run: cerebra::CurrentRun = serde_json::from_value(json!({
        "procedure": "app::Checkout",
        "run_id": "01938f5e-7a1c-7c2e-9d3a-6b5f4e3d2c1b",
        "step_key": "forged",
    }))
    .expect("a run");
    assert_eq!(run.step_key, None);
}

// ================================================================== L2: 422 field names

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Labels {
    #[validate(each(max_length(3)))]
    pub by_token: BTreeMap<String, String>,
    pub api_key: SensitiveString,
}

#[cerebra::action]
pub async fn label(_labels: &mut Labels) {}

/// A map keyed by a secret names its entries' errors after the key: the field names of a 422
/// are redacted too.
#[laravel::test(app = common::create)]
async fn field_names_of_a_422_are_redacted(_app: Application) {
    let secret = "synthetic-api-key-123";
    let mut payload = Labels {
        by_token: BTreeMap::from([(secret.to_owned(), "too long".to_owned())]),
        api_key: secret.into(),
    };
    let error = label::run(&mut payload).await.expect_err("too long");
    let Some(cerebra::Error::InvalidPayload { errors, .. }) = error.downcast_ref::<cerebra::Error>() else {
        panic!("{error}");
    };
    let fields: Vec<&String> = errors.errors().keys().collect();
    assert!(fields.iter().all(|field| !field.contains(secret)), "{fields:?}");
    assert!(fields.iter().any(|field| field.contains(REDACTED)), "{fields:?}");
    assert!(!format!("{error:#}").contains(secret));
}

// ================================================================== M2: renderings

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Login {
    pub email: String,
    pub password: SensitiveString,
}

fn login(password: &str) -> Login {
    Login {
        email: "john@example.com".into(),
        password: password.into(),
    }
}

/// `{:?}` escapes `"`, `\`, control characters and some Unicode: the escaped form is redacted.
#[test]
fn debug_quoted_secrets_are_redacted() {
    for password in [
        r#"hunter"2"#,
        r"C:\pass\word",
        "line1\nline2",
        "tab\there",
        "zero\u{200b}width",
        "hunter2pass",
    ] {
        let payload = login(password);
        let message = format!("credentials {:?} rejected", payload.password.expose());
        assert_eq!(
            cerebra::redact(&message, &payload),
            "credentials \"[redacted]\" rejected",
            "{password:?}"
        );
    }
}

/// A JSON rendering (an HTTP client echoing the request body) is redacted.
#[test]
fn json_quoted_secrets_are_redacted() {
    let payload = login(r#"pa"ss\word"#);
    let body = json!({ "password": payload.password.expose() }).to_string();
    let redacted = cerebra::redact(&format!("upstream refused {body}"), &payload);
    assert_eq!(redacted, r#"upstream refused {"password":"[redacted]"}"#);
}

/// Other Unicode forms and other cases are redacted.
#[test]
fn other_unicode_forms_and_case_are_redacted() {
    let payload = login("\u{e9}t\u{e9}-secret");
    for message in [
        "bad password e\u{301}te\u{301}-secret".to_owned(),
        format!("bad password {}", payload.password.expose().to_uppercase()),
        "bad password \u{e9}T\u{e9}-SeCrEt".to_owned(),
    ] {
        assert_eq!(
            cerebra::redact(&message, &payload),
            "bad password [redacted]",
            "{message:?}"
        );
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Reading {
    pub dose: Sensitive<f32>,
    pub pin: Sensitive<u32>,
}

/// An `f32` widened to `f64`, exponent forms and hex are redacted.
#[test]
fn widened_or_formatted_numbers_are_redacted() {
    let payload = Reading {
        dose: Sensitive::new(0.7),
        pin: Sensitive::new(4_111),
    };
    for message in [
        format!("dose {} refused", f64::from(*payload.dose.expose())),
        format!("dose {:e} refused", payload.dose.expose()),
        format!("pin {:#x} refused", payload.pin.expose()),
        format!("pin {:x} refused", payload.pin.expose()),
        format!("pin {} refused", payload.pin.expose()),
    ] {
        let redacted = cerebra::redact(&message, &payload);
        assert!(redacted.contains(REDACTED), "{message} -> {redacted}");
        assert!(
            !redacted.contains("0.69999") && !redacted.contains("100f") && !redacted.contains("4111"),
            "{redacted}"
        );
    }
}

// ================================================================== L1, L4

#[derive(Debug, Clone, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Card {
    pub cvv: Sensitive<String>,
    pub number: SensitiveString,
}

/// A shorter secret overlapping the start of a longer one no longer uncovers its tail.
#[test]
fn overlapping_secrets_are_covered_together() {
    let payload = Card {
        cvv: Sensitive::new("734".to_owned()),
        number: "4111-1111-1111-1111".into(),
    };
    assert_eq!(
        cerebra::redact("record 734111-1111-1111-1111 refused", &payload),
        "record [redacted] refused"
    );
}

/// Redacting twice changes nothing, even for a secret that is part of the marker.
#[test]
fn redaction_is_idempotent() {
    let payload = login("act");
    let once = cerebra::redact("token act refused", &payload);
    assert_eq!(once, "token [redacted] refused");
    assert_eq!(cerebra::redact(&once, &payload), once);
}

/// Unchanged and documented (README, "Known limitations"): a one-character secret redacts
/// every occurrence of it.
#[test]
fn a_one_character_secret_redacts_every_occurrence() {
    let payload = login("e");
    assert_eq!(cerebra::redact("user found", &payload), "us[redacted]r found");
}

// ================================================================== M3: cost

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct Bulk {
    #[validate(each(min_length(40)))]
    pub tokens: Vec<SensitiveString>,
}

fn bulk(count: usize) -> Bulk {
    Bulk {
        tokens: (0..count)
            .map(|index| SensitiveString::new(format!("t{index:07}")))
            .collect(),
    }
}

/// The 422 path's redaction stays within budget: over the caps it withholds at once (fail
/// closed); under them, one matcher serves every message. The budget is the audit's for a
/// release build, and ten times that in a debug build.
#[laravel::test(app = common::create)]
async fn redacting_a_422_stays_within_budget(_app: Application) {
    let budget = if cfg!(debug_assertions) {
        std::time::Duration::from_secs(4)
    } else {
        std::time::Duration::from_millis(200)
    };
    for (count, withheld) in [(150_000, true), (2_000, false)] {
        let payload = bulk(count);
        let secrets = cerebra::Payload::__secrets(&payload);
        let messages: Vec<String> = (0..1_000)
            .map(|index| format!("The tokens.{index} field t{index:07} is too short."))
            .collect();
        let started = std::time::Instant::now();
        let redacted: Vec<String> = messages.iter().map(|message| secrets.redact(message)).collect();
        let took = started.elapsed();
        assert!(took < budget, "{count} secrets, 1000 messages: {took:?}");
        if withheld {
            assert!(redacted.iter().all(|message| message == cerebra::WITHHELD));
        } else {
            assert_eq!(redacted[1], "The tokens.1 field [redacted] is too short.");
        }
    }
}
