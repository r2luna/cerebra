//! Where and when a queued action's job goes: its connection, queue and delay, from the
//! action's options and from each dispatch's overrides (ADR 0004, ADR 0008 D1).

use std::time::Duration;

use hmac::{Hmac, KeyInit as _, Mac as _};
use laravel::config::app::Environment;
use laravel::config::queue::ConnectionConfig;
use laravel::queue::{Job, JobId};
use laravel::time::{Moment, SignedDuration, Span, Timestamp, ZonedDateTime, ZonedDateTimeArithmetic};
use sha2::Sha256;

use crate::sensitive::{REDACTED, Secrets, WITHHELD};
use crate::step::BoxFuture;

/// The connection, queue and delay of one dispatch of a queued action.
///
/// `<action>::dispatch_with` starts from the action's own options (`connection`, `queue`, or
/// else the running procedure's queue, and `delay`) and hands them to a closure, which may
/// override each one, as Laravel's `PendingDispatch` does:
///
/// ```no_run
/// # use cerebra::prelude::*;
/// # #[derive(Clone, serde::Serialize, serde::Deserialize, laravel::validation::Validate, cerebra::Payload)]
/// # pub struct Order { pub id: i64 }
/// # #[cerebra::action(queued)]
/// # pub async fn send_receipt(_order: &Order) {}
/// use laravel::time::ToSpan;
///
/// # async fn example(order: Order) -> laravel::Result<()> {
/// send_receipt::dispatch_with(order, |dispatch| {
///     dispatch.on_connection("redis").on_queue("mail").delay(5.minutes())
/// })
/// .await?;
/// # Ok(()) }
/// # fn main() {}
/// ```
///
/// The payload is validated and `run_if` checked before the closure runs, and the job still
/// carries the payload as `Stored<P>`: overrides change only where and when the job goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
pub struct DispatchOptions {
    connection: Option<String>,
    queue: Option<String>,
    delay: Option<Moment>,
}

impl DispatchOptions {
    /// No connection, queue or delay: Laravel's defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push the job to this connection rather than the default one.
    pub fn on_connection(mut self, connection: impl Into<String>) -> Self {
        self.connection = Some(connection.into());
        self
    }

    /// Push the job to this queue.
    pub fn on_queue(mut self, queue: impl Into<String>) -> Self {
        self.queue = Some(queue.into());
        self
    }

    /// Delay the job by a span such as `10.minutes()`, or until a timestamp. On a debounced
    /// action, a delay replaces `debounce_for` for this dispatch, as in Laravel.
    pub fn delay(mut self, delay: impl Into<Moment>) -> Self {
        self.delay = Some(delay.into());
        self
    }

    /// The connection the job goes to, or `None` for the default one.
    #[must_use]
    pub fn connection(&self) -> Option<&str> {
        self.connection.as_deref()
    }

    /// The queue the job goes to, or `None` for the connection's default queue.
    #[must_use]
    pub fn queue(&self) -> Option<&str> {
        self.queue.as_deref()
    }

    /// The job's delay, if any.
    #[must_use]
    pub const fn delay_until(&self) -> Option<Moment> {
        self.delay
    }

    /// The options an action's attribute gives, before any override.
    pub(crate) fn defaults(
        connection: Option<&'static str>,
        queue: Option<&'static str>,
        delay: Option<Delay>,
    ) -> Self {
        Self {
            connection: connection.map(str::to_owned),
            queue: queue.map(str::to_owned),
            delay: delay.map(|delay| delay.moment),
        }
    }

    /// Refuse a connection or queue that holds one of `secrets`: Laravel quotes the connection
    /// in its "isn't defined" error and stores the queue with the job, and `ActionQueued` and
    /// its log line carry both, all in plain text (ADR 0008 D1). The error quotes neither.
    pub(crate) fn checked(&self, secrets: &Secrets) -> laravel::Result<()> {
        let leaks = |route: Option<&str>| route.is_some_and(|route| secrets.redact(route) != route);
        if leaks(self.connection()) || leaks(self.queue()) {
            return Err(laravel::Error::msg(
                "a dispatch's connection or queue holds a sensitive value of its payload: \
                 Laravel and Cerebra's events keep routes in plain text, so the dispatch was refused",
            ));
        }
        Ok(())
    }
}

/// A queued action's `delay`: a span, as a job and a durable sleep both take it, or a time,
/// for a job's delay and a durable `sleep_until` (ADR 0004 D3, ADR 0008 D1).
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct Delay {
    moment: Moment,
    sleep: Sleep,
}

