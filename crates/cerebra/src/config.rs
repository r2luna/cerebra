//! Cerebra's settings: PHP Brain's `config/brain.php`, without its deprecated keys.

use laravel::config::Section;

/// Cerebra's settings, read from `CEREBRA_*` environment variables (ADR 0006 D1).
///
/// An application changes them in `src/app.rs` after the provider has read them:
///
/// ```no_run
/// # let builder = laravel::Application::configure();
/// builder.with_config(|config, _| {
///     config.section_mut::<cerebra::CerebraConfig>().log = true;
/// });
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Section)]
pub struct CerebraConfig {
    /// A directory under `src/` for `make:procedure`, `make:action` and `make:query`, Brain's
    /// `root`. Unset (the default), they write the flat layout, Laravel Rust's own:
    /// `src/procedures/`, `src/actions/`, `src/queries/` (ADR 0006 D1, ADR 0007 D2).
    ///
    /// `CEREBRA_ROOT=logic` gives `src/logic/actions/`, and so on. A root named like a crate the
    /// generated code imports (`cerebra`, `laravel`, `serde`) would shadow that crate in
    /// `src/lib.rs`, so the generators use `<name>_app` instead, and say so. `.` is the flat
    /// layout too; see [`root_dir`](Self::root_dir).
    #[env("CEREBRA_ROOT")]
    pub root: Option<String>,

    /// Group generated files by domain: `src/[<root>/]<domain>/procedures/…`.
    #[env("CEREBRA_USE_DOMAINS", default = false)]
    pub use_domains: bool,

    /// Add the type's suffix to generated names, such as `RegisterUserProcedure`.
    #[env("CEREBRA_USE_SUFFIX", default = false)]
    pub use_suffix: bool,

    /// The suffix of generated procedures, with `use_suffix`.
    #[env("CEREBRA_PROCEDURE_SUFFIX", default = "Procedure")]
    pub procedure_suffix: String,

    /// The suffix of generated actions, with `use_suffix`.
    #[env("CEREBRA_ACTION_SUFFIX", default = "Action")]
    pub action_suffix: String,

    /// The suffix of generated queries, with `use_suffix`.
    #[env("CEREBRA_QUERY_SUFFIX", default = "Query")]
    pub query_suffix: String,

    /// Log every lifecycle event through `tracing` (target `cerebra`), Brain's `log`.
    #[env("CEREBRA_LOG_ENABLED", default = false)]
    pub log: bool,
}

impl CerebraConfig {
    /// The root directory under `src/`, or `None` for the flat layout (`root` is unset, `.` or
    /// empty). Leading `./` and trailing `/.` mean nothing: `./logic` and `logic/.` are `logic`
    /// (ADR 0013 D4).
    #[must_use]
    pub fn root_dir(&self) -> Option<&str> {
        let mut root = self.root.as_deref()?.trim_matches('/');
        while let Some(rest) = root.strip_prefix("./").or_else(|| root.strip_suffix("/.")) {
            root = rest.trim_matches('/');
        }
        (!root.is_empty() && root != ".").then_some(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_root(root: Option<&str>) -> CerebraConfig {
        CerebraConfig {
            root: root.map(ToOwned::to_owned),
            use_domains: false,
            use_suffix: false,
            procedure_suffix: String::new(),
            action_suffix: String::new(),
            query_suffix: String::new(),
            log: false,
        }
    }

    #[test]
    fn the_root_directory_or_the_flat_layout() {
        assert_eq!(with_root(Some("logic")).root_dir(), Some("logic"));
        assert_eq!(with_root(Some("/domain/")).root_dir(), Some("domain"));
        assert_eq!(with_root(Some("./logic")).root_dir(), Some("logic"));
        assert_eq!(with_root(Some("logic/.")).root_dir(), Some("logic"));
        assert_eq!(with_root(Some(".//app/logic/./")).root_dir(), Some("app/logic"));
        for flat in [
            None,
            Some(""),
            Some("."),
            Some("/"),
            Some("./"),
            Some("/./."),
            Some("././"),
        ] {
            assert_eq!(with_root(flat).root_dir(), None, "{flat:?}");
        }
    }
}
