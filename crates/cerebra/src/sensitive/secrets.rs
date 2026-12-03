//! The plaintext of a payload's sensitive values, and value-aware redaction (ADR 0002 D4,
//! ADR 0012 D8).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, AhoCorasickKind, MatchKind};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization as _;

use super::REDACTED;
use super::walker::Walker;

/// What a message becomes when its payload's secrets couldn't all be collected: a sensitive
/// value's own serialization failed part-way, so some plaintext may be unknown. Also what it
/// becomes when redacting it would cost more than the caps allow (fail closed).
pub const WITHHELD: &str = "[message withheld: its sensitive values couldn't be collected]";

/// The most distinct secrets one redaction matches: past it, messages are withheld rather
/// than scanned (audit M3). A payload of ten thousand secrets is far past any real form.
const MAX_SECRETS: usize = 10_000;

/// The most bytes of secrets one redaction matches.
const MAX_SECRET_BYTES: usize = 4 << 20;

/// The matches a message may produce per byte before it is withheld: overlapping secrets in a
/// crafted message could otherwise cost a match per secret at every position.
const MATCHES_PER_BYTE: usize = 8;

/// The plaintext of sensitive values, collected for one redaction. Never log it.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Secrets {
    values: BTreeSet<String>,
    incomplete: bool,
    /// The matcher over every rendering of `values`, built on first use; `None` when the
    /// secrets are past the caps.
    matcher: OnceLock<Option<AhoCorasick>>,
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
        self.extend(collected.values, collected.incomplete);
    }

    /// Add every value of `other`. A value both hold is kept once, so a run that merges the
    /// same secrets at every step keeps a set the size of its distinct secrets (audit M3).
    pub fn merge(&mut self, other: &Self) {
        self.extend(other.values.iter().cloned(), other.incomplete);
    }

    fn extend(&mut self, values: impl IntoIterator<Item = String>, incomplete: bool) {
        self.values.extend(values);
        self.incomplete |= incomplete;
        self.matcher = OnceLock::new();
    }

    pub(crate) fn record(&mut self, value: String) {
        if !value.is_empty() {
            self.values.insert(value);
            self.matcher = OnceLock::new();
        }
    }

    pub(crate) const fn mark_incomplete(&mut self) {
        self.incomplete = true;
    }

    /// `message` with every secret replaced by `[redacted]`:
    ///
    /// - each secret is also found as `{:?}`, JSON and `escape_default` render it, in its NFC,
    ///   NFD and NFKC forms, in upper and lower case, and in any ASCII case (audit M2);
    /// - every byte any match covers is hidden, overlapping secrets included, and each run of
    ///   hidden bytes becomes one marker (audit L1);
    /// - a marker already in the message is kept as it is and never scanned, so redacting twice
    ///   changes nothing (audit L4);
    /// - past the caps, the message is withheld instead (audit M3, fail closed).
    #[must_use]
    pub fn redact(&self, message: &str) -> String {
        if self.incomplete {
            return WITHHELD.to_owned();
        }
        let Some(matcher) = self.matcher.get_or_init(|| matcher(&self.values)) else {
            return WITHHELD.to_owned();
        };
        let mut budget = message.len().saturating_mul(MATCHES_PER_BYTE).saturating_add(1024);
        let mut redacted = String::with_capacity(message.len());
        for (index, segment) in message.split(REDACTED).enumerate() {
            if index > 0 {
                redacted.push_str(REDACTED);
            }
            if !covered(matcher, segment, &mut budget, &mut redacted) {
                return WITHHELD.to_owned();
            }
        }
        redacted
    }
}