/// How a durable procedure sleeps for a queued action's delay.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Sleep {
    For(ZonedDateTimeArithmetic),
    Until(Timestamp),
}

impl Delay {
    pub(crate) const fn sleep(self) -> Sleep {
        self.sleep
    }
}

macro_rules! delay_from {
    ($($type:ty => $sleep:expr),* $(,)?) => {$(
        impl From<$type> for Delay {
            fn from(delay: $type) -> Self {
                Self {
                    sleep: $sleep(::core::clone::Clone::clone(&delay)),
                    moment: Moment::from(delay),
                }
            }
        }
    )*};
}

delay_from! {
    Span => |span: Span| Sleep::For(span.into()),
    SignedDuration => |duration: SignedDuration| Sleep::For(duration.into()),
    Duration => |duration: Duration| Sleep::For(duration.into()),
    Timestamp => Sleep::Until,
    ZonedDateTime => |time: ZonedDateTime| Sleep::Until(time.timestamp()),

}

/// A debounced job's ID, as Laravel stores it (ADR 0008 D1):
///
/// - a keyed digest (HMAC-SHA256 under the application key) of the action's ID, so the cache key
///   and the job's payload never hold the value, however the ID was built, and distinct values
///   stay distinct;
/// - a fresh, unique ID when the dispatch runs inline (a `sync` connection), so it can't claim
///   the key of a waiting job and have the worker discard it: Laravel claims the key before it
///   checks the connection (`laravel-rust-queue-0.1.4/src/queue/dispatch.rs`, `send`);
/// - refused when the ID shows a sensitive value masked, as `[redacted]`: every such dispatch
///   would share one ID and debounce unrelated payloads together.
pub(crate) fn debounce_key(options: &DispatchOptions, id: &str) -> laravel::Result<String> {
    if id.contains(REDACTED) || id.contains(WITHHELD) {
        return Err(laravel::Error::msg(
            "a debounce ID shows a sensitive value masked, so unrelated dispatches would share it: \
             build it from the value itself (`.expose()`), which Cerebra stores only as a keyed digest",
        ));
    }
    if runs_inline(options.connection()) {
        return Ok(format!("inline:{}", uuid::Uuid::now_v7()));
    }
    let keys = laravel::crypt::Encrypter::from_config(&laravel::config().app)?;
    Ok(digest(keys.key(), id))
}

