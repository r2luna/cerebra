//! The generators never write outside the crate (ADR 0012 D3): path traversal in names,
//! domains, `CEREBRA_ROOT` and `--model`, absolute paths, and symbolic links that lead out of
//! the crate are refused before anything is written, in the crate or outside it.

mod common;

use std::path::{Path, PathBuf};

use cerebra::CerebraServiceProvider;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

/// A crate, and a sibling directory outside it that a traversal would reach.
struct Sandbox {
    root: TempDirectory,
}

impl Sandbox {
    fn new() -> Self {
        let root = TempDirectory::new("generator-paths");
        root.write("crate/Cargo.toml", "[package]\nname = \"shop-app\"\n");
        root.write("crate/src/lib.rs", "pub mod models;\n");
        root.write("outside/keep.rs", "// outside the crate\n");
        Self { root }
    }

    fn base(&self) -> PathBuf {
        self.root.path().join("crate")
    }
}

fn app_with(envs: &'static [(&'static str, &'static str)], prepare: fn(&Path)) -> Application {
    let sandbox = Sandbox::new();
    let base = sandbox.base();
    prepare(&base);
    Application::configure()
        .for_testing(base)
        .with_envs(envs.iter().copied())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_services(move |app| {
            app.instance(sandbox);
        })
        .create()
}

fn plain() -> Application {
    app_with(&[], |_| {})
}

fn with_domains() -> Application {
    app_with(&[("CEREBRA_USE_DOMAINS", "true")], |_| {})
}

