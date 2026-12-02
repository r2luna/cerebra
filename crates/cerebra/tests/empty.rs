//! The console with nothing registered: a test binary without procedures, actions or queries.
//! `ShowBrainCommandTest` "throws exception when brain is empty" and `RunBrainCommandTest`
//! "shows error when no processes or tasks found".

mod common;

use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn show_fails_when_nothing_is_registered(app: Application) {
    app.command("cerebra:show")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Cerebra found no procedures, actions or queries.");
}

#[laravel::test(app = common::create)]
async fn run_fails_when_nothing_is_registered(app: Application) {
    app.command("cerebra:run")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No procedures or actions found");
}
