//! The generators' output compiles, through the generated crate root (ADR 0007 D2).
//!
//! `make:procedure`, `make:action` and `make:query` run in a temporary crate whose library is
//! named `shop_app`, under three configurations, and what they write must equal
//! `tests/generated/`, byte for byte. This test crate compiles those files as its own modules:
//! the generated `src/lib.rs` is included in `app_root`, whose `#[path]` makes its module
//! declarations load the generated tree, so a file the generator didn't declare isn't compiled.
//! `extern crate self as shop_app` makes the generated tests' `use shop_app::…` and
//! `#[laravel::test(app = ::shop_app::testing::create)]` resolve here, as in an application with
//! a renamed library, and the generated tests run with the others.
//!
//! After changing a stub, regenerate with `CEREBRA_BLESS=1 cargo test -p cerebra --test generated`
//! and review the diff.

#![allow(clippy::unused_async, reason = "generated code stands in for user code")]

extern crate self as shop_app;

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cerebra::CerebraServiceProvider;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

/// The application factory the generated tests name (`::shop_app::testing::create`).
pub mod testing {
    #[must_use]
    pub fn create() -> laravel::Application {
        super::common::create()
    }
}

/// The model `make:query --model User` reads, on the test migrations' `users` table.
pub mod models {
    #[laravel::model::model]
    pub struct User {
        pub id: i64,
        pub email: String,
    }
}

/// The generated crate root, with the modules it declares.
#[path = "generated/src"]
pub mod app_root {
    include!("generated/src/lib.rs");
}

pub use app_root::*;

#[path = "generated/tests/register_user.rs"]
mod register_user_test;

#[path = "generated/tests/create_user.rs"]
mod create_user_test;

#[path = "generated/tests/find_users.rs"]
mod find_users_test;

#[path = "generated/tests/charge_card_action.rs"]
mod charge_card_action_test;

#[path = "generated/tests/archive_order.rs"]
mod archive_order_test;

fn generator(base: &Path, envs: &[(&str, &str)]) -> Application {
    Application::configure()
        .for_testing(base)
        .with_envs(envs.iter().copied())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .create()
}

/// Every file under `root`, by relative path, but the crate's `Cargo.toml`: a manifest in
/// `tests/generated/` would look like a package of its own to Cargo.
fn files(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("under the root").to_path_buf();
                if relative != Path::new("Cargo.toml") {
                    files.insert(relative, std::fs::read_to_string(&path).expect("text"));
                }
            }
        }
    }
    files
}

#[laravel::test]
async fn the_generators_write_the_golden_files() {
    let crate_dir = TempDirectory::new("generated");
    crate_dir.write("Cargo.toml", "[package]\nname = \"shop-app\"\nedition = \"2024\"\n");
    // Custom layouts the generators follow (ADR 0009 D2): a module at another `#[path]`, an
    // inline module, and an inline module with `#[path]`.
    crate_dir.write(
        "src/lib.rs",
        "// The application's library.\n\n#[path = \"custom/logic_root.rs\"]\npub mod logic;\n\npub mod inline_app {\n    //! Declared inline.\n}\n\n#[path = \"elsewhere\"]\npub mod moved {}\n",
    );
    crate_dir.write("src/custom/logic_root.rs", "//! Loaded with `#[path]`.\n");

    let defaults = generator(crate_dir.path(), &[]);
    for command in [
        "make:procedure RegisterUser --test",
        "make:action create_user --test",
        "make:query FindUsers --model User --test",
        "make:query count_orders",
    ] {
        defaults.command(command).await.assert_successful();
    }
    let domains = generator(
        crate_dir.path(),
        &[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_USE_SUFFIX", "true")],
    );
    for command in [
        "make:procedure Checkout billing",
        "make:action charge_card billing --test",
    ] {
        domains.command(command).await.assert_successful();
    }
    // An opt-in root named like the `cerebra` crate is renamed, with a warning.
    let rooted = generator(crate_dir.path(), &[("CEREBRA_ROOT", "cerebra")]);
    rooted
        .command("make:action notify_user")
        .await
        .assert_successful()
        .assert_error_output_contains("would shadow the `cerebra` crate");

    generator(crate_dir.path(), &[("CEREBRA_ROOT", "logic")])
        .command("make:action archive_order --test")
        .await
        .assert_successful();
    generator(crate_dir.path(), &[("CEREBRA_ROOT", "inline_app")])
        .command("make:query open_orders")
        .await
        .assert_successful();
    // An inline module with `#[path]`: its files go where the path points.
    generator(crate_dir.path(), &[("CEREBRA_ROOT", "moved")])
        .command("make:action ship_order")
        .await
        .assert_successful();

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/generated");
    let generated = files(crate_dir.path());
    if std::env::var_os("CEREBRA_BLESS").is_some() {
        let _ = std::fs::remove_dir_all(&golden);
        for (path, contents) in &generated {
            let path = golden.join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
            std::fs::write(path, contents).expect("a golden file");
        }
    }
    let expected = files(&golden);
    assert_eq!(
        generated.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>(),
        "the generated files"
    );
    for (path, contents) in &generated {
        assert_eq!(contents, &expected[path], "{}", path.display());
    }
}
