//! Generated payloads and hostile strings for the property tests (ADR 0012): a payload with
//! every shape of sensitive value (plain, optional, in a list, numeric, in a nested payload)
//! next to plain nested structs, options and enums.

#![allow(dead_code)]

use cerebra::{REDACTED, Sensitive, SensitiveString};
use proptest::prelude::*;
use serde::{Deserialize, Serialize};

/// A nested payload with secrets of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Profile {
    pub name: String,
    pub api_key: SensitiveString,
    pub backup: Option<Sensitive<String>>,
}

/// A plain enum, in every variant shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Plan {
    Free,
    Paid { seats: u32 },
    Custom(String),
}

/// The payload the properties run on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Account {
    pub email: String,
    pub password: SensitiveString,
    pub recovery: Option<SensitiveString>,
    pub pin: Sensitive<u64>,
    pub tokens: Vec<SensitiveString>,
    pub profile: Profile,
    pub plan: Plan,
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub limits: Option<Vec<Option<i64>>>,
}

/// An account's secrets, as plain values.
#[derive(Debug, Clone)]
pub struct Secrets {
    pub password: String,
    pub recovery: Option<String>,
    pub pin: u64,
    pub tokens: Vec<String>,
    pub api_key: String,
    pub backup: Option<String>,
}

impl Secrets {
    /// Every secret as text, the empty ones left out: an empty string hides nothing.
    pub fn texts(&self) -> Vec<String> {
        let mut texts = vec![self.password.clone(), self.pin.to_string(), self.api_key.clone()];
        texts.extend(self.recovery.clone());
        texts.extend(self.tokens.clone());
        texts.extend(self.backup.clone());
        texts.retain(|text| !text.is_empty());
        texts
    }

    /// The secrets long enough that finding one by chance in other text, such as a ciphertext,
    /// is out of the question: a leak, not a coincidence.
    pub fn distinctive(&self) -> Vec<String> {
        self.texts()
            .into_iter()
            .filter(|text| text.chars().count() >= 24)
            .collect()
    }
}

/// The plain (non-sensitive) part of an account.
#[derive(Debug, Clone)]
pub struct Plain {
    pub email: String,
    pub name: String,
    pub plan: Plan,
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub limits: Option<Vec<Option<i64>>>,
}

/// The account made of `plain` and `secrets`.
pub fn account(plain: &Plain, secrets: &Secrets) -> Account {
    Account {
        email: plain.email.clone(),
        password: secrets.password.clone().into(),
        recovery: secrets.recovery.clone().map(SensitiveString::new),
        pin: Sensitive::new(secrets.pin),
        tokens: secrets.tokens.iter().cloned().map(SensitiveString::new).collect(),
        profile: Profile {
            name: plain.name.clone(),
            api_key: secrets.api_key.clone().into(),
            backup: secrets.backup.clone().map(Sensitive::new),
        },
        plan: plain.plan.clone(),
        tags: plain.tags.clone(),
        note: plain.note.clone(),
        limits: plain.limits.clone(),
    }
}

/// Text that is hostile to redaction and storage: unicode of any kind (`\u{1}` aside: the
/// properties use it as a separator), the empty string, one character, the redaction marker
/// and pieces of it, the envelope key, JSON-escaped text, and long repetitive text.
pub fn text() -> BoxedStrategy<String> {
    prop_oneof![
        4 => "[^\u{1}]{0,24}",
        1 => Just(String::new()),
        1 => "[^\u{1}]",
        2 => prop::sample::select(vec![
            REDACTED, "redacted", "[", "]", "d]", "[red", "acted]", "$cerebra_sensitive", "ciphertext",
            "\"", "\\", "\\\"", "\\u0000", "null", "{}", "\u{feff}", "e\u{301}", "👩‍👩‍👧",
        ])
        .prop_map(str::to_owned),
        1 => "[^\u{1}]{0,12}".prop_map(|text| serde_json::to_string(&text).expect("a string serializes")),
        1 => ("[^\u{1}]{1,3}", 500..3_000usize).prop_map(|(text, times)| text.repeat(times)),
    ]
    .boxed()
}

/// Text that is mostly distinctive: long enough to stand out in a ciphertext.
pub fn long_text() -> BoxedStrategy<String> {
    prop_oneof![
        3 => "[^\u{1}]{24,64}",
        1 => ("[^\u{1}]{1,4}", 30..200usize).prop_map(|(text, times)| text.repeat(times)),
        1 => "[^\u{1}]{0,24}".prop_map(|text| format!("{REDACTED}{text}{REDACTED}{text}{REDACTED}")),
    ]
    .boxed()
}

/// The shape of an account's secrets: which options are set, and how many tokens.
pub type Shape = (bool, bool, usize);

pub fn shape() -> impl Strategy<Value = Shape> {
    (any::<bool>(), any::<bool>(), 0..4usize)
}

/// Secrets of `shape`, made of `text`.
pub fn secrets_of<S: Strategy<Value = String> + Clone>(shape: Shape, text: S) -> impl Strategy<Value = Secrets> {
    let (recovery, backup, tokens) = shape;
    (
        text.clone(),
        text.clone().prop_map(move |text| recovery.then_some(text)),
        any::<u64>(),
        prop::collection::vec(text.clone(), tokens),
        text.clone(),
        text.prop_map(move |text| backup.then_some(text)),
    )
        .prop_map(|(password, recovery, pin, tokens, api_key, backup)| Secrets {
            password,
            recovery,
            pin,
            tokens,
            api_key,
            backup,
        })
}

/// Any secrets.
pub fn secrets() -> impl Strategy<Value = Secrets> {
    shape().prop_flat_map(|shape| secrets_of(shape, text()))
}

/// Two sets of secrets of the same shape, for "the output doesn't depend on the secrets".
pub fn secret_pair() -> impl Strategy<Value = (Secrets, Secrets)> {
    shape().prop_flat_map(|shape| (secrets_of(shape, text()), secrets_of(shape, text())))
}

/// A plain enum value.
pub fn plan() -> impl Strategy<Value = Plan> {
    prop_oneof![
        Just(Plan::Free),
        any::<u32>().prop_map(|seats| Plan::Paid { seats }),
        text().prop_map(Plan::Custom),
    ]
}

/// The plain part of an account.
pub fn plain() -> impl Strategy<Value = Plain> {
    (
        text(),
        text(),
        plan(),
        prop::collection::vec(text(), 0..4),
        prop::option::of(text()),
        prop::option::of(prop::collection::vec(prop::option::of(any::<i64>()), 0..4)),
    )
        .prop_map(|(email, name, plan, tags, note, limits)| Plain {
            email,
            name,
            plan,
            tags,
            note,
            limits,
        })
}

/// A whole account.
pub fn any_account() -> impl Strategy<Value = Account> {
    (plain(), secrets()).prop_map(|(plain, secrets)| account(&plain, &secrets))
}

/// The configuration of every property: enough cases to find a counterexample, few enough
/// for the test suite's time, and no regression files written into the source tree.
pub fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// `text` with every redaction marker replaced by `\u{1}`: what is left of the input.
pub fn unmarked(text: &str) -> String {
    text.replace(REDACTED, "\u{1}")
}
