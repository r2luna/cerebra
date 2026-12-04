//! `make:procedure`, `make:action`, `make:query` and `cerebra:show` (ADR 0007), ported from PHP
//! Brain's `BaseCommandTest`, `ShowBrainCommandTest`, `PrinterTest` and `BrainMapTest` where
//! they apply. `tests/generated.rs` proves the generated code compiles.

#![allow(
    clippy::missing_errors_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

mod common;

use cerebra::CerebraServiceProvider;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

// ------------------------------------------------------------------ fixtures

pub mod billing {
    pub mod procedures {
        use cerebra::prelude::*;

        use crate::billing::actions::{charge_card, notify};
        use crate::billing::payload::Order;

        /// A nested procedure.
        #[cerebra::procedure]
        pub struct Receipt;

        impl Procedure for Receipt {
            type Payload = Order;

            fn steps() -> Steps<Order> {
                steps![notify]
            }
        }

        /// A queued procedure.
        #[cerebra::procedure(queued)]
        pub struct Batch;

        impl Procedure for Batch {
            type Payload = Order;

            fn steps() -> Steps<Order> {
                steps![notify]
            }
        }

        #[cerebra::procedure(durable, name = "console.checkout")]
        pub struct Checkout;

        impl Procedure for Checkout {
            type Payload = Order;

            fn steps() -> Steps<Order> {
                steps![charge_card, notify, Receipt]
            }
        }
    }

    pub mod actions {
        use crate::billing::payload::Order;

        fn has_total(order: &Order) -> bool {
            order.total > 0
        }

        #[cerebra::action(run_if = has_total)]
        pub async fn charge_card(_order: &mut Order) {}

        #[cerebra::action(queued)]
        pub async fn notify(_order: &Order) {}

        /// A subdirectory of `actions`: Brain's group (ADR 0009 D1).
        pub mod refunds {
            use crate::billing::payload::Order;

            #[cerebra::action]
            pub async fn partial_refund(_order: &mut Order) {}
        }
    }

    pub mod queries {
        #[cerebra::query]
        pub async fn revenue() -> u32 {
            0
        }
    }

    pub mod payload {
        use cerebra::SensitiveString;
        use serde::{Deserialize, Serialize};

        #[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
        pub struct Order {
            pub email: String,
            #[sensitive]
            pub card: SensitiveString,
            pub total: u32,
        }
    }
}

pub mod crm {
    pub mod queries {
        #[cerebra::query]
        #[must_use]
        pub fn find_customers(name: &str) -> Vec<String> {
            vec![name.to_owned()]
        }
    }
}

/// Outside the `procedures`/`actions`/`queries` layout: no domain.
#[cerebra::action]
pub async fn audit(_order: &mut billing::payload::Order) {}

// ------------------------------------------------------------------ applications

