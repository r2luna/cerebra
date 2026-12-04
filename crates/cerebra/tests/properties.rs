//! Property tests of the security guarantees (ADR 0012 D1), on generated payloads and hostile
//! strings (`common::arbitrary`): unicode, empty, one character, marker-like, JSON-escaped and
//! long.
//!
//! "Nothing shows a secret" is tested as **independence**: the payload's `Debug`, its plain
//! serialization and its snapshot are the same for any two sets of secrets of the same shape,
//! so they can't carry any of them. Redaction is tested directly: once the markers are taken
//! out, what is left of a message holds no declared secret.

#![allow(
    clippy::unused_async,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "async tests that run sync property runners; a damage's position as a fraction"
)]

mod common;

use cerebra::{REDACTED, Sensitive, SensitiveString, Stored};
use common::arbitrary::{
    Account, Secrets, account, any_account, config, long_text, plain, secret_pair, secrets, secrets_of, shape, text,
    unmarked,
};
use laravel::testing::prelude::*;
use proptest::prelude::*;
use proptest::test_runner::TestRunner;
use serde_json::Value;

/// Run `test` on `cases` values of `strategy`, inside the current application (the properties
/// that encrypt need its `APP_KEY`). A failure panics with the shrunk counterexample.
fn check<S: Strategy>(cases: u32, strategy: S, test: impl Fn(S::Value) -> Result<(), TestCaseError>)
where
    S::Value: std::fmt::Debug,
{
    let mut runner = TestRunner::new(config(cases));
    if let Err(error) = runner.run(&strategy, test) {
        panic!("{error}");
    }
}

/// A message made of pieces of the secrets and of other text, in any order: secrets next to
/// each other, inside each other's neighbours, repeated.
fn message(secrets: &Secrets, noise: &[String], order: &[usize]) -> String {
    let pieces: Vec<String> = secrets.texts().into_iter().chain(noise.iter().cloned()).collect();
    if pieces.is_empty() {
        return String::new();
    }
    order
        .iter()
        .map(|index| pieces[index % pieces.len()].as_str())
        .collect()
}

