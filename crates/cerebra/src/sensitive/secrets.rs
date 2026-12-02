//! The plaintext of a payload's sensitive values, and value-aware redaction (ADR 0002 D4).

use serde::Serialize;

use super::REDACTED;
use super::walker::Walker;

/// What a message becomes when its payload's secrets couldn't all be collected: a sensitive
/// value's own serialization failed part-way, so some plaintext may be unknown.
pub const WITHHELD: &str = "[message withheld: its sensitive values couldn't be collected]";

/// The plaintext of sensitive values, collected for one redaction. Never log it.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Secrets {
    values: Vec<String>,
    incomplete: bool,
}

impl Secrets {
    /// Every sensitive value reachable by serializing `value`.
    #[must_use]
    pub fn of<T: Serialize + ?Sized>(value: &T) -> Self {
        let mut secrets = Self::default();
        secrets.include(value);
        secrets
    }

    /// Add the sensitive values reachable from `value`, which may itself be a sensitive field
    /// that `#[serde(skip_serializing)]` hides from the payload's own serialization.
    pub fn include<T: Serialize + ?Sized>(&mut self, value: &T) {
        let collected = Walker::collect(value);
        self.values.extend(collected.values);
        self.incomplete |= collected.incomplete;
    }

    /// Add every value of `other`.
    pub fn merge(&mut self, other: &Self) {
        self.values.extend(other.values.iter().cloned());
        self.incomplete |= other.incomplete;
    }

    pub(crate) fn record(&mut self, value: String) {
        if !value.is_empty() {
            self.values.push(value);
        }
    }

    pub(crate) const fn mark_incomplete(&mut self) {
        self.incomplete = true;
    }

    /// `message` with every secret replaced by `[redacted]`, in one pass: longest secret first
    /// at each position, and a replacement is never scanned again.
    #[must_use]
    pub fn redact(&self, message: &str) -> String {
        if self.incomplete {
            return WITHHELD.to_owned();
        }
        let mut secrets: Vec<&str> = self.values.iter().map(String::as_str).collect();
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
        let mut redacted = String::with_capacity(message.len());
        let mut rest = message;
        while let Some(next) = rest.chars().next() {
            if let Some(secret) = secrets.iter().find(|secret| rest.starts_with(**secret)) {
                redacted.push_str(REDACTED);
                rest = &rest[secret.len()..];
            } else {
                redacted.push(next);
                rest = &rest[next.len_utf8()..];
            }
        }
        redacted
    }
}