fn console_app(directory: TempDirectory, envs: &[(&str, &str)]) -> Application {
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

/// A crate with `src/lib.rs`, the base path of the application.
fn a_crate() -> TempDirectory {
    let directory = TempDirectory::new("console");
    directory.write("Cargo.toml", "[package]\nname = \"shop-app\"\n");
    directory.write("src/lib.rs", "pub mod models;\n");
    directory
}

fn base() -> std::path::PathBuf {
    laravel::config().app.base_path.clone()
}

fn read(relative: &str) -> Option<String> {
    std::fs::read_to_string(base().join(relative)).ok()
}

fn write(relative: &str, contents: &str) {
    let path = base().join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn app() -> Application {
    console_app(a_crate(), &[])
}

fn with_domains() -> Application {
    console_app(a_crate(), &[("CEREBRA_USE_DOMAINS", "true")])
}

fn with_suffix() -> Application {
    console_app(a_crate(), &[("CEREBRA_USE_SUFFIX", "true")])
}

fn rooted() -> Application {
    console_app(a_crate(), &[("CEREBRA_ROOT", "logic")])
}

fn rooted_like_the_crate() -> Application {
    console_app(a_crate(), &[("CEREBRA_ROOT", "cerebra")])
}

fn without_a_crate_root() -> Application {
    console_app(TempDirectory::new("console"), &[])
}

// ------------------------------------------------------------------ make:*

/// BaseCommandTest: by default the file goes in the kind's directory under `src/`, Laravel
/// Rust's flat layout, and every module on the way is declared.
#[laravel::test(app = app)]
async fn make_procedure_creates_the_file_and_declares_its_modules(app: Application) {
    app.command("make:procedure RegisterUser")
        .await
        .assert_successful()
        .assert_error_output_contains("Created src/procedures/register_user.rs")
        .assert_error_output_contains("Declared the module in src/lib.rs");
    let file = read("src/procedures/register_user.rs").unwrap();
    assert!(file.contains("pub struct RegisterUser;"), "{file}");
    assert!(file.contains("pub struct RegisterUserPayload {}"), "{file}");
    assert_eq!(read("src/lib.rs").unwrap(), "pub mod models;\npub mod procedures;\n");
    assert_eq!(read("src/procedures/mod.rs").unwrap(), "pub mod register_user;\n");
    assert_eq!(read("tests/register_user.rs"), None, "no test without --test");
}

/// A root is opt-in: `CEREBRA_ROOT=logic` gives `src/logic/<kind>/`.
#[laravel::test(app = rooted)]
async fn a_root_is_opt_in(app: Application) {
    app.command("make:action notify").await.assert_successful();
    assert!(read("src/logic/actions/notify.rs").is_some());
    assert_eq!(read("src/lib.rs").unwrap(), "pub mod logic;\npub mod models;\n");
    assert_eq!(read("src/logic/mod.rs").unwrap(), "pub mod actions;\n");
}

/// A root named like the `cerebra` crate would shadow it in `src/lib.rs`: it is renamed, with
/// a warning.
#[laravel::test(app = rooted_like_the_crate)]
async fn a_root_named_like_the_crate_is_renamed(app: Application) {
    app.command("make:action notify")
        .await
        .assert_successful()
        .assert_error_output_contains("would shadow the `cerebra` crate in src/lib.rs: using `src/cerebra_app/`")
        .assert_error_output_contains("Created src/cerebra_app/actions/notify.rs");
    assert_eq!(read("src/lib.rs").unwrap(), "pub mod cerebra_app;\npub mod models;\n");
    assert!(read("src/cerebra").is_none());
}

/// Declarations are idempotent, and a module declared in `<dir>.rs` is reused.
#[laravel::test(app = app)]
async fn existing_declarations_are_kept(app: Application) {
    write("src/lib.rs", "pub(crate) mod actions;\n");
    write("src/actions.rs", "//! The actions.\n");
    app.command("make:action create_user").await.assert_successful();
    app.command("make:action delete_user").await.assert_successful();
    assert_eq!(read("src/lib.rs").unwrap(), "pub(crate) mod actions;\n");
    assert_eq!(
        read("src/actions.rs").unwrap(),
        "//! The actions.\npub mod create_user;\npub mod delete_user;\n"
    );
    assert!(read("src/actions/mod.rs").is_none(), "the sibling file is the module");
    let action = read("src/actions/delete_user.rs").unwrap();
    assert!(
        action.contains("pub async fn delete_user(payload: &mut DeleteUserPayload)"),
        "{action}"
    );
}

/// ADR 0009 D2: a module declared inline or at another `#[path]` is followed, as rustc resolves
/// it, instead of refused.
#[laravel::test(app = app)]
async fn inline_and_relocated_modules_are_followed(app: Application) {
    write("src/lib.rs", "pub mod actions {}\n");
    app.command("make:action notify").await.assert_successful();
    assert_eq!(
        read("src/lib.rs").unwrap(),
        "pub mod actions {\n    pub mod notify;\n}\n"
    );
    assert!(
        read("src/actions/notify.rs").is_some(),
        "under the inline module's directory"
    );

    write("src/lib.rs", "#[path = \"jobs.rs\"]\npub mod queries;\n");
    write("src/jobs.rs", "");
    app.command("make:query totals").await.assert_successful();
    assert_eq!(read("src/jobs.rs").unwrap(), "pub mod totals;\n");
    assert!(read("src/totals.rs").is_some(), "next to the `#[path]` file");
}

/// What can't be followed safely is refused, saying why, and nothing is written.
#[laravel::test(app = app)]
async fn layouts_that_depend_on_the_build_are_refused(app: Application) {
    for (lib, expected) in [
        (
            "#[cfg(unix)]\npub mod actions;\n#[cfg(not(unix))]\npub mod actions;\n",
            "src/lib.rs declares `actions` more than once",
        ),
        (
            "#[cfg_attr(test, path = \"fake.rs\")]\npub mod actions;\n",
            "src/lib.rs declares `actions` with `#[cfg_attr(.., path = ..)]`",
        ),
        (
            "#[path = \"../../outside.rs\"]\npub mod actions;\n",
            "which leads outside the crate's directory",
        ),
    ] {
        write("src/lib.rs", lib);
        app.command("make:action notify")
            .await
            .assert_exit_code(1)
            .assert_error_output_contains(expected);
        assert_eq!(read("src/lib.rs").unwrap(), lib);
        assert!(read("src/actions").is_none(), "nothing written");
    }
}

/// A file that exists isn't overwritten.
#[laravel::test(app = app)]
async fn an_existing_file_is_never_overwritten(app: Application) {
    write("src/queries/active_users.rs", "// mine\n");
    app.command("make:query active_users")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("src/queries/active_users.rs already exists");
    assert_eq!(read("src/queries/active_users.rs").unwrap(), "// mine\n");
    assert_eq!(read("src/lib.rs").unwrap(), "pub mod models;\n", "nothing declared");
}

/// A destination that can't be written is found before anything is: the crate is unchanged,
/// and a retry works once it is fixed.
#[laravel::test(app = app)]
async fn a_blocked_destination_changes_nothing(app: Application) {
    write("tests", "a file where the directory goes");
    app.command("make:action audit --test")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("tests is a file, not a directory");
    assert_eq!(read("src/lib.rs").unwrap(), "pub mod models;\n");
    assert!(read("src/actions/audit.rs").is_none());
    std::fs::remove_file(base().join("tests")).unwrap();
    app.command("make:action audit --test").await.assert_successful();
    assert!(read("tests/audit.rs").is_some());
}

/// `--test` writes a test that imports from the crate's library, named as in `Cargo.toml`, and
/// names its application factory there.
#[laravel::test(app = app)]
async fn a_test_uses_the_library_s_name(app: Application) {
    write("Cargo.toml", "[package]\nname = 'shop-app' # the application\n");
    app.command("make:query active_users --model user --test")
        .await
        .assert_successful();
    let test = read("tests/active_users.rs").unwrap();
    assert!(test.contains("use shop_app::queries::active_users;"), "{test}");
    assert!(
        test.contains("#[laravel::test(app = ::shop_app::testing::create)]"),
        "{test}"
    );
    let query = read("src/queries/active_users.rs").unwrap();
    assert!(query.contains("use crate::models::User;"), "{query}");
    app.command("make:query active_users --test")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("already exists");
}

/// A manifest that isn't TOML is reported before anything is written.
#[laravel::test(app = app)]
async fn an_invalid_manifest_is_reported_first(app: Application) {
    write("Cargo.toml", "[package\nname =");
    app.command("make:action audit --test")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Cargo.toml isn't valid TOML");
    assert!(read("src/actions").is_none());
}

/// BaseCommandTest's prompts: a missing name is asked for, then whether to create a test.
#[laravel::test(app = app)]
async fn a_missing_name_is_asked_for(app: Application) {
    app.command("make:action")
        .expects_question("What should the action be named?", "SendInvoice")
        .expects_confirmation("Create a test too?", true)
        .await
        .assert_successful();
    assert!(read("src/actions/send_invoice.rs").is_some());
    assert!(read("tests/send_invoice.rs").is_some());
}

/// `possibleDomains`: with domains on, a missing domain is asked for, suggesting the domains
/// that exist.
#[laravel::test(app = with_domains)]
async fn a_missing_domain_is_asked_for(app: Application) {
    write("src/billing/actions/mod.rs", "");
    app.command("make:procedure Checkout")
        .expects_question("What domain does it belong to?", "Billing")
        .await
        .assert_successful();
    assert!(read("src/billing/procedures/checkout.rs").is_some());
    assert_eq!(
        read("src/billing/mod.rs").unwrap(),
        "pub mod procedures;\n",
        "the existing directory had no declaration yet"
    );
    app.command("make:query revenue billing").await.assert_successful();
    assert!(read("src/billing/queries/revenue.rs").is_some());
}

/// Without a terminal, a prompt without a default fails cleanly (`PromptError::NonInteractive`).
#[laravel::test(app = with_domains)]
async fn a_prompt_without_an_answer_fails(app: Application) {
    app.command("make:procedure Checkout --no-interaction")
        .await
        .assert_failed()
        .assert_error_output_contains("interactive");
    assert!(read("src/procedures").is_none());
}

/// `use_suffix` adds the type's suffix once (Brain's `getNameInput`).
#[laravel::test(app = with_suffix)]
async fn the_suffix_is_added_once(app: Application) {
    app.command("make:procedure Checkout").await.assert_successful();
    app.command("make:procedure PaymentProcedure").await.assert_successful();
    app.command("make:action charge").await.assert_successful();
    app.command("make:query Totals").await.assert_successful();
    assert!(
        read("src/procedures/checkout_procedure.rs")
            .unwrap()
            .contains("pub struct CheckoutProcedure;")
    );
    assert!(read("src/procedures/payment_procedure.rs").is_some());
    assert!(
        read("src/actions/charge_action.rs")
            .unwrap()
            .contains("pub async fn charge_action(")
    );
    assert!(read("src/queries/totals_query.rs").is_some());
}

#[laravel::test(app = app)]
async fn invalid_names_are_refused(app: Application) {
    for command in [
        "make:action type",
        "make:procedure 1st",
        "make:query 'a b!'",
        "make:query users --model 9",
    ] {
        app.command(command)
            .await
            .assert_exit_code(1)
            .assert_error_output_contains("isn't a valid Rust name");
    }
}

#[laravel::test(app = without_a_crate_root)]
async fn a_crate_root_is_required(app: Application) {
    app.command("make:action notify")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("neither src/lib.rs nor src/main.rs");
}

// ------------------------------------------------------------------ cerebra:show

/// ShowBrainCommandTest "executes the command successfully without domains": every item, with
/// its markers.
#[laravel::test(app = app)]
async fn show_lists_every_item(app: Application) {
    let result = app.command("cerebra:show").await;
    result.assert_successful();
    let output = result.output();
    for expected in [
        "PROC  Checkout ",
        "PROC  Receipt ",
        "ACTN  charge_card ",
        "ACTN  notify ",
        "QERY  find_customers ",
    ] {
        assert!(output.contains(expected), "{expected}: {output}");
    }
    let checkout = output.lines().find(|line| line.contains("Checkout")).unwrap();
    assert!(checkout.ends_with(" durable"), "{checkout}");
    let batch = output.lines().find(|line| line.contains("PROC  Batch")).unwrap();
    assert!(batch.ends_with(" queued"), "{batch}");
    let notify = output.lines().find(|line| line.contains("ACTN  notify")).unwrap();
    assert!(notify.ends_with(" queued"), "{notify}");
    let charge = output.lines().find(|line| line.contains("ACTN  charge_card")).unwrap();
    assert!(charge.ends_with(" run_if"), "{charge}");
    assert!(!output.contains("BILLING"), "no domains: {output}");
    assert!(!output.contains("1. "), "steps need -v: {output}");
    assert!(
        output.contains("\nREFUNDS\n  └── ACTN  partial_refund"),
        "grouped: {output}"
    );
}

/// PrinterTest "-v": each procedure's steps, nested procedures expanded.
#[laravel::test(app = app)]
async fn show_lists_steps_with_v(app: Application) {
    let result = app.command("cerebra:show -v --procedures").await;
    let output = result.output();
    assert!(output.contains("1. A charge_card"), "{output}");
    assert!(output.contains("2. A notify"), "{output}");
    assert!(output.contains("3. P Receipt"), "{output}");
    let nested = output.lines().filter(|line| line.contains("1. A notify")).count();
    assert_eq!(
        nested, 3,
        "under Checkout's Receipt, Batch and Receipt itself: {output}"
    );
    assert!(!output.contains("ACTN") && !output.contains("QERY"), "{output}");
}

/// PrinterTest "-vv" and "[sensitive]": the payload's fields.
#[laravel::test(app = app)]
async fn show_lists_fields_with_vv(app: Application) {
    let result = app.command("cerebra:show -vv --actions").await;
    let output = result.output();
    assert!(output.contains("→ card: SensitiveString [sensitive]"), "{output}");
    assert!(output.contains("→ total: u32"), "{output}");
    let output = app.command("cerebra:show -vv -Q").await.output().to_owned();
    assert!(output.contains("→ name: &str"), "{output}");
}

/// PrinterTest "filtering": by kind, by name (a procedure stays when a step matches), by domain.
#[allow(
    clippy::cognitive_complexity,
    reason = "one assertion per case: each `assert!` expands to a branch"
)]
#[laravel::test(app = with_domains)]
async fn show_filters(app: Application) {
    let all = app.command("cerebra:show").await.output().to_owned();
    assert!(all.contains("  BILLING"), "{all}");
    assert!(all.contains("  CRM"), "{all}");
    assert!(all.contains("├── PROC  Checkout"), "{all}");
    assert!(all.contains("└── QERY  find_customers"), "{all}");
    assert!(
        all.contains("├── QERY  revenue"),
        "a group follows, so the tree stays open: {all}"
    );
    assert!(all.contains("  (NO DOMAIN)\n  └── ACTN  audit"), "{all}");

    let queries = app.command("cerebra:show -Q").await.output().to_owned();
    assert!(
        queries.contains("QERY  find_customers") && !queries.contains("PROC"),
        "{queries}"
    );

    let filtered = app
        .command("cerebra:show --procedures --filter=charge")
        .await
        .output()
        .to_owned();
    assert!(filtered.contains("PROC  Checkout"), "a step matches: {filtered}");
    assert!(filtered.contains("1. A charge_card"), "{filtered}");
    assert!(!filtered.contains("notify"), "only the matching steps: {filtered}");
    assert!(!filtered.contains("Receipt"), "{filtered}");

    let domain = app.command("cerebra:show --domain=crm").await.output().to_owned();
    assert!(domain.contains("CRM") && !domain.contains("BILLING"), "{domain}");

    let billing = app.command("cerebra:show --domain=bill").await.output().to_owned();
    assert!(
        billing.contains("  ├── ACTN  notify") && billing.contains("\n\n  REFUNDS\n  └── ACTN  partial_refund"),
        "the group follows the domain's other items: {billing}"
    );

    let nothing = app.command("cerebra:show --filter=nothing-matches").await;
    nothing.assert_successful();
    assert_eq!(nothing.output().trim(), "");
}