proptest! {
    #![proptest_config(config(256))]

    /// `cerebra::redact` never returns a declared secret: what is left between the markers
    /// holds none, whatever the secrets and the message are made of.
    #[test]
    fn redaction_never_returns_a_secret(
        secrets in secrets(),
        plain in plain(),
        noise in prop::collection::vec(text(), 0..4),
        order in prop::collection::vec(any::<usize>(), 0..12),
    ) {
        let account = account(&plain, &secrets);
        let message = message(&secrets, &noise, &order);
        let redacted = unmarked(&cerebra::redact(&message, &account));
        for secret in secrets.texts() {
            prop_assert!(
                !redacted.contains(&secret),
                "{secret:?} survived in {redacted:?}"
            );
        }
    }

    /// Redacting twice changes nothing (audit L4): markers are never scanned again.
    #[test]
    fn redaction_is_idempotent(
        secrets in secrets(),
        plain in plain(),
        noise in prop::collection::vec(text(), 0..4),
        order in prop::collection::vec(any::<usize>(), 0..12),
    ) {
        let account = account(&plain, &secrets);
        let once = cerebra::redact(&message(&secrets, &noise, &order), &account);
        prop_assert_eq!(cerebra::redact(&once, &account), once);
    }

    /// A secret in any rendering a message may give it is gone (audit M2): as `{:?}` and JSON
    /// quote it, in upper and lower case, and in another Unicode normalization form.
    #[test]
    fn every_rendering_of_a_secret_is_redacted(secret in "[^\u{1}]{1,24}", plain in plain()) {
        use unicode_normalization::UnicodeNormalization as _;

        let secrets = Secrets {
            password: secret.clone(),
            recovery: None,
            pin: 0,
            tokens: Vec::new(),
            api_key: "x".repeat(32),
            backup: None,
        };
        let account = account(&plain, &secrets);
        let renderings = [
            (format!("{secret:?}"), true),
            (serde_json::to_string(&secret).expect("a string serializes"), true),
            (secret.to_uppercase(), false),
            (secret.to_lowercase(), false),
            (secret.nfd().collect(), false),
            (secret.nfc().collect(), false),
        ];
        for (rendering, quoted) in renderings {
            // Use the separator excluded by the generator so the context cannot mimic a secret.
            let redacted = unmarked(&cerebra::redact(&format!("\u{1}{rendering}\u{1}"), &account));
            let content = if quoted { &rendering[1..rendering.len() - 1] } else { &rendering };
            prop_assert!(!redacted.contains(content), "{rendering:?} survived in {redacted:?}");
        }
    }

    /// Over an alphabet with no case, no escapes and no other Unicode forms, redaction is the
    /// slow reference: every byte any occurrence of any secret covers is hidden, each covered
    /// run is one marker, and existing markers are kept (audit L1).
    #[test]
    fn redaction_matches_a_slow_reference(
        values in prop::collection::vec("[0-9_-]{1,6}", 1..5),
        message in "([0-9_ -]{0,12}(\\[redacted\\])?){0,6}",
    ) {
        let secrets = Secrets {
            password: values[0].clone(),
            recovery: None,
            pin: 0,
            tokens: values[1..].to_vec(),
            api_key: "x".repeat(32),
            backup: None,
        };
        let account = account(&common::arbitrary::Plain {
            email: String::new(), name: String::new(), plan: common::arbitrary::Plan::Free,
            tags: Vec::new(), note: None, limits: None,
        }, &secrets);
        let mut all = values.clone();
        all.push("0".into());
        prop_assert_eq!(cerebra::redact(&message, &account), reference(&message, &all));
    }

    /// Redaction changes only what it must: a message without any secret comes back as it is.
    #[test]
    fn redaction_keeps_a_message_without_secrets(secrets in secrets(), plain in plain(), message in text()) {
        prop_assume!(!secrets.texts().iter().any(|secret| shows(&message, secret)));
        prop_assume!(!shows(&message, &format!("{:#x}", secrets.pin)));
        let account = account(&plain, &secrets);
        prop_assert_eq!(cerebra::redact(&message, &account), message);
    }

    /// `Debug` of a payload, and `Display` and `Debug` of each sensitive type, are the same
    /// for any secrets.
    #[test]
    fn debug_and_display_never_depend_on_secrets(plain in plain(), (first, second) in secret_pair()) {
        let (a, b) = (account(&plain, &first), account(&plain, &second));
        prop_assert_eq!(format!("{a:?}"), format!("{b:?}"));
        prop_assert_eq!(format!("{a:#?}"), format!("{b:#?}"));
        prop_assert_eq!(a.password.to_string(), REDACTED);
        prop_assert_eq!(format!("{:?}", a.password), format!("{:?}", b.password));
        prop_assert_eq!(a.pin.to_string(), b.pin.to_string());
        prop_assert_eq!(format!("{:?}", Stored(&a)), format!("{:?}", Stored(&b)));
    }

    /// The plain serialization of a payload (what `serde_json` gives anywhere outside
    /// `Stored`) and its snapshot are the same for any secrets.
    #[test]
    fn serialization_and_snapshots_never_depend_on_secrets(plain in plain(), (first, second) in secret_pair()) {
        let (a, b) = (account(&plain, &first), account(&plain, &second));
        prop_assert_eq!(serde_json::to_value(&a).ok(), serde_json::to_value(&b).ok());
        prop_assert_eq!(serde_json::to_string(&a).ok(), serde_json::to_string(&b).ok());
        prop_assert_eq!(cerebra::__private::snapshot(&a), cerebra::__private::snapshot(&b));
    }

    /// `ct_eq` is equality.
    #[test]
    fn constant_time_equality_is_equality(a in text(), b in text()) {
        let token = SensitiveString::new(a.clone());
        prop_assert_eq!(token.ct_eq(&b), a == b);
        prop_assert!(token.ct_eq(&a));
    }

    /// A sensitive value deserialized from plain input (an HTTP body) is the input, and the
    /// marker is refused rather than taken for a value.
    #[test]
    fn plain_input_is_taken_as_it_is(value in text()) {
        let parsed = serde_json::from_value::<SensitiveString>(Value::String(value.clone()));
        if value == REDACTED {
            prop_assert!(parsed.is_err());
        } else {
            prop_assert_eq!(parsed.map(SensitiveString::into_inner).ok(), Some(value));
        }
    }
}