/// HMAC-SHA256 of `message` under `key`.
fn hmac(key: &[u8], message: &[&[u8]]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts keys of any length");
    for part in message {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// HKDF-SHA256 (RFC 5869) of `key` for `info`, 32 bytes, without a salt: a subkey used for
/// nothing but `info`, so the application key itself never keys a digest (audit I1).
fn subkey(key: &[u8], info: &[u8]) -> [u8; 32] {
    let pseudorandom = hmac(&[0; 32], &[key]);
    hmac(&pseudorandom, &[info, &[1]])
}

/// The hex HMAC-SHA256 of `id` under the debounce subkey of `key`.
fn digest(key: &[u8], id: &str) -> String {
    let subkey = subkey(key, b"cerebra:debounce:v1");
    let mut mac = Hmac::<Sha256>::new_from_slice(&subkey).expect("HMAC accepts keys of any length");
    mac.update(id.as_bytes());
    mac.finalize().into_bytes().iter().fold(String::new(), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// Whether a job sent to `connection` (or the default one) runs inline, as Laravel decides it:
/// the `testing` environment sends every job to the default connection, and a `sync` connection
/// runs it (`laravel-rust-queue-0.1.4/src/queue.rs`, `target` and `runs_inline`, which Laravel
/// doesn't export).
fn runs_inline(connection: Option<&str>) -> bool {
    let config = laravel::config();
    let queue = &config.queue;
    let target = match connection {
        Some(connection) if config.app.env != Environment::Testing => connection,
        _ => queue.default.as_str(),
    };
    matches!(queue.connections.get(target), Some(ConnectionConfig::Sync))
}

/// Hand `job` to Laravel's queue with `options`.
pub(crate) fn send<J: Job>(job: J, options: DispatchOptions) -> BoxFuture<'static, laravel::Result<JobId>> {
    let DispatchOptions {
        connection,
        queue,
        delay,
    } = options;
    let mut pending = laravel::queue::dispatch(job);
    if let Some(connection) = connection {
        pending = pending.on_connection(connection);
    }
    if let Some(queue) = queue {
        pending = pending.on_queue(queue);
    }
    if let Some(delay) = delay {
        pending = pending.delay(delay);
    }
    Box::pin(std::future::IntoFuture::into_future(pending))
}

#[cfg(test)]
mod tests {
    use laravel::time::ToSpan as _;

    use super::*;

    #[test]
    fn overrides_replace_the_defaults() {
        let defaults = DispatchOptions::defaults(Some("database"), Some("mail"), Some(Delay::from(10.minutes())));
        assert_eq!(defaults.connection(), Some("database"));
        assert_eq!(defaults.queue(), Some("mail"));
        assert_eq!(defaults.delay_until(), Some(10.minutes().into()));

        let overridden = defaults.on_connection("redis").on_queue("urgent").delay(1.minutes());
        assert_eq!(overridden.connection(), Some("redis"));
        assert_eq!(overridden.queue(), Some("urgent"));
        assert_eq!(overridden.delay_until(), Some(1.minutes().into()));

        let none = DispatchOptions::new();
        assert_eq!(
            (none.connection(), none.queue(), none.delay_until()),
            (None, None, None)
        );
        assert_eq!(DispatchOptions::defaults(None, None, None), none);
    }

    #[test]
    fn delays_are_spans_or_times() {
        let at = Timestamp::MAX;
        assert!(matches!(Delay::from(at).sleep(), Sleep::Until(time) if time == at));
        let zoned = Timestamp::UNIX_EPOCH.in_tz("UTC").expect("UTC");
        assert!(matches!(Delay::from(zoned).sleep(), Sleep::Until(time) if time == Timestamp::UNIX_EPOCH));
        for delay in [
            Delay::from(1.minutes()),
            Delay::from(SignedDuration::from_secs(60)),
            Delay::from(Duration::from_secs(60)),
        ] {
            assert!(matches!(delay.sleep(), Sleep::For(_)));
            assert_eq!(delay.moment, Moment::from(Duration::from_secs(60)));
        }
    }

    #[test]
    fn a_route_holding_a_secret_is_refused() {
        let secrets = Secrets::of(&crate::SensitiveString::from("synthetic-route-token"));
        let refused = |options: DispatchOptions| options.checked(&secrets).unwrap_err().to_string();
        for options in [
            DispatchOptions::new().on_connection("x-synthetic-route-token"),
            DispatchOptions::new().on_queue("synthetic-route-token"),
        ] {
            let error = refused(options);
            assert!(error.contains("was refused") && !error.contains("synthetic"), "{error}");
        }
        assert!(DispatchOptions::new().on_queue("mail").checked(&secrets).is_ok());
        assert!(DispatchOptions::new().checked(&secrets).is_ok());
    }

    #[test]
    fn digests_are_keyed_and_distinct() {
        let one = digest(b"key", "user-1");
        assert_eq!(one.len(), 64);
        assert!(!one.contains("user-1"));
        assert_ne!(one, digest(b"key", "user-2"));
        assert_ne!(one, digest(b"other key", "user-1"));
        assert_eq!(one, digest(b"key", "user-1"));
    }

    /// RFC 5869, test case 3 (no salt, no info): the first 32 bytes of its output.
    #[test]
    fn the_subkey_is_hkdf_sha256() {
        let okm = subkey(&[0x0b; 22], b"");
        let hex = okm.iter().fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        assert_eq!(hex, "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d");
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 512,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        })]

        /// Debounce IDs are keyed digests: the same value and key give the same ID, different
        /// values or keys give different IDs, and the ID is 64 hex digits that never hold the
        /// value (ADR 0008 D1, ADR 0012 D1).
        #[test]
        fn debounce_digests_are_deterministic_and_distinct(
            // Keys as `APP_KEY` holds them: 32 bytes. HMAC zero-pads a short key, so keys of
            // different lengths, such as `[]` and `[0]`, could be the same key (audit note).
            key in proptest::prelude::any::<[u8; 32]>(),
            other_key in proptest::prelude::any::<[u8; 32]>(),
            id in "\\PC{0,64}",
            other in "\\PC{0,64}",
        ) {
            let one = digest(&key, &id);
            proptest::prop_assert_eq!(&one, &digest(&key, &id));
            proptest::prop_assert_eq!(one.len(), 64);
            proptest::prop_assert!(one.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
            if other != id {
                proptest::prop_assert_ne!(&one, &digest(&key, &other));
            }
            if other_key != key {
                proptest::prop_assert_ne!(&one, &digest(&other_key, &id));
            }
        }
    }
}
