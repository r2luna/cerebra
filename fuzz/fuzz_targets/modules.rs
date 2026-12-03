//! The generators' module scanner, on any file: it never panics, and in a valid Rust file a
//! module it inserts is found again.

#![no_main]

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input<'a> {
    contents: &'a str,
    scope: Vec<&'a str>,
    name: &'a str,
}

fuzz_target!(|input: Input<'_>| {
    let scope: Vec<String> = input.scope.iter().take(3).map(|part| (*part).to_owned()).collect();
    let valid = syn::parse_file(input.contents).is_ok();
    cerebra::__fuzz::modules(input.contents, &scope, input.name, valid);
});
