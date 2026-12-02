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
    /// The directory under `src/` that `make:workflow`, `make:action` and `make:query` write to,
    /// Brain's `root`: `cerebra` gives `src/cerebra/`.
    ///
    /// `.` (or an empty value set in code) is the flat layout, directly under `src/`. Laravel
    /// Rust reads an empty variable as unset, so `CEREBRA_ROOT=` keeps the default; see
    /// [`root_dir`](Self::root_dir).
    #[env("CEREBRA_ROOT", default = "cerebra")]
    pub root: String,

    /// Group generated files by domain: `src/cerebra/<domain>/workflows/…`.
    #[env("CEREBRA_USE_DOMAINS", default = false)]
    pub use_domains: bool,

    /// Add the type's suffix to generated names, such as `RegisterUserWorkflow`.
    #[env("CEREBRA_USE_SUFFIX", default = false)]
    pub use_suffix: bool,

    /// The suffix of generated workflows, with `use_suffix`.
    #[env("CEREBRA_WORKFLOW_SUFFIX", default = "Workflow")]
    pub workflow_suffix: String,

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
    /// The root directory under `src/`, or `None` for the flat layout (`root` is `.` or empty).
    #[must_use]
    pub fn root_dir(&self) -> Option<&str> {
        let root = self.root.trim_matches('/');
        if root.is_empty() || root == "." {
            None
        } else {
            Some(root)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_root(root: &str) -> CerebraConfig {
        CerebraConfig {
            root: root.to_owned(),
            use_domains: false,
            use_suffix: false,
            workflow_suffix: String::new(),
            action_suffix: String::new(),
            query_suffix: String::new(),
            log: false,
        }
    }

    #[test]
    fn the_root_directory_or_the_flat_layout() {
        assert_eq!(with_root("cerebra").root_dir(), Some("cerebra"));
        assert_eq!(with_root("/domain/").root_dir(), Some("domain"));
        for flat in ["", ".", "/"] {
            assert_eq!(with_root(flat).root_dir(), None, "{flat:?}");
        }
    }
}