/// The matcher over every rendering of `values`, or `None` past the caps.
fn matcher(values: &BTreeSet<String>) -> Option<AhoCorasick> {
    let bytes: usize = values.iter().map(String::len).sum();
    if values.len() > MAX_SECRETS || bytes > MAX_SECRET_BYTES {
        return None;
    }
    let patterns: BTreeSet<String> = values.iter().flat_map(|value| renderings(value)).collect();
    // A contiguous NFA: built in time linear in the patterns. The DFA the crate would pick for
    // a few patterns grows with their length times the alphabet, which long secrets make huge.
    AhoCorasickBuilder::new()
        .kind(Some(AhoCorasickKind::ContiguousNFA))
        .match_kind(MatchKind::Standard)
        .ascii_case_insensitive(true)
        .build(patterns)
        .ok()
}

/// The ways a message can show `value`.
fn renderings(value: &str) -> impl Iterator<Item = String> {
    let forms = [
        value.to_owned(),
        value.nfc().collect(),
        value.nfd().collect(),
        value.nfkc().collect(),
        value.to_lowercase(),
        value.to_uppercase(),
    ];
    forms
        .into_iter()
        .flat_map(|form| {
            let debug = format!("{form:?}");
            let json = serde_json::to_string(&form).unwrap_or_default();
            let escaped = form.escape_default().to_string();
            [unquoted(&debug).to_owned(), unquoted(&json).to_owned(), escaped, form]
        })
        .filter(|form| !form.is_empty())
}

fn unquoted(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(text)
}

/// Append `segment` to `redacted` with every byte a match covers hidden, one marker per run;
/// `false` when the matches ran past `budget`.
fn covered(matcher: &AhoCorasick, segment: &str, budget: &mut usize, redacted: &mut String) -> bool {
    // Overlapping matches arrive in the order they end, so the runs merge on a stack: a match
    // that overlaps or touches the last runs absorbs them.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for found in matcher.find_overlapping_iter(segment) {
        let Some(left) = budget.checked_sub(1) else {
            return false;
        };
        *budget = left;
        let (mut start, end) = (found.start(), found.end());
        while let Some(&(last_start, last_end)) = runs.last()
            && last_end >= start
        {
            start = start.min(last_start);
            runs.pop();
        }
        runs.push((start, end));
    }
    let mut written = 0;
    for (start, end) in runs {
        redacted.push_str(&segment[written..start]);
        redacted.push_str(REDACTED);
        written = end;
    }
    redacted.push_str(&segment[written..]);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(values: &[&str]) -> Secrets {
        let mut secrets = Secrets::default();
        for value in values {
            secrets.record((*value).to_owned());
        }
        secrets
    }

    #[test]
    fn caps_withhold_instead_of_scanning() {
        let many = Secrets {
            values: (0..=MAX_SECRETS).map(|index| format!("t{index:07}")).collect(),
            ..Secrets::default()
        };
        assert_eq!(many.redact("t0000001"), WITHHELD);
        let large = secrets(&[&"x".repeat(MAX_SECRET_BYTES + 1)]);
        assert_eq!(large.redact("x"), WITHHELD);
        // Every position starts a match of every one of these: the work is capped.
        let nested: Vec<String> = (1..=200).map(|length| "a".repeat(length)).collect();
        let nested = secrets(&nested.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(nested.redact(&"a".repeat(400)), WITHHELD);
        assert_eq!(nested.redact("b"), "b");
    }

    /// A run merges its secrets at every step: the set stays the size of its distinct secrets.
    #[test]
    fn merging_keeps_distinct_secrets() {
        let step = secrets(&["a-secret", "another"]);
        let mut run = Secrets::default();
        for _ in 0..1_000 {
            run.merge(&step);
        }
        assert_eq!(run.values.len(), 2);
        assert_eq!(run.redact("a-secret and another"), "[redacted] and [redacted]");
    }

    #[test]
    fn overlapping_and_marked_text() {
        let card = secrets(&["734", "4111-1111-1111-1111"]);
        assert_eq!(
            card.redact("record 734111-1111-1111-1111 refused"),
            "record [redacted] refused"
        );
        let inside = secrets(&["act"]);
        let once = inside.redact("token act refused");
        assert_eq!(once, "token [redacted] refused");
        assert_eq!(inside.redact(&once), once);
        assert_eq!(secrets(&[]).redact("plain"), "plain");
    }
}
