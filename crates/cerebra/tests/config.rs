//! `CerebraConfig` and `CerebraServiceProvider` (ADR 0006), ported from PHP Brain's
//! `config/brain.php` and the parts of `BrainServiceProviderTest.php` that apply before the
//! console commands (Phase 6).

mod common;

use cerebra::{CerebraConfig, CerebraServiceProvider};
use laravel::testing::prelude::*;

fn settings() -> CerebraConfig {
    laravel::config().section::<CerebraConfig>().clone()
}

/// Brain's defaults, without the deprecated `process` and `task` suffixes, and with no root:
/// Laravel Rust's flat layout (ADR 0006 D1).
#[laravel::test(app = common::create)]
fn the_defaults_mirror_brain_s_config() {
    assert_eq!(
        settings(),
        CerebraConfig {
            root: None,
            use_domains: false,
            use_suffix: false,
            procedure_suffix: "Procedure".into(),
            action_suffix: "Action".into(),
            query_suffix: "Query".into(),
            log: false,
        }
    );
    assert_eq!(settings().root_dir(), None, "Laravel Rust's flat layout: src/actions/");
}

fn with_env() -> Application {
    common::configure()
        .with_envs([
            ("CEREBRA_ROOT", "domain"),
            ("CEREBRA_USE_DOMAINS", "true"),
            ("CEREBRA_USE_SUFFIX", "1"),
            ("CEREBRA_PROCEDURE_SUFFIX", "Flow"),
            ("CEREBRA_ACTION_SUFFIX", "Step"),
            ("CEREBRA_QUERY_SUFFIX", "Finder"),
            ("CEREBRA_LOG_ENABLED", "true"),
        ])
        .create()
}

#[laravel::test(app = with_env)]
fn every_setting_reads_its_cerebra_variable() {
    assert_eq!(
        settings(),
        CerebraConfig {
            root: Some("domain".into()),
            use_domains: true,
            use_suffix: true,
            procedure_suffix: "Flow".into(),
            action_suffix: "Step".into(),
            query_suffix: "Finder".into(),
            log: true,
        }
    );
}

fn flat() -> Application {
    common::configure().with_env("CEREBRA_ROOT", ".").create()
}

/// `.` is the flat layout, as is leaving the variable unset; an empty variable counts as unset.
#[laravel::test(app = flat)]
fn a_dot_root_is_the_flat_layout() {
    assert_eq!(settings().root.as_deref(), Some("."));
    assert_eq!(settings().root_dir(), None);
}

fn empty_root() -> Application {
    common::configure().with_env("CEREBRA_ROOT", "").create()
}

#[laravel::test(app = empty_root)]
fn an_empty_root_variable_keeps_the_default() {
    assert_eq!(settings().root, None);
    assert_eq!(settings().root_dir(), None);
}

fn overridden() -> Application {
    common::configure()
        .with_env("CEREBRA_USE_SUFFIX", "true")
        .with_config(|config, _| {
            let cerebra = config.section_mut::<CerebraConfig>();
            cerebra.root = Some("logic".into());
            cerebra.log = true;
        })
        .create()
}

/// The application's `with_config` runs after the provider's `config`, so `section_mut`
/// changes single settings and keeps the others, from the environment or the defaults.
#[laravel::test(app = overridden)]
fn an_application_overrides_settings_with_section_mut() {
    let settings = settings();
    assert!(settings.log);
    assert_eq!(settings.root_dir(), Some("logic"), "a root, set in code");
    assert!(settings.use_suffix, "from the environment");
    assert_eq!(settings.procedure_suffix, "Procedure", "a default");
}

fn without_provider() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create()
}

/// The section comes from the provider's `config.discover`: without the provider, there is none.
#[laravel::test(app = without_provider)]
fn the_section_is_discovered_by_the_provider() {
    assert!(laravel::config().get::<CerebraConfig>().is_none());
}

fn with_provider() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .create()
}

#[laravel::test(app = with_provider)]
fn the_provider_registers_the_section() {
    assert!(laravel::config().get::<CerebraConfig>().is_some());
}

// ------------------------------------------------------------------ every spelling (ADR 0013 D4)

/// The settings an application built with `envs` reads, or why it doesn't start.
async fn read(envs: &[(&'static str, &'static str)]) -> Result<CerebraConfig, String> {
    let app = common::configure()
        .with_envs(envs.iter().copied())
        .try_create()
        .map_err(|error| error.to_string())?;
    Ok(app.scope(async || settings()).await)
}

const SWITCHES: [&str; 3] = ["CEREBRA_USE_DOMAINS", "CEREBRA_USE_SUFFIX", "CEREBRA_LOG_ENABLED"];

fn switch(config: &CerebraConfig, variable: &str) -> bool {
    match variable {
        "CEREBRA_USE_DOMAINS" => config.use_domains,
        "CEREBRA_USE_SUFFIX" => config.use_suffix,
        _ => config.log,
    }
}