/// Whether `message` shows `secret` in a form redaction looks for: as it is, as `{:?}`, JSON
/// and `escape_default` quote it, in another Unicode form, or in any case.
fn shows(message: &str, secret: &str) -> bool {
    use unicode_normalization::UnicodeNormalization as _;

    let message = message.to_lowercase();
    let forms = [
        secret.to_owned(),
        secret.nfc().collect(),
        secret.nfd().collect(),
        secret.nfkc().collect(),
        secret.to_uppercase(),
    ];
    forms.iter().any(|form| {
        [
            form.clone(),
            format!("{form:?}").trim_matches('"').to_owned(),
            serde_json::to_string(form)
                .expect("a string serializes")
                .trim_matches('"')
                .to_owned(),
            form.escape_default().to_string(),
        ]
        .iter()
        .any(|rendering| !rendering.is_empty() && message.contains(&rendering.to_lowercase()))
    })
}

/// The slow reference of redaction: each segment between markers, every byte any occurrence of
/// any secret covers, one marker per run.
fn reference(message: &str, secrets: &[String]) -> String {
    message
        .split(REDACTED)
        .map(|segment| {
            let mut covered = vec![false; segment.len()];
            for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
                for start in 0..segment.len() {
                    if segment[start..].starts_with(secret.as_str()) {
                        covered[start..start + secret.len()]
                            .iter_mut()
                            .for_each(|byte| *byte = true);
                    }
                }
            }
            let mut out = String::new();
            let mut index = 0;
            while index < segment.len() {
                if covered[index] {
                    while index < segment.len() && covered[index] {
                        index += 1;
                    }
                    out.push_str(REDACTED);
                } else {
                    out.push_str(&segment[index..=index]);
                    index += 1;
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join(REDACTED)
}

/// `Stored<T>` round-trips any payload exactly, and its JSON holds no plaintext: outside the
/// envelopes it is the same for any secrets, and no distinctive secret is in a ciphertext.
#[laravel::test(app = common::create)]
async fn stored_payloads_round_trip_without_plaintext(_app: Application) {
    let strategy = (plain(), shape()).prop_flat_map(|(plain, shape)| {
        (
            Just(plain),
            secrets_of(shape, long_text()),
            secrets_of(shape, long_text()),
        )
    });
    check(96, strategy, |(plain, first, second)| {
        let (a, b) = (account(&plain, &first), account(&plain, &second));
        let stored = serde_json::to_string(&Stored(&a)).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let restored: Stored<Account> =
            serde_json::from_str(&stored).map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(&restored.0, &a);
        // The redacted serialization holds no secret (the independence property): a secret
        // found there too is plain data that happens to be equal, not a leak.
        let redacted = serde_json::to_string(&a).expect("a payload serializes");
        for secret in first.distinctive() {
            let escaped = serde_json::to_string(&secret).expect("a string serializes");
            let escaped = escaped.trim_matches('"');
            if redacted.contains(escaped) {
                continue;
            }
            prop_assert!(!stored.contains(&secret), "{secret:?} is in {stored}");
            prop_assert!(!stored.contains(escaped), "{secret:?} is in {stored}");
        }
        let other = serde_json::to_value(Stored(&b)).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let stored: Value = serde_json::from_str(&stored).expect("stored JSON");
        prop_assert_eq!(sealed(stored), sealed(other));
        Ok(())
    });
}

/// `value` with every envelope replaced by `"<envelope>"`, after checking it is exactly
/// `{"$cerebra_sensitive": 1, "ciphertext": "<text>"}`.
fn sealed(value: Value) -> Value {
    match value {
        Value::Object(map) if map.contains_key("$cerebra_sensitive") => {
            assert_eq!(map.len(), 2, "{map:?}");
            assert_eq!(map["$cerebra_sensitive"], 1, "{map:?}");
            assert!(map["ciphertext"].is_string(), "{map:?}");
            Value::String("<envelope>".into())
        }
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, value)| (key, sealed(value))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(sealed).collect()),
        other => other,
    }
}

/// How a stored payload is damaged.
#[derive(Debug, Clone)]
enum Damage {
    /// Cut at a fraction of its length.
    Truncate(f64),
    /// One character replaced.
    Replace { at: f64, with: char },
    /// One byte of a ciphertext's encrypted value, IV or MAC flipped.
    Flip { envelope: usize, part: usize, byte: usize },
    /// An envelope replaced with another JSON value.
    Swap { envelope: usize, with: usize },
}

fn damage() -> impl Strategy<Value = Damage> {
    prop_oneof![
        (0.0..1.0f64).prop_map(Damage::Truncate),
        ((0.0..1.0f64), any::<char>()).prop_map(|(at, with)| Damage::Replace { at, with }),
        (any::<usize>(), 0..3usize, any::<usize>()).prop_map(|(envelope, part, byte)| Damage::Flip {
            envelope,
            part,
            byte
        }),
        (any::<usize>(), 0..8usize).prop_map(|(envelope, with)| Damage::Swap { envelope, with }),
    ]
}

/// The paths of every envelope in `value`.
fn envelopes(value: &Value, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(map) if map.contains_key("$cerebra_sensitive") => found.push(path.clone()),
        Value::Object(map) => {
            for (key, item) in map {
                path.push(key.clone());
                envelopes(item, path, found);
                path.pop();
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                envelopes(item, path, found);
                path.pop();
            }
        }
        _ => {}
    }
}

