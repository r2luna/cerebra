//! Sensitive values: redacted everywhere, readable with `expose()`, encrypted at rest.
//!
//! Port of PHP Brain's `SensitiveValue` and `#[Sensitive]` (ADR 0002).
//!
//! A sensitive wrapper serializes as the newtype struct `"$cerebra::Sensitive"` around a
//! `Hidden` value, which writes `"[redacted]"` unless it receives a one-shot token. Only
//! Cerebra's own serializer (`walker`) hands out that token, immediately before calling the
//! wrapper, to reveal the value while collecting secrets or storing the payload. Every other
//! serializer (`serde_json`, Laravel's queue, a log formatter, or a `serde_json` call inside a
//! user's serde hook running in the middle of a Cerebra walk) only ever sees `"[redacted]"`.

mod nested;
mod secrets;
mod walker;

use std::cell::Cell;
use std::fmt;
use std::ops::Deref;

use serde::de::{DeserializeOwned, Error as _};
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

pub use nested::{Collect, Nested, NestedPayload, NotNested};
pub use secrets::{Secrets, WITHHELD};
use walker::{WalkError, Walker};

/// What a sensitive value shows instead of itself.
pub const REDACTED: &str = "[redacted]";

/// The newtype-struct name a sensitive wrapper serializes as.
pub(crate) const HIDDEN: &str = "$cerebra::Sensitive";

/// The newtype-struct name a [`Stored`] value serializes as.
pub(crate) const STORED: &str = "$cerebra::Stored";

/// The stored form of a sensitive value: `{"$cerebra_sensitive": 1, "ciphertext": ".."}`.
const ENVELOPE: &str = "$cerebra_sensitive";
const CIPHERTEXT: &str = "ciphertext";
const VERSION: u64 = 1;

/// What Cerebra's serializer hands the wrapper it is about to call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Token {
    /// A sensitive wrapper writes its real value.
    Reveal,
    /// A [`Stored`] value writes its payload as is, for the walker to handle.
    Transparent,
}

thread_local! {
    static TOKEN: Cell<Option<Token>> = const { Cell::new(None) };

    /// Why Cerebra's own deserializer last refused a sensitive value: a fixed, known-safe text,
    /// which `Stored` may report instead of an error whose text it can't trust.
    static REFUSED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };

    /// How many `Stored` values are being restored on this thread: envelopes are opened only
    /// then (ADR 0012 D6). Deserializing is synchronous, so the scope can't leak across tasks.
    static TRUSTED: Cell<u32> = const { Cell::new(0) };
}

/// Run `work` as the restoring of a stored payload, from trusted storage: its envelopes are
/// opened, and a plain value in place of one is refused.
fn trusted<R>(work: impl FnOnce() -> R) -> R {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            TRUSTED.set(TRUSTED.get().saturating_sub(1));
        }
    }
    TRUSTED.set(TRUSTED.get().saturating_add(1));
    let _leave = Leave;
    work()
}

/// Refuse a sensitive value for `reason`, a fixed text that never contains the value.
fn refused<E: serde::de::Error>(reason: String) -> E {
    let error = E::custom(&reason);
    REFUSED.set(Some(reason));
    error
}

/// Run `work` with `token` waiting for the first wrapper it calls; it never outlives `work`.
pub(crate) fn handing<R>(token: Option<Token>, work: impl FnOnce() -> R) -> R {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            TOKEN.set(None);
        }
    }
    TOKEN.set(token);
    let _clear = Clear;
    work()
}

/// Take the waiting token; `true` if it was `expected`. Any token is used up, so nothing
/// called later can find it.
fn received(expected: Token) -> bool {
    TOKEN.take() == Some(expected)
}

