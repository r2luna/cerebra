//! What `cerebra:run` calls: a procedure or an action with its payload type erased, built only
//! when the payload deserializes (ADR 0007 D5).

use std::marker::PhantomData;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::runner::{redacted, run_action_redacted, run_redacted};
use crate::sensitive::Secrets;
use crate::step::BoxFuture;
use crate::{Payload, Procedure, Step};

/// How a target can be sent to run elsewhere, besides running now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    /// `dispatch`: queued as a job (a queued procedure or action).
    Queued,
    /// `start`: a durable procedure run.
    Durable,
}

type Run = Box<dyn Fn(Value) -> BoxFuture<'static, laravel::Result<Value>> + Send + Sync>;
type Inspect = Box<dyn Fn(Value) -> laravel::Result<Inspection> + Send + Sync>;
type Sending = Box<dyn Fn(Value) -> BoxFuture<'static, laravel::Result<String>> + Send + Sync>;

/// What the payload built from an input shows and hides: its redacted snapshot, and the
/// plaintext of every sensitive value in it, which `cerebra:run` keeps out of its preview,
/// result, errors and history (ADR 0007 D4).
pub struct Inspection {
    /// The payload as events show it, its sensitive values `[redacted]`.
    pub snapshot: Value,
    pub(crate) secrets: Secrets,
}

/// A registered target that `cerebra:run` can run from JSON.
pub struct Runner {
    run: Run,
    inspect: Inspect,
    dispatch: Option<(Dispatch, Sending)>,
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runner")
            .field("dispatch", &self.dispatch.as_ref().map(|(dispatch, _)| dispatch))
            .finish_non_exhaustive()
    }
}

impl Runner {
    /// Decode the payload from `input` and run the target now. Returns the final payload's
    /// redacted snapshot; every error is redacted (ADR 0002 D7).
    ///
    /// # Errors
    ///
    /// The input doesn't decode, the payload is invalid, or the target failed.
    pub async fn run(&self, input: Value) -> laravel::Result<Value> {
        (self.run)(input).await
    }

    /// Decode the payload from `input` without running anything.
    ///
    /// # Errors
    ///
    /// The input doesn't decode into the payload.
    pub fn inspect(&self, input: Value) -> laravel::Result<Inspection> {
        (self.inspect)(input)
    }

    /// How the target can be sent elsewhere, if it can.
    #[must_use]
    pub fn dispatch(&self) -> Option<Dispatch> {
        self.dispatch.as_ref().map(|(dispatch, _)| *dispatch)
    }

    /// Decode the payload from `input` and send the target: returns the job's or run's ID.
    ///
    /// # Errors
    ///
    /// The target can't be sent, the input doesn't decode, or sending failed.
    pub async fn send(&self, input: Value) -> laravel::Result<String> {
        match &self.dispatch {
            Some((_, send)) => send(input).await,
            None => Err(laravel::Error::msg("this target only runs now")),
        }
    }
}

/// Decode a payload, with an error that names only the type: serde's message could quote a
/// value that was typed in, a secret included.
pub fn decode<P: DeserializeOwned>(input: Value) -> laravel::Result<P> {
    serde_json::from_value(input).map_err(|error| {
        laravel::Error::new(
            422,
            InputMismatch(format!(
                "the input isn't a `{}`: {}",
                std::any::type_name::<P>(),
                mismatch(&error)
            )),
        )
    })
}

