//! The secrets of a nested payload, collected through its own `__secrets` (ADR 0009 D5).
//!
//! A payload's serialization doesn't reach a nested struct's `#[serde(skip_serializing)]`
//! sensitive field. When the nested type derives `cerebra::Payload` too, the derive also
//! implements [`Collect`] for it, whose `collect_secrets` calls its `__secrets`, which visits
//! that field explicitly. `Collect` is implemented for the standard containers of a collecting
//! type, so `Option<Card>`, `Vec<Option<Card>>` or a map of cards are dispatched by the type
//! checker, never by a type's name. The outer payload's derive probes every field with autoref
//! specialization: a field whose type doesn't implement `Collect`, a user's own `Vec` included,
//! collects nothing here, since the outer walk already saw what it serializes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use super::Secrets;

/// A type whose sensitive values are collected explicitly: a payload that derives
/// `cerebra::Payload`, or a standard container of one.
#[doc(hidden)]
pub trait Collect {
    /// Add every sensitive value, skipped fields included.
    fn collect_secrets(&self, secrets: &mut Secrets);
}

impl<T: Collect + ?Sized> Collect for Box<T> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        (**self).collect_secrets(secrets);
    }
}

impl<T: Collect> Collect for Option<T> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        if let Some(item) = self {
            item.collect_secrets(secrets);
        }
    }
}

impl<T: Collect> Collect for [T] {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for item in self {
            item.collect_secrets(secrets);
        }
    }
}

impl<T: Collect, const N: usize> Collect for [T; N] {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        self.as_slice().collect_secrets(secrets);
    }
}

impl<T: Collect> Collect for Vec<T> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        self.as_slice().collect_secrets(secrets);
    }
}

impl<T: Collect> Collect for VecDeque<T> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for item in self {
            item.collect_secrets(secrets);
        }
    }
}

impl<T: Collect, S> Collect for HashSet<T, S> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for item in self {
            item.collect_secrets(secrets);
        }
    }
}

impl<T: Collect> Collect for BTreeSet<T> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for item in self {
            item.collect_secrets(secrets);
        }
    }
}

impl<K, V: Collect, S> Collect for HashMap<K, V, S> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for value in self.values() {
            value.collect_secrets(secrets);
        }
    }
}

impl<K, V: Collect> Collect for BTreeMap<K, V> {
    fn collect_secrets(&self, secrets: &mut Secrets) {
        for value in self.values() {
            value.collect_secrets(secrets);
        }
    }
}

/// A field of a payload, probed for nested payloads.
#[doc(hidden)]
pub struct Nested<'a, T: ?Sized>(pub &'a T);

/// A field whose type collects its secrets explicitly.
#[doc(hidden)]
pub trait NestedPayload {
    fn collect_nested(&self, secrets: &mut Secrets);
}

impl<T: Collect + ?Sized> NestedPayload for Nested<'_, T> {
    fn collect_nested(&self, secrets: &mut Secrets) {
        self.0.collect_secrets(secrets);
    }
}

/// Any other field: nothing more to collect.
#[doc(hidden)]
pub trait NotNested {
    fn collect_nested(&self, secrets: &mut Secrets) {
        let _ = secrets;
    }
}

impl<T: ?Sized> NotNested for &Nested<'_, T> {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A collecting type whose secret is its value.
    #[derive(PartialEq, Eq, Hash, PartialOrd, Ord)]
    struct Secret(&'static str);

    impl Collect for Secret {
        fn collect_secrets(&self, secrets: &mut Secrets) {
            secrets.record(self.0.to_owned());
        }
    }

    fn collected(value: &dyn Fn(&mut Secrets)) -> String {
        let mut secrets = Secrets::default();
        value(&mut secrets);
        secrets.redact("a b c d e f g h i")
    }

    #[test]
    fn standard_containers_forward_to_their_items() {
        let redacted = collected(&|secrets| {
            Box::new(Secret("a")).collect_secrets(secrets);
            Some(Secret("b")).collect_secrets(secrets);
            None::<Secret>.collect_secrets(secrets);
            [Secret("c")].collect_secrets(secrets);
            vec![Secret("d")].collect_secrets(secrets);
            VecDeque::from([Secret("e")]).collect_secrets(secrets);
            HashSet::from([Secret("f")]).collect_secrets(secrets);
            BTreeSet::from([Secret("g")]).collect_secrets(secrets);
            HashMap::from([(1, Secret("h"))]).collect_secrets(secrets);
            BTreeMap::from([(1, Secret("i"))]).collect_secrets(secrets);
        });
        assert_eq!(redacted, ["[redacted]"; 9].join(" "));
    }
}