// ------------------------------------------------------------------ cerebra:show --json

/// `cerebra:show --json` prints the whole registry in its versioned schema (ADR 0012 D10),
/// checked against `tests/golden/show.json`. After a deliberate change, regenerate it with
/// `CEREBRA_BLESS=1 cargo test -p cerebra --test console show_json` and review the diff.
#[laravel::test(app = app)]
async fn show_json_prints_the_registry(app: Application) {
    let result = app.command("cerebra:show --json --procedures --filter nothing").await;
    result.assert_successful();
    let printed: serde_json::Value = serde_json::from_str(result.output()).expect("JSON");
    assert_eq!(printed["schema"], "cerebra.registry/1");
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/show.json");
    let text = format!("{printed:#}\n");
    if std::env::var_os("CEREBRA_BLESS").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::write(&golden, &text).unwrap();
    }
    assert_eq!(
        text,
        std::fs::read_to_string(&golden).expect("the golden file"),
        "regenerate with CEREBRA_BLESS=1"
    );
}

// ------------------------------------------------------------------ cerebra:install

/// `cerebra:install` writes the skill and a section of `AGENTS.md`, keeping what was there;
/// a second run changes nothing.
#[laravel::test(app = app)]
async fn install_writes_the_skill_once(app: Application) {
    write("AGENTS.md", "# Shop\n\nOur rules.\n");
    let first = app.command("cerebra:install").await;
    first.assert_successful();
    let said = format!("{}{}", first.output(), first.error_output());
    assert!(said.contains("Created .agents/skills/cerebra/SKILL.md"), "{said}");
    assert!(said.contains("Updated AGENTS.md"), "{said}");
    let skill = read(".agents/skills/cerebra/SKILL.md").unwrap();
    assert!(skill.starts_with("---\nname: cerebra"), "{skill}");
    assert!(read(".agents/skills/cerebra/references/macros.md").is_some());
    let agents = read("AGENTS.md").unwrap();
    assert!(
        agents.starts_with("# Shop\n\nOur rules.\n\n<!-- cerebra:start -->"),
        "{agents}"
    );
    let second = app.command("cerebra:install").await;
    second.assert_successful();
    let said = format!("{}{}", second.output(), second.error_output());
    assert!(said.contains("AGENTS.md is up to date"), "{said}");
    assert_eq!(read("AGENTS.md").unwrap(), agents);
}

