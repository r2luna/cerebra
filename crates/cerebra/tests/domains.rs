//! Domain and item names in every layout (ADR 0013 D2): input styles normalized to `snake_case`,
//! and keywords, leading digits, non-ASCII names, empty and nested domains, names that would
//! shadow the prelude and unusable suffixes refused with a message that says what to write,
//! never broken code. The domain prompt is answered in every layout.

mod common;

use std::path::Path;

use cerebra::CerebraServiceProvider;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

fn a_crate() -> TempDirectory {
    let directory = TempDirectory::new("domains");
    directory.write("Cargo.toml", "[package]\nname = \"shop-app\"\n");
    directory.write("src/lib.rs", "pub mod models;\n");
    directory
}

fn console_app(envs: &'static [(&'static str, &'static str)]) -> Application {
    let directory = a_crate();
    let base = directory.path().to_path_buf();
    Application::configure()
        .for_testing(base)
        .with_envs(envs.iter().copied())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_services(move |app| {
            app.instance(directory);
        })
        .create()
}

fn base() -> std::path::PathBuf {
    laravel::config().app.base_path.clone()
}

fn exists(relative: &str) -> bool {
    base().join(relative).is_file()
}

/// Every file under the crate, relative and sorted.
fn files() -> Vec<String> {
    fn walk(directory: &Path, root: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, found);
            } else {
                found.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(&base(), &base(), &mut found);
    found.sort();
    found
}

/// `command` fails with `message`, and writes nothing.
async fn refused(app: &Application, command: &str, message: &str) {
    let before = files();
    app.command(command)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(message);
    assert_eq!(files(), before, "`{command}` wrote a file");
}

fn with_domains() -> Application {
    console_app(&[("CEREBRA_USE_DOMAINS", "true")])
}

// ------------------------------------------------------------------ normalized

/// `PascalCase`, `camelCase`, `kebab-case` and spaced domains are one `snake_case` directory,
/// and the second generation in it adds to the same module files.
#[laravel::test(app = with_domains)]
async fn domain_styles_are_one_snake_case_directory(app: Application) {
    for (index, domain) in [
        "BillingOps",
        "billingOps",
        "billing-ops",
        "'billing ops'",
        "BILLING_OPS",
    ]
    .into_iter()
    .enumerate()
    {
        app.command(&format!("make:action charge_{index} {domain}"))
            .await
            .assert_successful();
        assert!(
            exists(&format!("src/billing_ops/actions/charge_{index}.rs")),
            "{domain}"
        );
    }
    let actions = std::fs::read_to_string(base().join("src/billing_ops/actions/mod.rs")).unwrap();
    assert_eq!(
        actions,
        "pub mod charge_0;\npub mod charge_1;\npub mod charge_2;\npub mod charge_3;\npub mod charge_4;\n"
    );
    let lib = std::fs::read_to_string(base().join("src/lib.rs")).unwrap();
    assert_eq!(
        lib, "pub mod billing_ops;\npub mod models;\n",
        "declared once, in order"
    );
}

// ------------------------------------------------------------------ refused

const INVALID: &str = "isn't a valid Rust name";

/// Keywords can't name a module: refused, with an alternative.
#[laravel::test(app = with_domains)]
async fn keyword_domains_are_refused(app: Application) {
    for domain in [
        "type", "mod", "self", "crate", "async", "Self", "super", "gen", "r#type",
    ] {
        let message = if domain == "r#type" {
            "can't hold `#`"
        } else {
            "is a Rust keyword"
        };
        refused(&app, &format!("make:action charge '{domain}'"), message).await;
    }
    refused(&app, "make:action charge type", "such as `my_type`").await;
}

/// A leading digit, non-ASCII letters and punctuation are refused, each with its reason.
#[laravel::test(app = with_domains)]
async fn unusable_domains_are_refused(app: Application) {
    refused(
        &app,
        "make:action charge 2fa",
        "can't start with a digit: put a word first, such as `v2fa`",
    )
    .await;
    refused(&app, "make:action charge 'café'", "generated names are ASCII").await;
    refused(&app, "make:action charge '日本'", "generated names are ASCII").await;
    refused(&app, "make:action charge 'billing!'", "can't hold `!`").await;
    refused(&app, "make:action charge '__'", "nothing of it is left in snake_case").await;
    refused(&app, "make:action charge '_ _'", INVALID).await;
    refused(&app, "make:action charge ''", "a domain is required").await;
    refused(&app, "make:action charge '   '", "a domain is required").await;
}

/// Nested domains aren't supported: refused, with what to write instead.
#[laravel::test(app = with_domains)]
async fn nested_domains_are_refused(app: Application) {
    for domain in [
        "billing/invoices",
        "billing::invoices",
        "billing.invoices",
        "'billing\\invoices'",
    ] {
        refused(
            &app,
            &format!("make:action charge {domain}"),
            "is a domain inside a domain",
        )
        .await;
    }
    refused(
        &app,
        "make:action charge Billing/Invoices",
        "such as `billing_invoices`, or set CEREBRA_ROOT to the outer domain",
    )
    .await;
}

