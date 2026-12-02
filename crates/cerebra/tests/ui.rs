//! Compile-fail tests: the macros' errors must point at the mistake and say how to fix it.
//!
//! Regenerate the expected output with `TRYBUILD=overwrite cargo test --test ui`, then
//! review the `.stderr` diff. The output depends on the compiler version pinned in `mise.toml`.

#[test]
fn macro_errors_are_readable() {
    trybuild::TestCases::new().compile_fail("tests/ui/*.rs");
}
