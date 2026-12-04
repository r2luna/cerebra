//! Every generator configuration (ADR 0013 D1): `CEREBRA_ROOT` unset, a plain root and the
//! `cerebra` root that is renamed, × domains off and on, × suffixes off and on: twelve
//! combinations, plus custom suffixes and a nested root. Each one generates procedures, actions
//! and queries, with and without `--test`, into two domains when domains are on, all into one
//! crate, with names that differ per combination.
//!
//! `the_matrix_writes_every_layout` checks, without compiling, the exact files, every `mod`
//! declaration and the generated names. `the_matrix_compiles` (`--ignored`, CI job `matrix`)
//! builds the same crate with Cargo, offline: `cargo check --all-targets`, `cargo test --no-run`
//! for every generated test, and `cerebra:show --json` in each layout.

#![allow(
    clippy::must_use_candidate,
    clippy::missing_panics_doc,
    clippy::doc_markdown,
    clippy::format_push_string,
    clippy::format_collect,
    reason = "test support code: helpers that panic on a broken fixture, and naming styles in prose"
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cerebra::CerebraServiceProvider;
use common::directory::TempDirectory;
use laravel::testing::prelude::*;

/// One configuration.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: &'static str,
    pub root: Option<&'static str>,
    pub domains: bool,
    pub suffix: bool,
    /// Custom suffixes for procedures, actions and queries.
    pub suffixes: Option<[&'static str; 3]>,
}

impl Row {
    fn envs(&self) -> Vec<(&'static str, String)> {
        let mut envs = vec![
            ("CEREBRA_USE_DOMAINS", self.domains.to_string()),
            ("CEREBRA_USE_SUFFIX", self.suffix.to_string()),
        ];
        if let Some(root) = self.root {
            envs.push(("CEREBRA_ROOT", root.to_owned()));
        }
        if let Some([procedure, action, query]) = self.suffixes {
            envs.extend([
                ("CEREBRA_PROCEDURE_SUFFIX", procedure.to_owned()),
                ("CEREBRA_ACTION_SUFFIX", action.to_owned()),
                ("CEREBRA_QUERY_SUFFIX", query.to_owned()),
            ]);
        }
        envs
    }

    /// The suffixes, as `snake_case`, with suffixes on.
    fn suffix_of(&self, kind: Kind) -> Option<String> {
        let [procedure, action, query] = self.suffixes.unwrap_or(["Procedure", "Action", "Query"]);
        let suffix = match kind {
            Kind::Procedure => procedure,
            Kind::Action => action,
            Kind::Query => query,
        };
        self.suffix.then(|| snake(suffix))
    }

    /// The domains generated into.
    fn domain_list(&self) -> Vec<Option<&'static str>> {
        if self.domains {
            vec![Some("billing"), Some("shipping")]
        } else {
            vec![None]
        }
    }

    /// The module segments of `kind` under `src/` in `domain`, as the generators name them.
    pub fn segments(&self, domain: Option<&str>, kind: Kind) -> Vec<String> {
        let mut segments: Vec<String> = self
            .root
            .map(|root| root.split('/').map(ToOwned::to_owned).collect())
            .unwrap_or_default();
        // A first segment named like a crate the generated code imports is renamed (ADR 0007 D2).
        if let Some(first) = segments.first_mut()
            && ["cerebra", "laravel", "serde"].contains(&first.as_str())
        {
            first.push_str("_app");
        }
        segments.extend(domain.map(ToOwned::to_owned));
        segments.push(kind.directory().to_owned());
        segments
    }
}

/// The twelve combinations, and the extra rows.
#[must_use]
pub fn rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, root) in [None, Some("logic"), Some("cerebra")].into_iter().enumerate() {
        for domains in [false, true] {
            for suffix in [false, true] {
                let id = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11"]
                    [index * 4 + usize::from(domains) * 2 + usize::from(suffix)];
                rows.push(Row {
                    id,
                    root,
                    domains,
                    suffix,
                    suffixes: None,
                });
            }
        }
    }
    rows.push(Row {
        id: "rc",
        root: None,
        domains: true,
        suffix: true,
        suffixes: Some(["Flow", "Task", "Finder"]),
    });
    rows.push(Row {
        id: "rn",
        root: Some("app/logic"),
        domains: true,
        suffix: true,
        suffixes: None,
    });
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Procedure,
    Action,
    Query,
}

