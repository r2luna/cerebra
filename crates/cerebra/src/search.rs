//! Model search for `cerebra:run`: a payload field marked `#[payload(model = User)]` holds a
//! model's key, picked by searching the model's table, as Brain's `PropertyInput::promptModel`
//! does (ADR 0009 D3).

use laravel::db::{Builder, Value, col};
use laravel::model::Model;

use crate::step::BoxFuture;

/// How many rows a search shows, as Brain's `limit(10)`.
pub const LIMIT: u64 = 10;

/// One row a search found: its label and the key the payload field takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The display column's value and the key, such as `Taylor (#1)`.
    pub label: String,
    /// The row's key, as the payload field holds it.
    pub key: serde_json::Value,
}

/// Search `query`'s table for `term` in the model's display column (`name`, `title` or `email`,
/// else the key, as Brain's `guessDisplayColumn`), at most [`LIMIT`] rows.
pub(crate) fn search<M: Model>(query: Builder<M>, term: &str) -> BoxFuture<'static, laravel::Result<Vec<Found>>> {
    let key = M::META.key.name();
    let column = display_column(M::META.columns.iter().map(|field| field.name), key);
    let pattern = format!("%{term}%");
    Box::pin(async move {
        let rows = query.filter(col(column).like(pattern)).limit(LIMIT).get().await?;
        rows.iter()
            .map(|row| {
                let id = M::META.key.get(row);
                let shown = M::META
                    .columns
                    .iter()
                    .find(|field| field.name == column && column != key)
                    .map(|field| text(&(field.value)(row)));
                Ok(Found {
                    label: labelled(shown, &id.to_string()),
                    key: serde_json::to_value(id)?,
                })
            })
            .collect()
    })
}

/// The column a model is searched and shown by.
fn display_column<'a>(columns: impl Iterator<Item = &'a str>, key: &'a str) -> &'a str {
    let columns: Vec<&str> = columns.collect();
    ["name", "title", "email"]
        .into_iter()
        .find_map(|wanted| columns.iter().copied().find(|column| *column == wanted))
        .unwrap_or(key)
}

/// A row's label: its display value and its key, or its key alone.
fn labelled(shown: Option<String>, key: &str) -> String {
    shown.map_or_else(|| format!("#{key}"), |shown| format!("{shown} (#{key})"))
}

/// A column value as text.
fn text(value: &Value<'_>) -> String {
    match value {
        Value::Text(Some(text)) => text.to_string(),
        Value::BigInteger(Some(number)) => number.to_string(),
        Value::Integer(Some(number)) => number.to_string(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_column_is_brain_s_guess() {
        assert_eq!(display_column(["id", "email", "title"].into_iter(), "id"), "title");
        assert_eq!(display_column(["id", "email"].into_iter(), "id"), "email");
        assert_eq!(display_column(["id", "total"].into_iter(), "id"), "id");
    }

    #[test]
    fn labels_show_the_value_and_the_key() {
        assert_eq!(labelled(Some("Taylor".into()), "1"), "Taylor (#1)");
        assert_eq!(labelled(None, "1"), "#1");
        assert_eq!(text(&Value::Text(Some("a".into()))), "a");
        assert_eq!(text(&Value::BigInteger(Some(7))), "7");
        assert_eq!(text(&Value::Integer(Some(8))), "8");
        assert_eq!(text(&Value::Boolean(None)), "Boolean(None)");
    }
}