/// A string that never shows itself: `Debug`, `Display` and JSON print `[redacted]`.
///
/// It derives `laravel::Newtype`, so `#[validate(..)]` rules run against the real value. Read
/// it with [`expose`](Self::expose). In a [`Stored`] payload it is encrypted with the
/// application's key.
///
/// Its `PartialEq` compares the real values with `==`, which isn't constant-time: compare a
/// secret against user input with [`ct_eq`](Self::ct_eq).
///
/// `laravel::Newtype` also makes it usable as a route parameter and as a query binding, and
/// both use the **real value** (ADR 0002, "Known limitations"): don't pass it to `route!` or
/// bind it in `db::query!` unless that's what you mean.
///
/// ```
/// use cerebra::SensitiveString;
///
/// let password = SensitiveString::new("secret123");
/// assert_eq!(format!("{password:?} {password}"), "[redacted] [redacted]");
/// assert_eq!(serde_json::to_string(&password).unwrap(), r#""[redacted]""#);
/// assert_eq!(password.expose(), "secret123");
/// ```
#[derive(Clone, Default, PartialEq, Eq, Hash, laravel::Newtype)]
pub struct SensitiveString(String);

impl SensitiveString {
    /// Wrap a value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The real value. Every read of a secret goes through here, so it's easy to audit.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Unwrap the real value.
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }

    /// Whether the value equals `other`, in time that depends on their lengths only, not on
    /// where they first differ: compare a token or a code with this, not `==`, whose time
    /// tells an attacker how many leading bytes were right (audit I3). The length itself isn't
    /// hidden.
    ///
    /// ```
    /// let token = cerebra::SensitiveString::new("synthetic-token");
    /// assert!(token.ct_eq("synthetic-token"));
    /// assert!(!token.ct_eq("synthetic-tokeN"));
    /// ```
    #[must_use]
    pub fn ct_eq(&self, other: &str) -> bool {
        let (value, other) = (self.0.as_bytes(), other.as_bytes());
        let difference = value
            .iter()
            .zip(other)
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b));
        value.len() == other.len() && std::hint::black_box(difference) == 0
    }
}

impl From<String> for SensitiveString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SensitiveString {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Any value that never shows itself. Use it for values without `#[validate(..)]` rules; for
/// validated strings use [`SensitiveString`] (ADR 0002). Every string and number inside counts
/// as a secret.
///
/// ```
/// use cerebra::Sensitive;
///
/// let pin = Sensitive::new(4111_u32);
/// assert_eq!(format!("{pin:?}"), "[redacted]");
/// assert_eq!(*pin.expose(), 4111);
/// ```
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Sensitive<T>(T);

impl<T> Sensitive<T> {
    /// Wrap a value.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// The real value.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }

    /// Unwrap the real value.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.0
    }
}

macro_rules! redacting {
    ($([$($generics:tt)*] $ty:ty, $inner:ty, $make:expr;)*) => {$(
        impl<$($generics)*> fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(REDACTED)
            }
        }

        impl<$($generics)*> fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(REDACTED)
            }
        }

        impl<$($generics)*> Serialize for $ty where $inner: Serialize {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_newtype_struct(HIDDEN, &Hidden(&self.0))
            }
        }

        impl<'de, $($generics)*> Deserialize<'de> for $ty where $inner: DeserializeOwned {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                deserialize_secret(deserializer).map($make)
            }
        }

        impl<$($generics)*> sealed::Sealed for $ty {}
        impl<$($generics)*> Redacted for $ty {}
    )*};
}

redacting! {
    [] SensitiveString, String, SensitiveString;
    [T] Sensitive<T>, T, Sensitive;
}

mod sealed {
    pub trait Sealed {}
}

/// A type whose `Debug`, `Display` and `Serialize` never show a secret, and whose secrets
/// Cerebra can collect and encrypt: [`SensitiveString`], [`Sensitive<T>`], and `Option`, `Vec`
/// or `Box` of them. Sealed: wrap your own type in `Sensitive<T>` instead (ADR 0002 D2).
#[diagnostic::on_unimplemented(
    message = "a `#[sensitive]` field of type `{Self}` would show its value",
    label = "this type prints and serializes its value",
    note = "use `cerebra::SensitiveString` (validatable) or `cerebra::Sensitive<T>`"
)]
pub trait Redacted: sealed::Sealed {}