/// A file in the way is reported, not a panic.
#[laravel::test(app = app)]
async fn install_reports_what_it_couldn_t_write(app: Application) {
    write(".agents/skills", "a file where the directory goes");
    app.command("cerebra:install")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Cerebra's skill wasn't installed");
}

// ------------------------------------------------------------------ cerebra:run in every layout

/// `cerebra:run` finds a target in a domain's subdirectory group by its kind and module path,
/// whatever the layout settings say: they change where generators write, not what is registered
/// (ADR 0013 D3).
async fn runs_a_grouped_domain_action(app: &Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice(
            "What do you want to run?",
            "action:console::billing::actions::refunds::partial_refund".to_owned(),
        )
        .expects_question("email", "john@example.com")
        .expects_password("card", "4111111111111111")
        .expects_question("total", "42")
        .expects_confirmation("Execute?", true)
        .await;
    result.assert_successful();
    assert!(!format!("{}{}", result.output(), result.error_output()).contains("4111111111111111"));
}

#[laravel::test(app = with_domains)]
async fn run_finds_targets_with_domains(app: Application) {
    runs_a_grouped_domain_action(&app).await;
}

#[laravel::test(app = rooted)]
async fn run_finds_targets_under_a_root(app: Application) {
    runs_a_grouped_domain_action(&app).await;
}

