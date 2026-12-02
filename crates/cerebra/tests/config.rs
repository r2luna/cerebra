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