impl<T: Redacted> sealed::Sealed for Option<T> {}
impl<T: Redacted> Redacted for Option<T> {}
impl<T: Redacted> sealed::Sealed for Vec<T> {}
impl<T: Redacted> Redacted for Vec<T> {}
impl<T: Redacted> sealed::Sealed for Box<T> {}
impl<T: Redacted> Redacted for Box<T> {}

/// A sensitive wrapper's contents: the real value for Cerebra's serializer, `[redacted]` for
/// any other.
struct Hidden<'a, T: ?Sized>(&'a T);

/// What a [`Hidden`] value writes. A serde-derived enum, so the choice isn't a branch in a
/// function generic over the serializer.
#[derive(Serialize)]
#[serde(untagged)]
enum Shown<'a, T: ?Sized> {
    Plain(&'a T),
    Redacted(&'static str),
}

impl<T: Serialize + ?Sized> Hidden<'_, T> {
    fn shown(&self) -> Shown<'_, T> {
        if received(Token::Reveal) {
            Shown::Plain(self.0)
        } else {
            Shown::Redacted(REDACTED)
        }
    }
}

impl<T: Serialize + ?Sized> Serialize for Hidden<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.shown().serialize(serializer)
    }
}

fn deserialize_secret<'de, T: DeserializeOwned, D: Deserializer<'de>>(deserializer: D) -> Result<T, D::Error> {
    // Errors never quote the input: a type mismatch would otherwise print the secret.
    let value =
        Value::deserialize(deserializer).map_err(|_| refused("a sensitive value isn't valid JSON".to_owned()))?;
    let plain = restored(value).map_err(refused)?;
    T::deserialize(plain).map_err(|_| refused("a sensitive value doesn't match its type".to_owned()))
}

/// The plain JSON of a sensitive value as received (ADR 0012 D6):
///
/// - while a [`Stored`] value is restored, from trusted storage, it must be an envelope, which
///   is decrypted and its contents used verbatim (nested wrappers inside have envelopes of their
///   own); a plain value in its place is refused, so a stored secret can't be swapped for a
///   chosen one without the key;
/// - anywhere else, such as an HTTP body, it is plain input, and an envelope is refused: the
///   application never decrypts a ciphertext it is handed, so it can't be used to read or
///   replay one taken from a jobs or workflow table;
/// - `"[redacted]"` is refused everywhere.
fn restored(value: Value) -> Result<Value, String> {
    let from_storage = TRUSTED.get() > 0;
    match value {
        Value::Object(map) if map.contains_key(ENVELOPE) && from_storage => opened(&map),
        Value::Object(map) if map.contains_key(ENVELOPE) => Err(format!(
            "`{ENVELOPE}` is reserved: a sensitive value's envelope is only opened when Cerebra restores \
             a payload it stored (`cerebra::Stored`), never from input"
        )),
        Value::String(text) if text == REDACTED => Err(
            "a redacted sensitive value can't be restored: serialize the payload through `cerebra::Stored`".to_owned(),
        ),
        _ if from_storage => Err(
            "a stored sensitive value isn't an envelope: it was changed outside Cerebra, so it isn't restored"
                .to_owned(),
        ),
        plain => Ok(plain),
    }
}

fn opened(envelope: &Map<String, Value>) -> Result<Value, String> {
    let version = envelope.get(ENVELOPE).and_then(Value::as_u64);
    let ciphertext = envelope.get(CIPHERTEXT).and_then(Value::as_str);
    match (version, ciphertext, envelope.len()) {
        (Some(VERSION), Some(ciphertext), 2) => decrypt(ciphertext),
        _ => Err(format!(
            "a sensitive value's envelope isn't version {VERSION} with a ciphertext"
        )),
    }
}

/// Encrypt a sensitive value's plain JSON into its versioned envelope.
fn envelope(plain: &Value) -> Result<Value, WalkError> {
    let ciphertext = encrypt(plain).map_err(WalkError)?;
    Ok(json!({ ENVELOPE: VERSION, CIPHERTEXT: ciphertext }))
}

fn encrypt(plain: &Value) -> Result<String, String> {
    if laravel::context::Context::current().is_none() {
        return Err("encrypting a sensitive value needs the application (its APP_KEY)".to_owned());
    }
    laravel::crypt::encrypt(plain).map_err(|error| error.to_string())
}