#[laravel::test(app = with_suffix)]
async fn run_finds_targets_with_suffixes(app: Application) {
    runs_a_grouped_domain_action(&app).await;
}

// ------------------------------------------------------------------ cerebra:show in every layout

fn show_app(envs: &'static [(&'static str, &'static str)]) -> Application {
    console_app(a_crate(), envs)
}

fn domains_rooted() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "logic")])
}

fn domains_renamed_root() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "cerebra")])
}

fn domains_nested_root() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "app/logic")])
}

fn domains_suffixed() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_USE_SUFFIX", "true")])
}

fn domains_kind_root() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "actions")])
}

fn domains_root_is_the_domain() -> Application {
    show_app(&[("CEREBRA_USE_DOMAINS", "true"), ("CEREBRA_ROOT", "billing")])
}

/// The fixtures' domains (`console::billing::…`, `console::crm::…`) are found, grouped and
/// filtered the same whatever the root and suffix settings, as long as the root isn't a module of
/// the path: `--domain` keeps one domain, with its `refunds` group (ADR 0013 D3).
async fn domains_are_grouped_and_filtered(app: &Application) {
    let all = app.command("cerebra:show").await.output().to_owned();
    assert!(all.contains("  BILLING") && all.contains("  CRM"), "{all}");
    assert!(all.contains("\n\n  REFUNDS\n  └── ACTN  partial_refund"), "{all}");
    let billing = app.command("cerebra:show --domain=billing").await.output().to_owned();
    assert!(
        billing.contains("PROC  Checkout") && !billing.contains("CRM"),
        "{billing}"
    );
    let crm = app.command("cerebra:show --domain=crm").await.output().to_owned();
    assert!(
        crm.contains("QERY  find_customers") && !crm.contains("Checkout"),
        "{crm}"
    );
    // PrinterTest "should filter by domain name case-insensitively".
    let upper = app.command("cerebra:show --domain=CRM").await.output().to_owned();
    assert_eq!(upper, crm);
    let json: serde_json::Value = serde_json::from_str(app.command("cerebra:show --json").await.output()).unwrap();
    let refund = json["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["name"] == "partial_refund")
        .unwrap();
    assert_eq!(refund["domain"], "billing");
    assert_eq!(refund["group"], "refunds");
    assert_eq!(refund["module"], "console::billing::actions::refunds");
}

#[laravel::test(app = domains_rooted)]
async fn show_with_domains_under_a_root(app: Application) {
    domains_are_grouped_and_filtered(&app).await;
}

#[laravel::test(app = domains_renamed_root)]
async fn show_with_domains_under_a_renamed_root(app: Application) {
    domains_are_grouped_and_filtered(&app).await;
}

#[laravel::test(app = domains_nested_root)]
async fn show_with_domains_under_a_nested_root(app: Application) {
    domains_are_grouped_and_filtered(&app).await;
}

#[laravel::test(app = domains_suffixed)]
async fn show_with_domains_and_suffixes(app: Application) {
    domains_are_grouped_and_filtered(&app).await;
}

/// `CEREBRA_ROOT` named like a kind directory: the kind directory is the last module of that
/// name, so the domain before it is still found.
#[laravel::test(app = domains_kind_root)]
async fn show_with_a_root_named_like_a_kind(app: Application) {
    domains_are_grouped_and_filtered(&app).await;
}

/// A root that is the module before the kind directory: that module is the root, not a domain,
/// so its items have none.
#[laravel::test(app = domains_root_is_the_domain)]
async fn show_when_the_root_is_the_module_before_the_kind(app: Application) {
    let all = app.command("cerebra:show").await.output().to_owned();
    assert!(!all.contains("  BILLING"), "{all}");
    assert!(all.contains("PROC  Checkout") && all.contains("  CRM"), "{all}");
    let billing = app.command("cerebra:show --domain=billing").await;
    billing.assert_successful();
    assert!(!billing.output().contains("Checkout"), "{}", billing.output());
}