impl Kind {
    const fn directory(self) -> &'static str {
        match self {
            Self::Procedure => "procedures",
            Self::Action => "actions",
            Self::Query => "queries",
        }
    }

    const fn command(self) -> &'static str {
        match self {
            Self::Procedure => "make:procedure",
            Self::Action => "make:action",
            Self::Query => "make:query",
        }
    }
}

/// One generation and what it must write.
#[derive(Debug, Clone)]
pub struct Generation {
    pub row: Row,
    pub kind: Kind,
    pub domain: Option<&'static str>,
    /// The name as typed.
    pub input: String,
    /// The file and module name.
    pub file: String,
    pub test: bool,
    pub model: bool,
}

impl Generation {
    pub fn path(&self) -> PathBuf {
        let mut path = PathBuf::from("src");
        path.extend(self.row.segments(self.domain, self.kind));
        path.join(format!("{}.rs", self.file))
    }

    /// The module path from the crate root.
    pub fn module(&self) -> String {
        let mut segments = self.row.segments(self.domain, self.kind);
        segments.push(self.file.clone());
        segments.join("::")
    }

    /// The struct or function.
    pub fn item(&self) -> String {
        match self.kind {
            Kind::Procedure => pascal(&self.file),
            Kind::Action | Kind::Query => self.file.clone(),
        }
    }

    fn command(&self) -> String {
        let mut command = format!("{} '{}'", self.kind.command(), self.input);
        if let Some(domain) = self.domain {
            command.push_str(&format!(" {domain}"));
        }
        if self.model {
            command.push_str(" --model User");
        }
        if self.test {
            command.push_str(" --test");
        }
        command
    }
}

