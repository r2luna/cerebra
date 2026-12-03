//! The generators' names, domains and roots: whatever is typed, what they accept is a plain
//! identifier, so no path leaves the crate.

#![no_main]

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input<'a> {
    name: &'a str,
    domain: &'a str,
    root: &'a str,
    flags: u8,
}

fuzz_target!(|input: Input<'_>| {
    cerebra::__fuzz::names(input.name, input.domain, input.root, input.flags);
});