fn decrypt(ciphertext: &str) -> Result<Value, String> {
    if laravel::context::Context::current().is_none() {
        return Err("decrypting a sensitive value needs the application (its APP_KEY)".to_owned());
    }
    laravel::crypt::decrypt(ciphertext).map_err(|_| "a sensitive value couldn't be decrypted".to_owned())
}

/// A payload as it is stored: every sensitive value inside becomes an encrypted, versioned
/// envelope (`APP_KEY`, through `laravel::crypt`), everything else is plain JSON.
///
/// Queued jobs and durable procedure inputs and step outputs hold their payload as `Stored<P>`
/// (Phases 3 and 4); deserializing decrypts. Both directions need the application, since the
/// key lives there. Inside a payload's own snapshot or redaction, a `Stored` field is treated
/// as the payload it holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stored<T>(pub T);

impl<T: Serialize> Serialize for Stored<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_newtype_struct(STORED, &StoredInner(&self.0))
    }
}

/// A [`Stored`] value's contents: the payload as is for Cerebra's serializer, encrypted for
/// any other.
struct StoredInner<'a, T>(&'a T);

#[derive(Serialize)]
#[serde(untagged)]
enum StoredForm<'a, T> {
    Plain(&'a T),
    Encrypted(Value),
}

impl<T: Serialize> StoredInner<'_, T> {
    fn form(&self) -> Result<StoredForm<'_, T>, String> {
        if received(Token::Transparent) {
            Ok(StoredForm::Plain(self.0))
        } else {
            Walker::store(self.0)
                .map(StoredForm::Encrypted)
                .map_err(|error| error.to_string())
        }
    }
}

impl<T: Serialize> Serialize for StoredInner<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.form().map_err(S::Error::custom)?.serialize(serializer)
    }
}

/// Restoring a stored payload decrypts its sensitive values first, so the payload's own
/// deserializer may see, and quote, a real value in its error. Laravel stores that error with
/// the failed job, so it is replaced: only the type is named (ADR 0004 D7).
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Stored<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        REFUSED.set(None);
        trusted(|| T::deserialize(deserializer))
            .map(Self)
            .map_err(|_| D::Error::custom(unrestorable(std::any::type_name::<T>())))
    }
}

/// Why a stored `ty` couldn't be restored: Cerebra's own refusal if there was one, which is
/// known to be safe, and never the text of an error raised by the payload's own code.
fn unrestorable(ty: &str) -> String {
    match REFUSED.take() {
        Some(reason) => format!("a stored `{ty}` couldn't be restored: {reason}"),
        None => format!("a stored `{ty}` couldn't be restored"),
    }
}

impl<T: fmt::Debug> fmt::Debug for Stored<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Stored").field(&self.0).finish()
    }
}

impl<T> Deref for Stored<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// The value as JSON with every sensitive value redacted, or `null` if it can't be serialized.
#[doc(hidden)]
pub fn snapshot<T: Serialize + ?Sized>(value: &T) -> Value {
    Walker::snapshot(value)
}

/// Replace every sensitive value of `payload` found in `message` with `[redacted]`.
///
/// The port of Brain's `SensitiveValue::redact`: longest secret first, every string and number
/// inside a sensitive value (floats also in their `Display` form), booleans and empty strings
/// ignored, and each replacement written once, never re-scanned. If a sensitive value's own
/// serialization fails part-way, the whole message is [withheld](WITHHELD).
///
/// ```
/// # #[derive(serde::Serialize, laravel::validation::Validate, cerebra::Payload)]
/// # struct Login { email: String, password: cerebra::SensitiveString }
/// let login = Login { email: "john@example.com".into(), password: "secret123".into() };
/// assert_eq!(
///     cerebra::redact("Invalid credentials: secret123 for john@example.com", &login),
///     "Invalid credentials: [redacted] for john@example.com",
/// );
/// ```
#[must_use]
pub fn redact<P: crate::Payload>(message: &str, payload: &P) -> String {
    payload.__secrets().redact(message)
}