/// `snake_case`, written independently of the generators.
fn snake(text: &str) -> String {
    let mut out = String::new();
    let mut previous = ' ';
    for character in text.chars() {
        if character == '-' || character == ' ' || character == '_' {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
        } else if character.is_ascii_uppercase() {
            if (previous.is_ascii_lowercase() || previous.is_ascii_digit()) && !out.ends_with('_') {
                out.push('_');
            }
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
        previous = character;
    }
    out
}

fn pascal(snake: &str) -> String {
    snake
        .split('_')
        .map(|word| {
            let mut characters = word.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// The suffix applied once: added unless the name already ends with it.
fn suffixed(base: &str, suffix: Option<&str>) -> String {
    match suffix {
        Some(suffix) if base != suffix && !base.ends_with(&format!("_{suffix}")) => format!("{base}_{suffix}"),
        _ => base.to_owned(),
    }
}

/// Every generation of the matrix, in order: per row and domain, two of each kind, in every
/// name style (PascalCase, spaced, `snake_case`, kebab-case, camelCase), one of each with
/// `--test`, and in suffixed rows one name that ends with its suffix already.
#[must_use]
pub fn generations() -> Vec<Generation> {
    let mut all = Vec::new();
    for row in rows() {
        for domain in row.domain_list() {
            let tag = format!("{}{}", row.id, domain.map_or("", |domain| &domain[..1]));
            let tag_pascal = pascal(&tag);
            let ends_with_suffix = |kind: Kind, base: &str| {
                row.suffix_of(kind)
                    .map_or_else(|| base.to_owned(), |suffix| format!("{base}{}", pascal(&suffix)))
            };
            let inputs = [
                (Kind::Procedure, format!("PlaceOrder{tag_pascal}"), true, false),
                (
                    Kind::Procedure,
                    ends_with_suffix(Kind::Procedure, &format!("Audit Trail {tag}")),
                    false,
                    false,
                ),
                (Kind::Action, format!("charge_card_{tag}"), true, false),
                (
                    Kind::Action,
                    ends_with_suffix(Kind::Action, &format!("send-receipt-{tag}")),
                    false,
                    false,
                ),
                (Kind::Query, format!("findUsers{tag_pascal}"), true, true),
                (
                    Kind::Query,
                    ends_with_suffix(Kind::Query, &format!("count orders {tag}")),
                    false,
                    false,
                ),
            ];
            for (kind, input, test, model) in inputs {
                let file = suffixed(&snake(&input), row.suffix_of(kind).as_deref());
                all.push(Generation {
                    row: row.clone(),
                    kind,
                    domain,
                    input,
                    file,
                    test,
                    model,
                });
            }
        }
    }
    all
}

/// The crate's own `src/lib.rs` before any generation: the model a query reads, and the test
/// application the generated tests name.
pub const LIB: &str = "//! The matrix crate (tests/matrix.rs).

pub mod models {
    //! The model `make:query --model User` reads.

    #[laravel::model::model]
    pub struct User {
        pub id: i64,
        pub email: String,
    }
}

pub mod testing {
    //! The application the generated tests run.

    #[must_use]
    pub fn configure() -> laravel::foundation::ApplicationBuilder {
        laravel::Application::configure().with_providers(|providers| {
            providers.add(cerebra::CerebraServiceProvider);
        })
    }

    #[must_use]
    pub fn create() -> laravel::Application {
        configure()
            .for_testing(env!(\"CARGO_MANIFEST_DIR\"))
            .with_envs([(\"DB_CONNECTION\", \"sqlite\"), (\"DATABASE_URL\", \"sqlite::memory:\")])
            .create()
    }
}
";

fn generator(base: &Path, envs: &[(&'static str, String)]) -> Application {
    Application::configure()
        .for_testing(base)
        .with_envs(envs.iter().map(|(key, value)| (*key, value.clone())))
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .create()
}

/// Generate the whole matrix into `base`, a crate with `Cargo.toml` and [`LIB`], running each
/// generation in its row's configuration.
pub async fn generate(base: &Path) -> Vec<Generation> {
    let generations = generations();
    for generation in &generations {
        let app = generator(base, &generation.row.envs());
        let result = app.command(&generation.command()).await;
        assert_eq!(
            result.exit_code(),
            0,
            "{}: {}{}",
            generation.command(),
            result.output(),
            result.error_output()
        );
    }
    generations
}

/// Every file under `root`, relative.
fn files(root: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.strip_prefix(root).expect("under the root").to_path_buf());
            }
        }
    }
    found
}

/// The modules each module file declares with `pub mod name;`.
fn declarations(contents: &str) -> BTreeSet<String> {
    contents
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("pub mod ")?
                .strip_suffix(';')
                .map(ToOwned::to_owned)
        })
        .collect()
}

/// The module file of the module whose children live in `directory`: `src/lib.rs` for `src`,
/// else `<directory>/mod.rs`, which the generators create for a new module.
fn module_file(directory: &Path) -> PathBuf {
    if directory == Path::new("src") {
        PathBuf::from("src/lib.rs")
    } else {
        directory.join("mod.rs")
    }
}

/// What the matrix must leave: every file, and each module file's declarations.
fn expected(generations: &[Generation]) -> (BTreeSet<PathBuf>, BTreeMap<PathBuf, BTreeSet<String>>) {
    let mut paths: BTreeSet<PathBuf> = ["Cargo.toml", "src/lib.rs"].iter().map(PathBuf::from).collect();
    let mut declared: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for generation in generations {
        let file = generation.path();
        paths.insert(file.clone());
        if generation.test {
            paths.insert(PathBuf::from(format!("tests/{}.rs", generation.file)));
        }
        let mut child = file.with_extension("");
        while let Some(parent) = child.parent().map(Path::to_path_buf) {
            let module = module_file(&parent);
            paths.insert(module.clone());
            let name = child.file_name().expect("a name").to_string_lossy().into_owned();
            declared.entry(module).or_default().insert(name);
            if parent == Path::new("src") {
                break;
            }
            child = parent;
        }
    }
    (paths, declared)
}

/// The fast half: every combination writes exactly the files it should, declares every module on
/// the way, and names its items as configured, the suffix applied once.
#[laravel::test]
async fn the_matrix_writes_every_layout() {
    let crate_dir = TempDirectory::new("matrix");
    crate_dir.write("Cargo.toml", "[package]\nname = \"matrix-app\"\nedition = \"2024\"\n");
    crate_dir.write("src/lib.rs", LIB);
    let generations = generate(crate_dir.path()).await;
    assert_eq!(generations.len(), 6 * (6 + 6 * 2 + 2 * 2), "every generation ran");

    let (paths, declared) = expected(&generations);
    let written = files(crate_dir.path());
    let missing: Vec<_> = paths.difference(&written).collect();
    let extra: Vec<_> = written.difference(&paths).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "missing {missing:#?}\nunexpected {extra:#?}"
    );

    for (module, names) in &declared {
        let contents = crate_dir.read(&module.to_string_lossy()).expect("a module file");
        assert_eq!(&declarations(&contents), names, "{}", module.display());
    }

    for generation in &generations {
        let contents = crate_dir.read(&generation.path().to_string_lossy()).expect("the item");
        let item = generation.item();
        let payload = format!("{}Payload", pascal(&generation.file));
        match generation.kind {
            Kind::Procedure => {
                assert!(contents.contains(&format!("pub struct {item};")), "{contents}");
                assert!(contents.contains(&format!("pub struct {payload} {{}}")), "{contents}");
                assert!(
                    contents.contains(&format!("impl Procedure for {item} {{")),
                    "{contents}"
                );
            }
            Kind::Action => {
                assert!(
                    contents.contains(&format!("pub async fn {item}(payload: &mut {payload})")),
                    "{contents}"
                );
            }
            Kind::Query => {
                assert!(contents.contains(&format!("pub async fn {item}()")), "{contents}");
                assert_eq!(
                    contents.contains("use crate::models::User;"),
                    generation.model,
                    "{contents}"
                );
            }
        }
        if let Some(suffix) = generation.row.suffix_of(generation.kind) {
            assert!(generation.file.ends_with(&suffix), "{generation:?}");
            assert!(
                !generation.file.ends_with(&format!("{suffix}_{suffix}")),
                "added twice: {generation:?}"
            );
        }
        if generation.test {
            let test = crate_dir
                .read(&format!("tests/{}.rs", generation.file))
                .expect("the test");
            let module = generation.module();
            let parent = module.rsplit_once("::").map_or("", |(parent, _)| parent);
            assert!(
                test.contains(&format!("use matrix_app::{parent}::{};", generation.file)),
                "{test}"
            );
            assert!(test.contains("app = ::matrix_app::testing::create"), "{test}");
        }
    }
}

// ------------------------------------------------------------------ compiling it

/// Where the compiled matrix lives: under the workspace's `target/`, kept between runs so Cargo
/// reuses what it built (`laravel-rust` takes minutes the first time).
fn matrix_home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/cerebra-matrix")
}

fn cargo(directory: &Path, arguments: &[&str], envs: &[(&'static str, String)]) -> std::process::Output {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    std::process::Command::new(cargo)
        .args(arguments)
        .current_dir(directory)
        .env("CARGO_TARGET_DIR", matrix_home().join("target"))
        .env_remove("RUSTFLAGS")
        .envs(envs.iter().map(|(key, value)| (*key, value.as_str())))
        .output()
        .expect("cargo runs")
}

fn succeeded(output: &std::process::Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The slow half: the generated crate builds, its generated tests compile, and `cerebra:show`
/// reports each layout's domains and modules. Run it with
/// `cargo test -p cerebra --test matrix -- --ignored` (CI job `matrix`).
#[laravel::test]
#[ignore = "builds a generated crate with Cargo, offline: run with `-- --ignored` (CI job `matrix`)"]
async fn the_matrix_compiles() {
    let crate_dir = matrix_home().join("crate");
    let _ = std::fs::remove_dir_all(&crate_dir);
    std::fs::create_dir_all(crate_dir.join("src")).expect("the crate");
    let cerebra = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR")).expect("the cerebra crate");
    let manifest = format!(
        "[package]\nname = \"matrix-app\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\nautotests = false\n\n\
         [workspace]\n\n[[test]]\nname = \"generated\"\npath = \"tests/generated.rs\"\n\n[dependencies]\n\
         cerebra = {{ path = {:?} }}\n\
         laravel-rust = {{ version = \"=0.1.4\", default-features = false, features = [\"database-sqlite\"] }}\n\
         serde = {{ version = \"1\", features = [\"derive\"] }}\n",
        cerebra.display().to_string()
    );
    std::fs::write(crate_dir.join("Cargo.toml"), manifest).expect("the manifest");
    std::fs::write(crate_dir.join("src/lib.rs"), LIB).expect("the library");
    std::fs::write(
        crate_dir.join("src/main.rs"),
        "fn main() -> std::process::ExitCode {\n    matrix_app::testing::configure().run()\n}\n",
    )
    .expect("the binary");
    // The workspace's lock file, so the crate builds offline with the versions already fetched.
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"),
        crate_dir.join("Cargo.lock"),
    )
    .expect("the lock file");

    let generations = generate(&crate_dir).await;
    // Every generated test in one test binary, so the tests link once.
    let tests: String = generations
        .iter()
        .filter(|generation| generation.test)
        .map(|generation| format!("#[path = \"{0}.rs\"]\nmod {0};\n", generation.file))
        .collect();
    std::fs::write(
        crate_dir.join("tests/generated.rs"),
        format!("//! Every generated test.\n\n{tests}"),
    )
    .expect("the test crate");

    succeeded(
        &cargo(&crate_dir, &["check", "--offline", "--all-targets"], &[]),
        "cargo check",
    );
    succeeded(
        &cargo(&crate_dir, &["test", "--offline", "--no-run"], &[]),
        "cargo test --no-run",
    );

    // `cerebra:show --json` in each row's configuration: its items carry the row's domains and
    // module paths.
    for row in rows() {
        let output = cargo(
            &crate_dir,
            &["run", "--offline", "-q", "--", "cerebra:show", "--json"],
            &row.envs(),
        );
        succeeded(&output, "cerebra:show --json");
        let shown: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
        for generation in generations.iter().filter(|generation| generation.row.id == row.id) {
            let module = format!("matrix_app::{}", generation.module());
            let list = match generation.kind {
                Kind::Procedure => "procedures",
                Kind::Action => "actions",
                Kind::Query => "queries",
            };
            let path = format!("{module}::{}", generation.item());
            let item = shown[list]
                .as_array()
                .expect("a list")
                .iter()
                .find(|item| item["path"] == path.as_str())
                .unwrap_or_else(|| panic!("{path} in {list}"));
            assert_eq!(item["domain"], generation.domain.unwrap_or(""), "{path}: {item}");
            assert_eq!(item["group"], serde_json::Value::Null, "{path}: {item}");
        }
        // `--domain` shows a domain's items, and not its sibling's.
        if row.domains {
            let output = cargo(
                &crate_dir,
                &["run", "--offline", "-q", "--", "cerebra:show", "--domain", "billing"],
                &row.envs(),
            );
            succeeded(&output, "cerebra:show --domain billing");
            let text = String::from_utf8_lossy(&output.stdout);
            for generation in generations.iter().filter(|generation| generation.row.id == row.id) {
                let shown = text.contains(&format!(" {} ", generation.item()));
                assert_eq!(
                    shown,
                    generation.domain == Some("billing"),
                    "{}: {text}",
                    generation.item()
                );
            }
        }
    }
}
