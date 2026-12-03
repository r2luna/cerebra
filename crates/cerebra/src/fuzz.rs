//! Entry points for the fuzz targets in `fuzz/` (ADR 0012 D2), compiled only under
//! `cfg(fuzzing)`, which `cargo fuzz` sets: never part of a normal build, the API or the
//! coverage. Each function drives a crate-private parser and asserts the invariant it keeps, so
//! the fuzzer finds broken guarantees, not only panics.

use serde_json::Value;

use crate::CerebraConfig;
use crate::console::make::{self, Kind};
use crate::console::modules::scan;
use crate::console::run::{Input, parse};

/// The module scanner on any file: it reads it without panicking. In a file that is valid Rust
/// (`valid`, which the target checks with `syn`), a module it inserts is found again by a scan
/// of the result; an invalid file, such as one with an unclosed brace, has no top level to keep.
pub fn modules(contents: &str, scope: &[String], name: &str, valid: bool) {
    let scanned = scan(contents);
    let Ok(None) = scanned.find(scope, name) else {
        return;
    };
    if !valid
        || scope
            .iter()
            .chain(std::iter::once(&name.to_owned()))
            .any(|part| !identifier(part))
    {
        return;
    }
    let inserted = scanned.insert(contents, scope, name);
    // A scope the file doesn't declare is added at its end, outside any module, so the module
    // is found at the top level then.
    let rescanned = scan(&inserted);
    let found =
        rescanned.find(scope, name).ok().flatten().is_some() || rescanned.find(&[], name).ok().flatten().is_some();
    assert!(found, "`pub mod {name};` was inserted but isn't found:\n{inserted}");
}

/// The generators' naming on any name, domain and root: accepted names and path segments are
/// plain identifiers, so no path can leave the crate's `src/` through them.
pub fn names(name: &str, domain: &str, root: &str, flags: u8) {
    let config = CerebraConfig {
        root: Some(root.to_owned()),
        use_domains: flags & 1 != 0,
        use_suffix: flags & 2 != 0,
        procedure_suffix: "Procedure".into(),
        action_suffix: "Action".into(),
        query_suffix: "Query".into(),
        log: false,
    };
    for kind in [Kind::Procedure, Kind::Action, Kind::Query] {
        if let Ok(names) = make::names(kind, name, &config) {
            assert!(identifier(&names.file), "{names:?}");
            assert!(identifier(&names.item), "{names:?}");
        }
        if let Ok(segments) = make::segments(kind, Some(domain), &config) {
            for segment in make::unclashed(segments).0 {
                assert!(identifier(&segment), "{segment:?}");
            }
        }
    }
}

/// `cerebra:run`'s reading of a typed answer, then the decoding of the JSON it builds into a
/// payload type: errors, never a panic, and a decoding error never quotes the input.
pub fn answer<P: serde::de::DeserializeOwned>(kind: u8, text: &str, json: &[u8]) {
    let kind = [Input::Bool, Input::Integer, Input::Float, Input::Text, Input::Auto][usize::from(kind % 5)];
    let _ = parse(kind, text);
    let Ok(value) = serde_json::from_slice::<Value>(json) else {
        return;
    };
    if let Err(error) = crate::runnable::decode::<P>(value) {
        // Only these forms exist, and none quotes a value: serde's messages that name fields,
        // or a generic one (`runnable::mismatch`).
        let message = error.to_string();
        let (_, reason) = message.split_once("`: ").expect("the type is named");
        assert!(
            reason == "a value has the wrong type"
                || reason.starts_with("missing field `")
                || reason.starts_with("unknown field `"),
            "a decoding error that may quote the input: {message}"
        );
    }
}

fn identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}
