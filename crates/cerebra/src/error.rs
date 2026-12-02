use laravel::http::{IntoResponse as _, Json, Redirect, Request, Response, StatusCode};
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::{REDACTED, WITHHELD};

/// Cerebra's own errors.
///
/// Errors from actions pass through unchanged as `laravel::Error`; this type only holds what
/// Cerebra itself rejects. Find it in a `laravel::Error` with `error.downcast_ref::<cerebra::Error>()`.
/// Cerebra returns `InvalidPayload` with status `422`.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The payload failed its `#[validate(..)]` rules before the first step ran.
    ///
    /// Match it with `..`: it may gain fields.
    #[non_exhaustive]
    #[error("the payload for `{target}` is invalid: {errors}")]
    InvalidPayload {
        /// The procedure or action that rejected the payload.
        target: &'static str,
        /// The failed rules, by field.
        errors: InvalidInput,
        /// The payload as events show it: its redacted [`snapshot`](crate::Payload::snapshot).
        /// A failed browser form flashes its unredacted values back as old input (ADR 0006
        /// D4); `Value::Null` flashes none.
        snapshot: Value,
    },
}

/// Render a `422` `InvalidPayload` as Laravel renders its own invalid input (ADR 0006 D4), with
/// the field messages Cerebra already redacted (ADR 0002 D6):
///
/// - any other status is left to Laravel, so a server error keeps its generic production page;
/// - a request that expects JSON gets `422` and `{"message": .., "errors": ..}`;
/// - a browser or Inertia request with a session is redirected back with the errors, and with
///   [`old_input`] as its old input: never a raw request value;
/// - anything else falls through to Laravel's `422` error page.
pub(crate) fn render(error: &Error, request: &Request, status: StatusCode) -> Option<Response> {
    let Error::InvalidPayload { errors, snapshot, .. } = error;
    if status != StatusCode::UNPROCESSABLE_ENTITY {
        return None;
    }
    if request.expects_json() {
        let body = serde_json::json!({ "message": errors.to_string(), "errors": errors });
        return Some((status, Json(body)).into_response());
    }
    request.session().ok()?;
    let redirect = Redirect::back()
        .with_errors(errors)
        .with("_old_input", old_input(snapshot));
    Some(redirect.into_response())
}

/// The old input a failed form flashes: the payload's redacted snapshot without its redacted
/// values, and without Laravel's password fields (`password`, `password_confirmation`,
/// `current_password`).
///
/// It names fields as serde does (`rename`, `rename_all`), reaches nested fields, and holds
/// only what the payload holds: a request field that isn't in the payload, such as a
/// `laravel::hash::Password` of another form, is never flashed (ADR 0006 D4).
pub(crate) fn old_input(snapshot: &Value) -> Map<String, Value> {
    let Value::Object(fields) = snapshot else {
        return Map::new();
    };
    fields
        .iter()
        .filter(|(name, _)| !["password", "password_confirmation", "current_password"].contains(&name.as_str()))
        .filter_map(|(name, value)| shown(value).map(|value| (name.clone(), value)))
        .collect()
}

/// `value` without its redacted parts, or `None` when it is redacted itself. A redacted item of
/// a list becomes `null`, so the other items keep their indices.
fn shown(value: &Value) -> Option<Value> {
    match value {
        Value::String(text) if text == REDACTED || text == WITHHELD => None,
        Value::Object(fields) => Some(Value::Object(
            fields
                .iter()
                .filter_map(|(name, value)| shown(value).map(|value| (name.clone(), value)))
                .collect(),
        )),
        Value::Array(items) => Some(Value::Array(
            items.iter().map(|item| shown(item).unwrap_or(Value::Null)).collect(),
        )),
        other => Some(other.clone()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn old_input_keeps_only_what_the_snapshot_shows() {
        let snapshot = json!({
            "email": "john@example.com",
            "apiToken": REDACTED,
            "password": "plain but never flashed",
            "credentials": { "user": "john", "token": REDACTED },
            "codes": [1, REDACTED, 3],
            "note": WITHHELD,
        });
        assert_eq!(
            Value::Object(old_input(&snapshot)),
            json!({
                "email": "john@example.com",
                "credentials": { "user": "john" },
                "codes": [1, null, 3],
            })
        );
        assert_eq!(old_input(&Value::Null), Map::new());
        assert_eq!(old_input(&json!(WITHHELD)), Map::new());
    }
}