fn at_path<'a>(value: &'a mut Value, path: &[String]) -> &'a mut Value {
    path.iter().fold(value, |value, key| match value {
        Value::Array(items) => &mut items[key.parse::<usize>().expect("an index")],
        other => &mut other[key.as_str()],
    })
}

fn flipped(ciphertext: &str, part: usize, byte: usize) -> String {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    let mut parts: Value = serde_json::from_slice(&STANDARD.decode(ciphertext).expect("base64")).expect("JSON");
    let name = ["value", "iv", "mac"][part];
    let Some(text) = parts[name].as_str() else {
        return ciphertext.to_owned();
    };
    let mut bytes = if name == "mac" {
        text.as_bytes().to_vec()
    } else {
        STANDARD.decode(text).expect("base64")
    };
    if bytes.is_empty() {
        return ciphertext.to_owned();
    }
    let index = byte % bytes.len();
    bytes[index] ^= if name == "mac" { 0x05 } else { 0x01 };
    parts[name] = if name == "mac" {
        Value::String(String::from_utf8(bytes).expect("an ASCII MAC"))
    } else {
        Value::String(STANDARD.encode(bytes))
    };
    STANDARD.encode(parts.to_string())
}

/// The stored JSON of `account`, damaged.
fn damaged(stored: &str, damage: &Damage) -> String {
    match *damage {
        Damage::Truncate(at) => {
            let cut = ((stored.len() as f64) * at) as usize;
            let cut = (0..=cut)
                .rev()
                .find(|index| stored.is_char_boundary(*index))
                .unwrap_or(0);
            stored[..cut].to_owned()
        }
        Damage::Replace { at, with } => {
            let chars: Vec<char> = stored.chars().collect();
            let index = (((chars.len() as f64) * at) as usize).min(chars.len().saturating_sub(1));
            chars
                .iter()
                .enumerate()
                .map(|(position, character)| if position == index { with } else { *character })
                .collect()
        }
        Damage::Flip { envelope, part, byte } => {
            let mut value: Value = serde_json::from_str(stored).expect("stored JSON");
            let mut found = Vec::new();
            envelopes(&value, &mut Vec::new(), &mut found);
            let path = &found[envelope % found.len()];
            let target = at_path(&mut value, path);
            let ciphertext = target["ciphertext"].as_str().expect("a ciphertext").to_owned();
            target["ciphertext"] = Value::String(flipped(&ciphertext, part, byte));
            value.to_string()
        }
        Damage::Swap { envelope, with } => {
            let mut value: Value = serde_json::from_str(stored).expect("stored JSON");
            let mut found = Vec::new();
            envelopes(&value, &mut Vec::new(), &mut found);
            let path = &found[envelope % found.len()];
            let target = at_path(&mut value, path);
            let ciphertext = target["ciphertext"].clone();
            *target = [
                Value::Null,
                Value::from(REDACTED),
                Value::from(7),
                serde_json::json!([]),
                serde_json::json!({ "$cerebra_sensitive": 2, "ciphertext": ciphertext }),
                serde_json::json!({ "$cerebra_sensitive": 1 }),
                serde_json::json!({ "$cerebra_sensitive": 1, "ciphertext": ciphertext, "extra": 1 }),
                serde_json::json!({ "$cerebra_sensitive": "1", "ciphertext": ciphertext }),
            ][with % 8]
                .clone();
            value.to_string()
        }
    }
}