/// Serde's message when it names only fields ("missing field", "unknown field"), and a generic
/// one otherwise: a type error quotes the value, which could be a secret.
fn mismatch(error: &serde_json::Error) -> String {
    let text = error.to_string();
    if text.starts_with("missing field") || text.starts_with("unknown field") {
        text
    } else {
        "a value has the wrong type".to_owned()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct InputMismatch(String);

/// A decoder of `P` from JSON, if `P` deserializes: autoref specialization, resolved where the
/// macros expand, with the payload type known.
#[doc(hidden)]
pub struct Probe<P>(PhantomData<fn() -> P>);

impl<P> Probe<P> {
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<P> Default for Probe<P> {
    fn default() -> Self {
        Self::new()
    }
}

/// `P` deserializes: decode it.
#[doc(hidden)]
pub trait Decodable<P> {
    fn decoder(&self) -> Option<fn(Value) -> laravel::Result<P>>;
}

impl<P: DeserializeOwned> Decodable<P> for Probe<P> {
    fn decoder(&self) -> Option<fn(Value) -> laravel::Result<P>> {
        Some(decode::<P>)
    }
}

/// `P` doesn't deserialize: `cerebra:run` can't build it.
#[doc(hidden)]
pub trait NotDecodable<P> {
    fn decoder(&self) -> Option<fn(Value) -> laravel::Result<P>> {
        None
    }
}

impl<P> NotDecodable<P> for &Probe<P> {}

/// The sender of a target's payload, as the macros generate it.
pub type Sender<P> = fn(P) -> BoxFuture<'static, laravel::Result<String>>;

/// The runner of procedure `W`.
pub fn procedure<W: Procedure>(
    decode: fn(Value) -> laravel::Result<W::Payload>,
    dispatch: Option<(Dispatch, Sender<W::Payload>)>,
) -> Runner {
    Runner {
        run: Box::new(move |input| {
            Box::pin(async move {
                let payload = run_redacted::<W>(decode(input)?).await?;
                Ok(payload.snapshot())
            })
        }),
        inspect: inspector(decode),
        dispatch: sender(decode, dispatch),
    }
}

/// The runner of an action, from its `step`.
pub fn action<P: Payload>(
    step: fn() -> Step<P>,
    decode: fn(Value) -> laravel::Result<P>,
    dispatch: Option<(Dispatch, Sender<P>)>,
) -> Runner {
    Runner {
        run: Box::new(move |input| {
            Box::pin(async move {
                let mut payload = decode(input)?;
                run_action_redacted(step(), &mut payload).await?;
                Ok(payload.snapshot())
            })
        }),
        inspect: inspector(decode),
        dispatch: sender(decode, dispatch),
    }
}

fn inspector<P: Payload>(decode: fn(Value) -> laravel::Result<P>) -> Inspect {
    Box::new(move |input| {
        let payload = decode(input)?;
        Ok(Inspection {
            snapshot: payload.snapshot(),
            secrets: payload.__secrets(),
        })
    })
}

/// Send the decoded payload. Its error, a validation that couldn't run for one, is redacted
/// with the payload's secrets, as a run's is: the payload is gone once sent.
fn sender<P: Payload>(
    decode: fn(Value) -> laravel::Result<P>,
    dispatch: Option<(Dispatch, Sender<P>)>,
) -> Option<(Dispatch, Sending)> {
    dispatch.map(|(kind, send)| {
        let send: Sending = Box::new(move |input| {
            Box::pin(async move {
                let payload = decode(input)?;
                let secrets = payload.__secrets();
                send(payload).await.map_err(|error| redacted(&error, &secrets))
            })
        });
        (kind, send)
    })
}

/// A runner that runs nothing, for unit tests.
#[cfg(test)]
pub(crate) fn tests_runner() -> Runner {
    Runner {
        run: Box::new(|input| Box::pin(async move { Ok(input) })),
        inspect: Box::new(|input| {
            Ok(Inspection {
                snapshot: input,
                secrets: Secrets::default(),
            })
        }),
        dispatch: None,
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Pin {
        code: u32,
    }

    #[test]
    fn decoding_never_quotes_a_value() {
        let error = |input| decode::<Pin>(input).unwrap_err().to_string();
        let missing = error(json!({}));
        assert!(missing.ends_with("missing field `code`"), "{missing}");
        assert!(error(json!({ "code": 1, "x": 2 })).contains("unknown field `x`"));
        let typed = error(json!({ "code": "secret-pin" }));
        assert!(typed.ends_with("a value has the wrong type"), "{typed}");
        assert!(!typed.contains("secret-pin"));
        assert_eq!(decode::<Pin>(json!({})).unwrap_err().status().as_u16(), 422);
        assert_eq!(decode::<Pin>(json!({ "code": 7 })).unwrap().code, 7);
    }

    #[test]
    fn a_runner_without_dispatch_only_runs_now() {
        let runner = tests_runner();
        assert_eq!(runner.inspect(json!(1)).unwrap().snapshot, json!(1));
        assert_eq!(format!("{runner:?}"), "Runner { dispatch: None, .. }");
        assert_eq!(runner.dispatch(), None);
        let sent = futures_lite(runner.send(json!(null)));
        assert_eq!(sent.unwrap_err().to_string(), "this target only runs now");
        assert_eq!(futures_lite(runner.run(json!(1))).unwrap(), json!(1));
        let sending = Runner {
            dispatch: Some((
                Dispatch::Queued,
                Box::new(|input| Box::pin(async move { Ok(input.to_string()) })),
            )),
            ..tests_runner()
        };
        assert_eq!(sending.dispatch(), Some(Dispatch::Queued));
        assert_eq!(futures_lite(sending.send(json!(7))).unwrap(), "7");
        let probe: Probe<Pin> = Probe::default();
        assert!(probe.decoder().is_some());
    }

    fn futures_lite<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }
}
