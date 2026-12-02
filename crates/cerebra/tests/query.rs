//! Queries, ported from PHP Brain's `tests/Feature/QueryTest.php`.
//!
//! A Rust query is a plain function: `#[cerebra::query]` leaves it unchanged and registers it
//! for `cerebra:show`.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::unused_async,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]

#[cerebra::query]
pub fn echo(value: &str) -> String {
    value.to_owned()
}

#[cerebra::query]
pub async fn greeting(first: &str, second: &str) -> laravel::Result<String> {
    Ok(format!("{first} {second}"))
}

/// "run method executes handle method".
#[laravel::test]
fn a_query_runs_with_one_argument() {
    assert_eq!(echo("testValue"), "testValue");
}

/// "run method accepts multiple arguments".
#[laravel::test]
async fn a_query_runs_with_several_arguments() -> laravel::Result<()> {
    assert_eq!(greeting("Hello", "World").await?, "Hello World");
    Ok(())
}

#[laravel::test]
fn queries_are_registered() {
    let queries = cerebra::registry::queries();
    let greeting = queries.iter().find(|info| info.name == "greeting").expect("registered");
    assert_eq!(greeting.path, "query::greeting");
    assert_eq!(greeting.arguments, [("first", "& str"), ("second", "& str")]);
    assert_eq!(greeting.output, "laravel :: Result < String >");
    assert_eq!(queries.len(), 2);
}