/// A tampered, truncated or malformed stored payload fails cleanly: no panic, and an error that
/// quotes no secret. A damaged envelope (a flipped byte of its ciphertext, a cut, a wrong
/// version or shape) always fails, and so does an envelope replaced by a plain value (strict
/// restore, ADR 0012 D6); a change elsewhere never alters a secret.
#[laravel::test(app = common::create)]
async fn damaged_stored_payloads_fail_cleanly(_app: Application) {
    let strategy =
        (plain(), shape()).prop_flat_map(|(plain, shape)| (Just(plain), secrets_of(shape, long_text()), damage()));
    check(192, strategy, |(plain, secrets, damage)| {
        let original = account(&plain, &secrets);
        let stored = serde_json::to_string(&Stored(&original)).expect("stored");
        let damaged = damaged(&stored, &damage);
        let restored = serde_json::from_str::<Stored<Account>>(&damaged);
        if let Err(error) = &restored {
            let message = error.to_string();
            for secret in secrets.distinctive() {
                prop_assert!(!message.contains(&secret), "{secret:?} is in {message}");
            }
        }
        match (&damage, restored) {
            (Damage::Truncate(_) | Damage::Flip { .. }, restored) => {
                prop_assert!(restored.is_err() || damaged == stored, "{damage:?} was accepted");
            }
            // `null` restores an `Option` as `None`: what an absent secret is stored as.
            (Damage::Swap { with: 0, .. }, _) | (Damage::Replace { .. }, Err(_)) => {}
            (Damage::Swap { .. }, restored) => {
                prop_assert!(restored.is_err(), "a replaced envelope was accepted");
            }
            (Damage::Replace { .. }, Ok(restored)) => {
                prop_assert_eq!(&restored.password, &original.password);
                // An optional secret whose key was damaged is absent, so `None`, as `null` is:
                // a secret can be dropped this way, never replaced (ADR 0012 D6).
                prop_assert!(restored.recovery.is_none() || restored.recovery == original.recovery);
                prop_assert_eq!(&restored.tokens, &original.tokens);
                prop_assert_eq!(&restored.profile.api_key, &original.profile.api_key);
                prop_assert!(restored.profile.backup.is_none() || restored.profile.backup == original.profile.backup);
                prop_assert_eq!(restored.pin.expose(), original.pin.expose());
            }
        }
        Ok(())
    });
}

/// Any payload, including its options, enums and nested payloads, round-trips through
/// `Stored` exactly: the form a queued job and a durable run keep.
#[laravel::test(app = common::create)]
async fn any_payload_round_trips_through_stored(_app: Application) {
    check(128, any_account(), |account| {
        let json = serde_json::to_string(&Stored(&account)).map_err(|error| TestCaseError::fail(error.to_string()))?;
        let restored: Stored<Account> =
            serde_json::from_str(&json).map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(restored.0, account);
        Ok(())
    });
}

/// A `Sensitive<T>` of any JSON shape round-trips through `Stored`.
#[laravel::test(app = common::create)]
async fn sensitive_values_of_any_shape_round_trip(_app: Application) {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        text().prop_map(Value::from),
    ];
    let shaped = leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::btree_map(text(), inner, 0..4).prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    });
    check(128, shaped, |value| {
        // The one value that can't be stored: the marker, which restoring refuses.
        prop_assume!(value.as_str() != Some(REDACTED));
        let json = serde_json::to_string(&Stored(Sensitive::new(value.clone())))
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        let restored: Stored<Sensitive<Value>> =
            serde_json::from_str(&json).map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(restored.0.into_inner(), value);
        Ok(())
    });
}