/// Item names: keywords, a leading digit and non-ASCII letters are refused too.
#[laravel::test(app = with_domains)]
async fn unusable_item_names_are_refused(app: Application) {
    refused(&app, "make:action type billing", "is a Rust keyword").await;
    refused(&app, "make:query 1st billing", "can't start with a digit").await;
    refused(&app, "make:procedure 'Naïve' billing", "generated names are ASCII").await;
}

/// A procedure's struct can't take a name its file imports from the prelude: `impl Procedure for
/// Procedure` wouldn't compile.
#[laravel::test(app = with_domains)]
async fn prelude_names_are_refused_for_procedures(app: Application) {
    for name in [
        "Procedure",
        "Steps",
        "Step",
        "Flow",
        "Payload",
        "Sensitive",
        "SensitiveString",
        "Serialize",
    ] {
        refused(
            &app,
            &format!("make:procedure {name} billing"),
            &format!("would shadow `cerebra::prelude::{name}`"),
        )
        .await;
    }
    // An action or a query of the same name is a function: nothing is shadowed.
    app.command("make:action flow billing").await.assert_successful();
}

fn with_suffix() -> Application {
    console_app(&[("CEREBRA_USE_SUFFIX", "true")])
}

/// With suffixes on, the name `Procedure` is the suffix itself, kept once: still a prelude name.
#[laravel::test(app = with_suffix)]
async fn the_suffix_alone_is_refused_for_a_procedure(app: Application) {
    refused(
        &app,
        "make:procedure Procedure",
        "would shadow `cerebra::prelude::Procedure`",
    )
    .await;
    app.command("make:procedure Checkout").await.assert_successful();
    assert!(exists("src/procedures/checkout_procedure.rs"));
}

fn with_a_bad_suffix() -> Application {
    console_app(&[("CEREBRA_USE_SUFFIX", "true"), ("CEREBRA_ACTION_SUFFIX", "Do-It!")])
}

/// A suffix that can't end a Rust name is a configuration error, named as one.
#[laravel::test(app = with_a_bad_suffix)]
async fn an_unusable_suffix_is_refused(app: Application) {
    refused(
        &app,
        "make:action charge",
        "CEREBRA_ACTION_SUFFIX is `Do-It!`, which can't end a Rust name",
    )
    .await;
    app.command("make:query totals").await.assert_successful();
}

// ------------------------------------------------------------------ the domain prompt

fn flat_suffixed() -> Application {
    console_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_USE_SUFFIX", "true")])
}

fn rooted() -> Application {
    console_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "logic")])
}

fn renamed_root() -> Application {
    console_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "cerebra")])
}

fn nested_root() -> Application {
    console_app(&[
        ("CEREBRA_USE_DOMAINS", "true"),
        ("CEREBRA_ROOT", "app/logic"),
        ("CEREBRA_USE_SUFFIX", "true"),
    ])
}

/// With no domain given, the generator asks for one, answered here, and writes into it; then a
/// command with every argument missing asks for the name, the domain and the test.
async fn prompted(app: &Application, directory: &str, suffix: &str) {
    app.command("make:action seed billing").await.assert_successful();
    app.command("make:procedure Ship shipping").await.assert_successful();
    app.command("make:query report")
        .expects_question("What domain does it belong to?", "shipping")
        .await
        .assert_successful();
    assert!(exists(&format!(
        "{directory}/shipping/queries/report{}.rs",
        suffix_of(suffix, "query")
    )));
    app.command("make:action")
        .expects_question("What should the action be named?", "refund")
        .expects_question("What domain does it belong to?", "billing")
        .expects_confirmation("Create a test too?", true)
        .await
        .assert_successful();
    assert!(exists(&format!(
        "{directory}/billing/actions/refund{}.rs",
        suffix_of(suffix, "action")
    )));
    assert!(exists(&format!("tests/refund{}.rs", suffix_of(suffix, "action"))));
}

fn suffix_of(on: &str, suffix: &str) -> String {
    if on.is_empty() {
        String::new()
    } else {
        format!("_{suffix}")
    }
}

#[laravel::test(app = with_domains)]
async fn the_domain_prompt_works_flat(app: Application) {
    prompted(&app, "src", "").await;
}

#[laravel::test(app = flat_suffixed)]
async fn the_domain_prompt_works_with_suffixes(app: Application) {
    prompted(&app, "src", "on").await;
}

#[laravel::test(app = rooted)]
async fn the_domain_prompt_works_under_a_root(app: Application) {
    prompted(&app, "src/logic", "").await;
}

#[laravel::test(app = renamed_root)]
async fn the_domain_prompt_works_under_a_renamed_root(app: Application) {
    prompted(&app, "src/cerebra_app", "").await;
}

#[laravel::test(app = nested_root)]
async fn the_domain_prompt_works_under_a_nested_root(app: Application) {
    prompted(&app, "src/app/logic", "on").await;
}