/// Every boolean spelling Laravel's `Env` reads, in any case, for each switch; a blank value
/// (empty, `null`, `empty`) is unset, so the default, `false`.
#[laravel::test]
async fn every_boolean_spelling_is_read() {
    let spellings: [(&'static str, bool); 16] = [
        ("true", true),
        ("TRUE", true),
        ("1", true),
        ("on", true),
        ("Yes", true),
        ("(true)", true),
        ("false", false),
        ("False", false),
        ("0", false),
        ("off", false),
        ("no", false),
        ("(false)", false),
        ("", false),
        ("null", false),
        ("empty", false),
        ("(empty)", false),
    ];
    for variable in SWITCHES {
        for (value, expected) in spellings {
            let config = read(&[(variable, value)]).await.expect("starts");
            assert_eq!(switch(&config, variable), expected, "{variable}={value:?}");
        }
    }
}

/// A value that isn't a boolean stops the application at startup, naming the variable and the
/// value.
#[laravel::test]
async fn an_invalid_boolean_fails_at_startup() {
    for variable in SWITCHES {
        for value in ["maybe", "2", "y", "enabled"] {
            let error = read(&[(variable, value)]).await.expect_err("invalid");
            assert!(error.contains("the environment is invalid"), "{error}");
            assert!(
                error.contains(&format!("`{variable}` is set to `{value}`, which is invalid")),
                "{error}"
            );
        }
    }
}

/// `CEREBRA_ROOT` unset, empty, blank words, `.` and `/` are the flat layout; `./logic` is
/// `logic`; any other text is a root, checked by the generators.
#[laravel::test]
async fn the_root_variable_in_every_form() {
    assert_eq!(read(&[]).await.unwrap().root_dir(), None, "unset");
    for flat in ["", "null", ".", "/", "./", "/./"] {
        let config = read(&[("CEREBRA_ROOT", flat)]).await.unwrap();
        assert_eq!(config.root_dir(), None, "{flat:?}");
    }
    for (value, root) in [("logic", "logic"), ("./logic", "logic"), ("/app/logic/", "app/logic")] {
        let config = read(&[("CEREBRA_ROOT", value)]).await.unwrap();
        assert_eq!(config.root_dir(), Some(root), "{value:?}");
    }
}

fn overriding_every_setting() -> Application {
    common::configure()
        .with_envs([
            ("CEREBRA_ROOT", "from_env"),
            ("CEREBRA_USE_DOMAINS", "false"),
            ("CEREBRA_USE_SUFFIX", "false"),
            ("CEREBRA_PROCEDURE_SUFFIX", "EnvFlow"),
            ("CEREBRA_ACTION_SUFFIX", "EnvStep"),
            ("CEREBRA_QUERY_SUFFIX", "EnvFinder"),
            ("CEREBRA_LOG_ENABLED", "false"),
        ])
        .with_config(|config, _| {
            *config.section_mut::<CerebraConfig>() = CerebraConfig {
                root: Some("from_code".into()),
                use_domains: true,
                use_suffix: true,
                procedure_suffix: "CodeFlow".into(),
                action_suffix: "CodeStep".into(),
                query_suffix: "CodeFinder".into(),
                log: true,
            };
        })
        .create()
}

/// `section_mut` beats the environment for every field.
#[laravel::test(app = overriding_every_setting)]
fn section_mut_beats_the_environment_for_every_field() {
    assert_eq!(
        settings(),
        CerebraConfig {
            root: Some("from_code".into()),
            use_domains: true,
            use_suffix: true,
            procedure_suffix: "CodeFlow".into(),
            action_suffix: "CodeStep".into(),
            query_suffix: "CodeFinder".into(),
            log: true,
        }
    );
}

fn generating_with_code_settings() -> Application {
    let directory = common::directory::TempDirectory::new("config");
    directory.write("Cargo.toml", "[package]\nname = \"shop-app\"\n");
    directory.write("src/lib.rs", "");
    let base = directory.path().to_path_buf();
    Application::configure()
        .for_testing(base)
        .with_envs([("CEREBRA_ROOT", "from_env"), ("CEREBRA_USE_SUFFIX", "false")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_config(|config, _| {
            let cerebra = config.section_mut::<CerebraConfig>();
            cerebra.root = Some("from_code".into());
            cerebra.use_suffix = true;
            cerebra.action_suffix = "Task".into();
        })
        .with_services(move |app| {
            app.instance(directory);
        })
        .create()
}

/// The generators read the settings as the application leaves them: code beats the environment.
#[laravel::test(app = generating_with_code_settings)]
async fn generators_use_the_overridden_settings(app: Application) {
    app.command("make:action charge").await.assert_successful();
    let base = laravel::config().app.base_path.clone();
    assert!(base.join("src/from_code/actions/charge_task.rs").is_file());
    assert!(!base.join("src/from_env").exists());
}
