//! `cerebra:run` with colliding names (Codex's Phase 6 review): a sync procedure named like an
//! action's path, and two procedures with one name. In a test binary of their own, since the
//! duplicate is left out of every picker of the binary.

#![allow(clippy::unused_async, reason = "fixtures stand in for user code")]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use cerebra::CerebraServiceProvider;
use cerebra::prelude::*;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

static ACTION_RUNS: AtomicUsize = AtomicUsize::new(0);

#[cerebra::action]
pub async fn marked(_payload: &mut ()) {
    ACTION_RUNS.fetch_add(1, Ordering::SeqCst);
}

/// Named like the action's path: a different target, of another kind.
#[cerebra::procedure(name = "run_collision::marked")]
pub struct Colliding;

impl Procedure for Colliding {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

#[cerebra::procedure(name = "run_collision.twice")]
pub struct First;

impl Procedure for First {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

#[cerebra::procedure(name = "run_collision.twice")]
pub struct Second;

impl Procedure for Second {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

fn app() -> Application {
    let directory = TempDirectory::new("collision");
    let base = directory.path().to_path_buf();
    Application::configure()
        .for_testing(base)
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_services(move |app| {
            app.instance(directory);
        })
        .create()
}

fn recorded(entries: &serde_json::Value) {
    let path = laravel::config().app.storage_path("cerebra/history.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, entries.to_string()).unwrap();
}

/// The picker tells the procedure from the action by kind; the twice-registered name is left
/// out, with a warning.
#[laravel::test(app = app)]
async fn the_picker_tells_targets_apart(app: Application) {
    assert_eq!(Colliding::NAME, marked::NAME);
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", format!("procedure:{}", Colliding::NAME))
        .expects_password("Payload (JSON)", "null")
        .expects_confirmation("Execute?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("`procedure:run_collision.twice` is registered twice")
        .assert_error_output_contains("Colliding::run(..)");
}

/// A recorded action reruns the action, not the procedure with the same name; a recorded run of
/// the twice-registered name is refused.
#[laravel::test(app = app)]
async fn a_rerun_finds_its_target_by_kind(app: Application) {
    recorded(&serde_json::json!([
        { "target": marked::NAME, "kind": "action", "mode": "now", "payload": null, "timestamp": "t" },
        { "target": "run_collision.twice", "kind": "procedure", "mode": "now", "payload": null, "timestamp": "t" },
    ]));
    let before = ACTION_RUNS.load(Ordering::SeqCst);
    app.command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("marked::run(..)");
    assert_eq!(ACTION_RUNS.load(Ordering::SeqCst), before + 1, "the action ran");
    app.command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "2".to_owned())
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("isn't a registered procedure any more, or is registered twice");
}