/// Every file under `directory`, relative to it, sorted.
fn files(directory: &Path) -> Vec<String> {
    fn walk(directory: &Path, base: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            let kind = entry.file_type().expect("a file type");
            if kind.is_dir() {
                walk(&path, base, found);
            } else {
                found.push(path.strip_prefix(base).expect("under the base").display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(directory, directory, &mut found);
    found.sort();
    found
}

/// The sandbox: the crate and its sibling.
fn sandbox() -> PathBuf {
    laravel::config()
        .app
        .base_path
        .parent()
        .expect("the sandbox")
        .to_path_buf()
}

/// Run `command`, which must fail with `message`, and check nothing was written anywhere in
/// the sandbox.
async fn refused(app: &Application, command: &str, message: &str) {
    let before = files(&sandbox());
    app.command(command)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(message);
    assert_eq!(files(&sandbox()), before, "`{command}` wrote a file");
}

const INVALID: &str = "isn't a valid Rust name";

/// Names that would leave the kind's directory are refused as names.
#[laravel::test(app = plain)]
async fn traversal_names_are_refused(app: Application) {
    for name in [
        "../escape",
        "../../outside/keep",
        "'..'",
        "./here",
        "a/../b",
        "a/b",
        "/tmp/absolute",
        "'C:\\\\Windows\\\\x'",
        "'..\\\\escape'",
        "~/home",
        "%2e%2e/escape",
        "'name\u{0}'",
        "'.hidden'",
        "'mod.rs'",
    ] {
        for kind in ["procedure", "action", "query"] {
            refused(&app, &format!("make:{kind} {name}"), INVALID).await;
        }
    }
    assert!(!sandbox().join("escape.rs").exists());
}

/// A domain with a path in it is refused, and so is one that is only dots.
#[laravel::test(app = with_domains)]
async fn traversal_domains_are_refused(app: Application) {
    for domain in ["../outside", "/tmp", "'..\\\\x'", "./x"] {
        refused(&app, &format!("make:action charge {domain}"), INVALID).await;
    }
    // Two names around the climb: a nested domain, refused as one (ADR 0013 D2).
    for domain in ["a/../b", "billing/../../x"] {
        refused(
            &app,
            &format!("make:action charge {domain}"),
            "is a domain inside a domain",
        )
        .await;
    }
    for domain in ["..", "'.'", "'...'"] {
        refused(&app, &format!("make:action charge {domain}"), INVALID).await;
    }
}

fn root_upward() -> Application {
    app_with(&[("CEREBRA_ROOT", "../outside")], |_| {})
}

fn root_absolute() -> Application {
    app_with(&[("CEREBRA_ROOT", "/tmp/cerebra-absolute")], |_| {})
}

fn root_inner_dots() -> Application {
    app_with(&[("CEREBRA_ROOT", "logic/../../outside")], |_| {})
}

/// A `CEREBRA_ROOT` that climbs out of `src/` is refused; an absolute one stays under `src/`.
#[laravel::test(app = root_upward)]
async fn an_upward_root_is_refused(app: Application) {
    refused(&app, "make:action charge", INVALID).await;
}

#[laravel::test(app = root_inner_dots)]
async fn a_root_with_dots_inside_is_refused(app: Application) {
    refused(&app, "make:action charge", INVALID).await;
}

#[laravel::test(app = root_absolute)]
async fn an_absolute_root_stays_in_the_crate(app: Application) {
    app.command("make:action charge").await.assert_successful();
    assert!(
        laravel::config()
            .app
            .base_path
            .join("src/tmp/cerebra_absolute/actions/charge.rs")
            .is_file()
    );
    assert!(!Path::new("/tmp/cerebra-absolute").exists());
}

/// A model name is a type name: a path is refused.
#[laravel::test(app = plain)]
async fn a_model_path_is_refused(app: Application) {
    for model in ["../user", "crate::User", "'super::User'", "/user"] {
        refused(&app, &format!("make:query users --model {model}"), INVALID).await;
    }
}

#[cfg(unix)]
fn symlinked_directory() -> Application {
    app_with(&[], |base| {
        std::os::unix::fs::symlink(base.join("../outside"), base.join("src/actions")).unwrap();
    })
}

#[cfg(unix)]
fn symlinked_tests() -> Application {
    app_with(&[], |base| {
        std::os::unix::fs::symlink(base.join("../outside"), base.join("tests")).unwrap();
    })
}

#[cfg(unix)]
fn symlinked_lib() -> Application {
    app_with(&[], |base| {
        std::fs::rename(base.join("src/lib.rs"), base.join("../outside/lib.rs")).unwrap();
        std::os::unix::fs::symlink(base.join("../outside/lib.rs"), base.join("src/lib.rs")).unwrap();
    })
}

#[cfg(unix)]
fn symlinked_src() -> Application {
    app_with(&[], |base| {
        std::fs::rename(base.join("src"), base.join("../outside/src")).unwrap();
        std::os::unix::fs::symlink(base.join("../outside/src"), base.join("src")).unwrap();
    })
}

#[cfg(unix)]
fn dangling_destination() -> Application {
    app_with(&[], |base| {
        std::fs::create_dir_all(base.join("src/actions")).unwrap();
        std::fs::write(base.join("src/actions/mod.rs"), "pub mod charge;\n").unwrap();
        std::fs::write(base.join("src/lib.rs"), "pub mod actions;\npub mod models;\n").unwrap();
        std::os::unix::fs::symlink(base.join("../outside/planted.rs"), base.join("src/actions/charge.rs")).unwrap();
    })
}

const OUTSIDE: &str = "resolves outside the crate's directory";

/// A kind's directory that is a link out of the crate is refused.
#[cfg(unix)]
#[laravel::test(app = symlinked_directory)]
async fn a_symlinked_kind_directory_is_refused(app: Application) {
    refused(&app, "make:action charge", OUTSIDE).await;
}

/// `--test` into a `tests/` directory that is a link out of the crate is refused.
#[cfg(unix)]
#[laravel::test(app = symlinked_tests)]
async fn a_symlinked_tests_directory_is_refused(app: Application) {
    refused(&app, "make:action charge --test", OUTSIDE).await;
}

/// A crate root file that is a link out of the crate is never edited.
#[cfg(unix)]
#[laravel::test(app = symlinked_lib)]
async fn a_symlinked_crate_root_is_refused(app: Application) {
    refused(&app, "make:procedure checkout", OUTSIDE).await;
    assert_eq!(
        std::fs::read_to_string(sandbox().join("outside/lib.rs")).unwrap(),
        "pub mod models;\n"
    );
}

/// A `src/` that is a link out of the crate is refused as a whole.
#[cfg(unix)]
#[laravel::test(app = symlinked_src)]
async fn a_symlinked_src_is_refused(app: Application) {
    refused(&app, "make:query totals", OUTSIDE).await;
}

/// A dangling link planted where the new file goes is never followed: the generation fails and
/// the link's target isn't created.
#[cfg(unix)]
#[laravel::test(app = dangling_destination)]
async fn a_planted_link_at_the_destination_is_never_followed(app: Application) {
    let before = files(&sandbox());
    app.command("make:action charge").await.assert_exit_code(1);
    assert_eq!(files(&sandbox()), before);
    assert!(!sandbox().join("outside/planted.rs").exists());
}

/// The audit's further names (I4): a NUL, a non-ASCII letter, `self` and `crate`.
#[laravel::test(app = plain)]
async fn the_audit_s_names_are_refused(app: Application) {
    for name in ["'a\u{0}b'", "'é'", "self", "crate", "Self", "super"] {
        refused(&app, &format!("make:action {name}"), INVALID).await;
    }
}

fn path_upward() -> Application {
    app_with(&[("CEREBRA_ROOT", "logic")], |base| {
        std::fs::write(
            base.join("src/lib.rs"),
            "#[path = \"../../outside/logic.rs\"] pub mod logic;\n",
        )
        .unwrap();
    })
}

fn path_absolute() -> Application {
    app_with(&[("CEREBRA_ROOT", "logic")], |base| {
        std::fs::write(
            base.join("src/lib.rs"),
            "#[path = \"/tmp/cerebra-audit-logic.rs\"] pub mod logic;\n",
        )
        .unwrap();
    })
}

fn path_in_inline_module() -> Application {
    app_with(&[("CEREBRA_ROOT", "logic")], |base| {
        std::fs::write(
            base.join("src/lib.rs"),
            "pub mod logic { #[path = \"../../../outside/x.rs\"] pub mod actions; }\n",
        )
        .unwrap();
    })
}

#[cfg(unix)]
fn symlinked_module_file() -> Application {
    app_with(&[("CEREBRA_ROOT", "logic")], |base| {
        std::fs::write(base.join("src/lib.rs"), "pub mod logic;\n").unwrap();
        std::fs::write(base.join("../outside/logic.rs"), "// outside\n").unwrap();
        std::os::unix::fs::symlink(base.join("../outside/logic.rs"), base.join("src/logic.rs")).unwrap();
    })
}

/// A `#[path]` that leaves the crate, an absolute one, and one inside an inline module.
#[laravel::test(app = path_upward)]
async fn a_path_attribute_leaving_the_crate_is_refused(app: Application) {
    let before = files(&sandbox());
    app.command("make:action evil").await.assert_exit_code(1);
    assert_eq!(files(&sandbox()), before);
}

#[laravel::test(app = path_absolute)]
async fn an_absolute_path_attribute_is_refused(app: Application) {
    let before = files(&sandbox());
    app.command("make:action evil").await.assert_exit_code(1);
    assert_eq!(files(&sandbox()), before);
    assert!(!Path::new("/tmp/cerebra-audit-logic.rs").exists());
}

#[laravel::test(app = path_in_inline_module)]
async fn a_path_attribute_in_an_inline_module_is_refused(app: Application) {
    let before = files(&sandbox());
    app.command("make:action evil").await.assert_exit_code(1);
    assert_eq!(files(&sandbox()), before);
}

/// A module file that is a link out of the crate is never written through.
#[cfg(unix)]
#[laravel::test(app = symlinked_module_file)]
async fn a_symlinked_module_file_is_refused(app: Application) {
    refused(&app, "make:action evil", OUTSIDE).await;
    assert_eq!(
        std::fs::read_to_string(sandbox().join("outside/logic.rs")).unwrap(),
        "// outside\n"
    );
}
