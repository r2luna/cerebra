//! `make:workflow`, `make:action` and `make:query`: PHP Brain's generators, for a Rust crate
//! (ADR 0007 D2).
//!
//! A file goes under `src/<root>/[<domain>/]<kind>/<name>.rs`, and every module on the way is
//! declared in its parent (`src/lib.rs`, a `mod.rs`, or a `<dir>.rs`), since Rust skips
//! undeclared modules silently. Nothing is overwritten.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::CerebraConfig;

/// What a generator makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Workflow,
    Action,
    Query,
}

impl Kind {
    /// The directory of this kind, Brain's `Workflows`, `Actions` and `Queries`.
    pub(crate) const fn directory(self) -> &'static str {
        match self {
            Self::Workflow => "workflows",
            Self::Action => "actions",
            Self::Query => "queries",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Action => "action",
            Self::Query => "query",
        }
    }

    fn suffix(self, config: &CerebraConfig) -> &str {
        match self {
            Self::Workflow => &config.workflow_suffix,
            Self::Action => &config.action_suffix,
            Self::Query => &config.query_suffix,
        }
    }
}

/// One generation.
#[derive(Debug, Default)]
pub(crate) struct Request<'a> {
    pub(crate) name: &'a str,
    pub(crate) domain: Option<&'a str>,
    pub(crate) model: Option<&'a str>,
    pub(crate) test: bool,
}

/// What a generation changed, relative to the base path.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Generated {
    /// The files it created.
    pub(crate) created: Vec<PathBuf>,
    /// The module files it added a declaration to.
    pub(crate) declared: Vec<PathBuf>,
    /// Why the layout differs from the one asked for, if it does.
    pub(crate) warning: Option<String>,
}

/// Why a generation didn't run. Nothing was written.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MakeError {
    /// The name isn't a Rust identifier once converted.
    InvalidName(String),
    /// `CEREBRA_USE_DOMAINS` is on and no domain was given.
    MissingDomain,
    /// The file exists already.
    Exists(PathBuf),
    /// The crate has neither `src/lib.rs` nor `src/main.rs`.
    NoCrateRoot,
    /// A module on the way is declared inline or at another path, so a new file there wouldn't
    /// be part of the crate.
    Unsupported {
        file: PathBuf,
        module: String,
        inline: bool,
    },
    /// A part of a destination's path is a file.
    Blocked(PathBuf),
    /// `Cargo.toml` can't be read, isn't TOML, or names no library.
    Manifest(String),
    /// Reading or writing failed.
    Io(String),
}

impl fmt::Display for MakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "`{name}` isn't a valid Rust name"),
            Self::MissingDomain => f.write_str("a domain is required: CEREBRA_USE_DOMAINS is on"),
            Self::Exists(path) => write!(f, "{} already exists", path.display()),
            Self::NoCrateRoot => f.write_str("the crate has neither src/lib.rs nor src/main.rs"),
            Self::Unsupported { file, module, inline } => {
                let how = if *inline {
                    "inline, as `mod {module} { .. }`"
                } else {
                    "with `#[path = ..]`"
                };
                write!(
                    f,
                    "{} declares `{module}` {how}, so a new file under it wouldn't be part of the crate; \
                     declare it as `pub mod {module};` in its own file, or choose another CEREBRA_ROOT",
                    file.display()
                )
            }
            Self::Blocked(path) => write!(f, "{} is a file, not a directory", path.display()),
            Self::Manifest(error) | Self::Io(error) => f.write_str(error),
        }
    }
}

impl From<std::io::Error> for MakeError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// `RegisterUser`, `register-user` or `register user` as `register_user`.
pub(crate) fn snake(name: &str) -> String {
    let mut snake = String::new();
    let mut previous: Option<char> = None;
    for character in name.trim().chars() {
        if character == '-' || character == ' ' || character == '_' {
            if !snake.is_empty() && !snake.ends_with('_') {
                snake.push('_');
            }
        } else if character.is_uppercase() {
            if previous.is_some_and(|previous| previous.is_lowercase() || previous.is_ascii_digit())
                && !snake.ends_with('_')
            {
                snake.push('_');
            }
            snake.extend(character.to_lowercase());
        } else {
            snake.push(character);
        }
        previous = Some(character);
    }
    snake.trim_end_matches('_').to_owned()
}

/// `register_user` as `RegisterUser`.
pub(crate) fn pascal(name: &str) -> String {
    snake(name)
        .split('_')
        .map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// Whether `name` is a plain Rust identifier that isn't a keyword.
fn is_identifier(name: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
        "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "gen", "try",
    ];
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
        && !KEYWORDS.contains(&name)
}

/// The names a generation uses: the file and module (`snake_case`), the struct or function, and
/// the payload struct.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Names {
    pub(crate) file: String,
    pub(crate) item: String,
    pub(crate) payload: String,
}

/// The names for `name`, with the kind's suffix when `use_suffix` is on (Brain's
/// `getNameInput`: not added twice).
pub(crate) fn names(kind: Kind, name: &str, config: &CerebraConfig) -> Result<Names, MakeError> {
    let mut file = snake(name);
    let suffix = snake(kind.suffix(config));
    if config.use_suffix && !suffix.is_empty() && file != suffix && !file.ends_with(&format!("_{suffix}")) {
        file = format!("{file}_{suffix}");
    }
    if !is_identifier(&file) {
        return Err(MakeError::InvalidName(name.to_owned()));
    }
    let item = match kind {
        Kind::Workflow => pascal(&file),
        Kind::Action | Kind::Query => file.clone(),
    };
    Ok(Names {
        payload: format!("{}Payload", pascal(&file)),
        file,
        item,
    })
}

/// The module segments under `src/` for `kind`: the root, the domain, the kind's directory.
pub(crate) fn segments(kind: Kind, domain: Option<&str>, config: &CerebraConfig) -> Result<Vec<String>, MakeError> {
    let mut segments: Vec<String> = config
        .root_dir()
        .map(|root| root.split('/').filter(|part| !part.is_empty()).map(snake).collect())
        .unwrap_or_default();
    if config.use_domains {
        let domain = domain.map(snake).filter(|domain| !domain.is_empty());
        let Some(domain) = domain else {
            return Err(MakeError::MissingDomain);
        };
        segments.push(domain);
    }
    segments.push(kind.directory().to_owned());
    if let Some(bad) = segments.iter().find(|segment| !is_identifier(segment)) {
        return Err(MakeError::InvalidName(bad.clone()));
    }
    Ok(segments)
}

/// The existing domains: the directories under the root that hold a `workflows`, `actions` or
/// `queries` directory (Brain's `possibleDomains`). With the flat layout the root is `src/`
/// itself, where the application's other modules live too.
pub(crate) fn domains(base: &Path, config: &CerebraConfig) -> Vec<String> {
    let root: Vec<String> = config
        .root_dir()
        .map(|root| root.split('/').filter(|part| !part.is_empty()).map(snake).collect())
        .unwrap_or_default();
    let directory: PathBuf = std::iter::once("src".to_owned()).chain(unclashed(root).0).collect();
    let mut domains: Vec<String> = std::fs::read_dir(base.join(directory))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            ["workflows", "actions", "queries"]
                .iter()
                .any(|kind| entry.path().join(kind).is_dir())
        })
        .filter_map(|entry| entry.file_name().to_str().map(ToOwned::to_owned))
        .collect();
    domains.sort();
    domains
}

const WORKFLOW: &str = include_str!("../../stubs/workflow.stub");
const ACTION: &str = include_str!("../../stubs/action.stub");
const QUERY: &str = include_str!("../../stubs/query.stub");
const QUERY_MODEL: &str = include_str!("../../stubs/query_model.stub");
const WORKFLOW_TEST: &str = include_str!("../../stubs/workflow_test.stub");
const ACTION_TEST: &str = include_str!("../../stubs/action_test.stub");
const QUERY_TEST: &str = include_str!("../../stubs/query_test.stub");

fn render(stub: &str, replacements: &[(&str, &str)]) -> String {
    replacements.iter().fold(stub.to_owned(), |text, (key, value)| {
        text.replace(&format!("{{{{ {key} }}}}"), value)
    })
}

/// The modules at the crate root whose names the generated code imports: a module with one of
/// these names at the root would shadow the crate in `src/lib.rs` (ADR 0007 D2).
const CLASHING: &[&str] = &["cerebra", "laravel", "serde"];

/// The segments, with a first one that would shadow a crate renamed to `<name>_app`, and the
/// warning to show when it was.
pub(crate) fn unclashed(mut segments: Vec<String>) -> (Vec<String>, Option<String>) {
    let Some(first) = segments.first_mut() else {
        return (segments, None);
    };
    if !CLASHING.contains(&first.as_str()) {
        return (segments, None);
    }
    let renamed = format!("{first}_app");
    let warning = format!(
        "A `{first}` module at the crate root would shadow the `{first}` crate in src/lib.rs: \
         using `src/{renamed}/` instead. Set CEREBRA_ROOT to another name to choose it."
    );
    *first = renamed;
    (segments, Some(warning))
}

/// Generate `kind` under `base`, a crate's directory. Every destination and module file is
/// checked before anything is written; new files are created exclusively; and a failed write
/// undoes the others, so a failure leaves the crate as it was (ADR 0007 D2).
pub(crate) fn generate(
    base: &Path,
    config: &CerebraConfig,
    kind: Kind,
    request: &Request<'_>,
) -> Result<Generated, MakeError> {
    let names = names(kind, request.name, config)?;
    let (segments, warning) = unclashed(segments(kind, request.domain, config)?);
    let model = request.model.map(pascal).filter(|model| !model.is_empty());
    if let Some(model) = &model
        && !is_identifier(model)
    {
        return Err(MakeError::InvalidName(model.clone()));
    }
    let root = crate_root(base)?;
    let crate_name = if request.test { crate_name(base)? } else { String::new() };
    let directory: PathBuf = std::iter::once("src".to_owned())
        .chain(segments.iter().cloned())
        .collect();
    let file = directory.join(format!("{}.rs", names.file));
    let test = request
        .test
        .then(|| PathBuf::from("tests").join(format!("{}.rs", names.file)));

    let module = segments
        .iter()
        .chain(std::iter::once(&names.file))
        .cloned()
        .collect::<Vec<_>>()
        .join("::");
    let replacements = [
        ("struct", names.item.as_str()),
        ("fn", names.item.as_str()),
        ("payload", names.payload.as_str()),
        ("file", names.file.as_str()),
        ("module", module.as_str()),
        ("crate", crate_name.as_str()),
        ("model", model.as_deref().unwrap_or_default()),
    ];
    let (stub, test_stub) = match (kind, &model) {
        (Kind::Workflow, _) => (WORKFLOW, WORKFLOW_TEST),
        (Kind::Action, _) => (ACTION, ACTION_TEST),
        (Kind::Query, None) => (QUERY, QUERY_TEST),
        (Kind::Query, Some(_)) => (QUERY_MODEL, QUERY_TEST),
    };

    let mut plan = declarations(base, &root, &segments, &names.file)?;
    plan.create.push((file, render(stub, &replacements)));
    if let Some(test) = test {
        plan.create.push((test, render(test_stub, &replacements)));
    }
    preflight(base, &plan)?;
    apply(base, &plan)?;
    Ok(Generated {
        created: plan.create.into_iter().map(|(path, _)| path).collect(),
        declared: plan.edit.into_iter().map(|(path, _, _)| path).collect(),
        warning,
    })
}

/// What a generation writes, relative to the base path.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// New files, created exclusively: the generated files and new `mod.rs` files.
    pub(crate) create: Vec<(PathBuf, String)>,
    /// Existing module files that get a declaration: the path, the old and the new contents.
    pub(crate) edit: Vec<(PathBuf, String, String)>,
}

/// Plan the declarations of every module from the crate root down to `file`, each in its
/// parent module file. A parent that declares a module inline (`mod x { .. }`) or at another
/// path (`#[path = ..]`) is refused: the new file wouldn't be part of the crate.
fn declarations(base: &Path, root: &Path, segments: &[String], file: &str) -> Result<Plan, MakeError> {
    let mut plan = Plan::default();
    let mut parent = root.to_path_buf();
    let mut directory = PathBuf::from("src");
    for name in segments.iter().map(String::as_str).chain(std::iter::once(file)) {
        let existing = match std::fs::read_to_string(base.join(&parent)) {
            Ok(contents) => Some(contents),
            // A part of the path that is a file is reported by `preflight`, which says which.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                None
            }
            Err(error) => return Err(error.into()),
        };
        let contents = existing.clone().unwrap_or_default();
        match declaration_of(&contents, name) {
            Declaration::File => {}
            Declaration::Missing => {
                let updated = with_declaration(&contents, name);
                match existing {
                    Some(old) => plan.edit.push((parent.clone(), old, updated)),
                    None => plan.create.push((parent.clone(), updated)),
                }
            }
            unsupported => {
                return Err(MakeError::Unsupported {
                    file: parent,
                    module: name.to_owned(),
                    inline: unsupported == Declaration::Inline,
                });
            }
        }
        directory.push(name);
        parent = module_file(base, &directory);
    }
    Ok(plan)
}

/// Check every destination before writing: a new file mustn't exist, and no existing part of
/// its path may be a file; an edited module file must be writable.
fn preflight(base: &Path, plan: &Plan) -> Result<(), MakeError> {
    for (path, _) in &plan.create {
        if base.join(path).exists() {
            return Err(MakeError::Exists(path.clone()));
        }
        let mut ancestor = PathBuf::new();
        for component in path.parent().into_iter().flat_map(Path::components) {
            ancestor.push(component);
            if base.join(&ancestor).is_file() {
                return Err(MakeError::Blocked(ancestor));
            }
        }
    }
    for (path, _, _) in &plan.edit {
        let metadata = std::fs::metadata(base.join(path))?;
        if metadata.permissions().readonly() {
            return Err(MakeError::Io(format!("{} is read-only", path.display())));
        }
    }
    Ok(())
}

/// One write to undo.
enum Undo {
    Remove(PathBuf),
    RemoveDirectory(PathBuf),
    Restore(PathBuf, String),
}

/// Write the plan, undoing every write when one fails.
pub(crate) fn apply(base: &Path, plan: &Plan) -> Result<(), MakeError> {
    let mut done = Vec::new();
    let result = write_all(base, plan, &mut done);
    if result.is_err() {
        for undo in done.into_iter().rev() {
            let _ = match undo {
                Undo::Remove(path) => std::fs::remove_file(path),
                Undo::RemoveDirectory(path) => std::fs::remove_dir(path),
                Undo::Restore(path, contents) => std::fs::write(path, contents),
            };
        }
    }
    result
}

fn write_all(base: &Path, plan: &Plan, done: &mut Vec<Undo>) -> Result<(), MakeError> {
    for (path, contents) in &plan.create {
        let path = base.join(path);
        let mut missing: Vec<PathBuf> = path
            .ancestors()
            .skip(1)
            .take_while(|ancestor| !ancestor.exists())
            .map(Path::to_path_buf)
            .collect();
        missing.reverse();
        for directory in missing {
            std::fs::create_dir(&directory)?;
            done.push(Undo::RemoveDirectory(directory));
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        done.push(Undo::Remove(path));
        std::io::Write::write_all(&mut file, contents.as_bytes())?;
    }
    for (path, old, new) in &plan.edit {
        let path = base.join(path);
        std::fs::write(&path, new)?;
        done.push(Undo::Restore(path, old.clone()));
    }
    Ok(())
}

/// `src/lib.rs`, or `src/main.rs` for a binary crate.
fn crate_root(base: &Path) -> Result<PathBuf, MakeError> {
    ["src/lib.rs", "src/main.rs"]
        .into_iter()
        .map(PathBuf::from)
        .find(|root| base.join(root).is_file())
        .ok_or(MakeError::NoCrateRoot)
}

/// The library's name, as tests import it, from `Cargo.toml`: `[lib] name`, else the
/// package's name with `-` as `_`.
pub(crate) fn crate_name(base: &Path) -> Result<String, MakeError> {
    let text = std::fs::read_to_string(base.join("Cargo.toml"))
        .map_err(|error| MakeError::Manifest(format!("Cargo.toml can't be read: {error}")))?;
    let manifest: toml::Table =
        toml::from_str(&text).map_err(|error| MakeError::Manifest(format!("Cargo.toml isn't valid TOML: {error}")))?;
    let name = |section: &str| {
        manifest
            .get(section)
            .and_then(|table| table.get("name"))
            .and_then(toml::Value::as_str)
            .map(ToOwned::to_owned)
    };
    name("lib")
        .or_else(|| name("package"))
        .map(|name| name.replace('-', "_"))
        .filter(|name| is_identifier(name))
        .ok_or_else(|| MakeError::Manifest("Cargo.toml names no library or package".to_owned()))
}

/// The file that declares the children of the module at `directory`: its `mod.rs`, or else a
/// `<directory>.rs` next to it, or else a new `mod.rs`.
fn module_file(base: &Path, directory: &Path) -> PathBuf {
    let sibling = directory.with_extension("rs");
    if !base.join(directory).join("mod.rs").exists() && base.join(&sibling).is_file() {
        sibling
    } else {
        directory.join("mod.rs")
    }
}

/// `contents` with `pub mod name;` added: in alphabetical order within the last run of plain
/// `mod` declarations, as rustfmt keeps them, or else at the end.
pub(crate) fn with_declaration(contents: &str, name: &str) -> String {
    let line = format!("pub mod {name};");
    let mut lines: Vec<&str> = contents.lines().collect();
    let plain = |line: &str| declared_name(line).is_some();
    let block_end = lines.iter().rposition(|line| plain(line));
    let index = block_end.map_or(lines.len(), |end| {
        let start = lines[..=end]
            .iter()
            .rposition(|line| !plain(line))
            .map_or(0, |index| index + 1);
        (start..=end)
            .find(|index| declared_name(lines[*index]).is_some_and(|existing| existing > name))
            .unwrap_or(end + 1)
    });
    lines.insert(index, &line);
    let mut updated = lines.join("\n");
    updated.push('\n');
    updated
}

/// The module a plain `mod name;` or `pub mod name;` line declares.
fn declared_name(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = line.strip_prefix("pub mod ").or_else(|| line.strip_prefix("mod "))?;
    rest.strip_suffix(';').map(str::trim)
}

/// How a module file declares the module `name`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Declaration {
    /// It doesn't.
    Missing,
    /// `mod name;`, loaded from the usual file.
    File,
    /// `mod name { .. }`: the module's children are inline, not in files.
    Inline,
    /// `#[path = ..] mod name;`: the module is loaded from another file.
    Path,
}

/// How `contents` declares the module `name`, with any visibility and attributes.
pub(crate) fn declaration_of(contents: &str, name: &str) -> Declaration {
    let mut previous = "";
    for line in contents.lines().map(str::trim) {
        let found = line.find("mod ").and_then(|index| {
            let (before, after) = line.split_at(index);
            let visibility = before.trim();
            let rest = after["mod ".len()..].trim_start().strip_prefix(name)?.trim_start();
            let declared = visibility.is_empty() || visibility.starts_with("pub") || visibility.starts_with("#[");
            (declared && (rest.starts_with(';') || rest.starts_with('{'))).then_some((visibility, rest))
        });
        if let Some((visibility, rest)) = found {
            return if rest.starts_with('{') {
                Declaration::Inline
            } else if visibility.contains("#[path") || previous.starts_with("#[path") {
                Declaration::Path
            } else {
                Declaration::File
            };
        }
        if !line.is_empty() {
            previous = line;
        }
    }
    Declaration::Missing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> CerebraConfig {
        CerebraConfig {
            root: None,
            use_domains: false,
            use_suffix: false,
            workflow_suffix: "Workflow".into(),
            action_suffix: "Action".into(),
            query_suffix: "Query".into(),
            log: false,
        }
    }

    /// A fresh directory for one unit test, removed afterwards.
    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("cerebra-make-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn names_convert_to_rust_case() {
        for (input, snake_case, pascal_case) in [
            ("RegisterUser", "register_user", "RegisterUser"),
            ("register-user", "register_user", "RegisterUser"),
            ("  register  user ", "register_user", "RegisterUser"),
            ("HTTPClient2Go", "httpclient2_go", "Httpclient2Go"),
            ("v2Api", "v2_api", "V2Api"),
            ("already_snake__", "already_snake", "AlreadySnake"),
        ] {
            assert_eq!(snake(input), snake_case, "{input}");
            assert_eq!(pascal(input), pascal_case, "{input}");
        }
    }

    #[test]
    fn errors_say_what_went_wrong() {
        assert_eq!(
            MakeError::MissingDomain.to_string(),
            "a domain is required: CEREBRA_USE_DOMAINS is on"
        );
        let io = MakeError::from(std::io::Error::other("disk full"));
        assert_eq!(io.to_string(), "disk full");
        assert_eq!(
            MakeError::InvalidName("1x".into()).to_string(),
            "`1x` isn't a valid Rust name"
        );
        assert_eq!(
            MakeError::Exists("src/a.rs".into()).to_string(),
            "src/a.rs already exists"
        );
        assert_eq!(
            MakeError::NoCrateRoot.to_string(),
            "the crate has neither src/lib.rs nor src/main.rs"
        );
        assert_eq!(
            MakeError::Blocked("tests".into()).to_string(),
            "tests is a file, not a directory"
        );
        assert_eq!(MakeError::Manifest("bad".into()).to_string(), "bad");
        let inline = MakeError::Unsupported {
            file: "src/lib.rs".into(),
            module: "actions".into(),
            inline: true,
        };
        assert!(
            inline.to_string().starts_with("src/lib.rs declares `actions` inline"),
            "{inline}"
        );
        let path = MakeError::Unsupported {
            file: "src/lib.rs".into(),
            module: "actions".into(),
            inline: false,
        };
        assert!(path.to_string().contains("with `#[path = ..]`"), "{path}");
    }

    #[test]
    fn segments_need_a_valid_domain_when_domains_are_on() {
        let mut config = config();
        assert_eq!(segments(Kind::Action, None, &config).unwrap(), ["actions"], "flat");
        config.use_domains = true;
        assert_eq!(segments(Kind::Query, None, &config), Err(MakeError::MissingDomain));
        assert_eq!(
            segments(Kind::Query, Some("  "), &config),
            Err(MakeError::MissingDomain)
        );
        assert_eq!(
            segments(Kind::Query, Some("9lives"), &config),
            Err(MakeError::InvalidName("9lives".into()))
        );
        assert_eq!(
            segments(Kind::Query, Some("Billing Ops"), &config).unwrap(),
            ["billing_ops", "queries"]
        );
        config.root = Some("app/logic".into());
        config.use_domains = false;
        assert_eq!(
            segments(Kind::Action, None, &config).unwrap(),
            ["app", "logic", "actions"]
        );
    }

    #[test]
    fn a_first_module_named_like_a_crate_is_renamed() {
        let segments = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (renamed, warning) = unclashed(segments(&["cerebra", "actions"]));
        assert_eq!(renamed, ["cerebra_app", "actions"]);
        assert!(warning.unwrap().contains("would shadow the `cerebra` crate"));
        assert_eq!(unclashed(segments(&["serde", "queries"])).0, ["serde_app", "queries"]);
        assert_eq!(
            unclashed(segments(&["logic", "cerebra"])),
            (segments(&["logic", "cerebra"]), None)
        );
        assert_eq!(unclashed(Vec::new()), (Vec::new(), None));
    }

    #[test]
    fn the_library_name_comes_from_the_manifest() {
        let directory = scratch("manifest");
        let manifest = directory.join("Cargo.toml");
        for (contents, expected) in [
            (
                "[package]\nname = 'my-shop' # the application\nversion = \"1.0.0\"\n",
                Ok("my_shop"),
            ),
            (
                "[package]\nname = \"my-shop\"\n[dependencies]\nname = \"x\"\n[lib]\nname = \"shop\"\n",
                Ok("shop"),
            ),
            (
                "[workspace]\n\nmembers = []\n",
                Err("Cargo.toml names no library or package"),
            ),
            (
                "[package]\nname = \"1st\"\n",
                Err("Cargo.toml names no library or package"),
            ),
            ("[package\nname =", Err("Cargo.toml isn't valid TOML")),
        ] {
            std::fs::write(&manifest, contents).unwrap();
            let found = crate_name(&directory).map_err(|error| error.to_string());
            match expected {
                Ok(expected) => assert_eq!(found.unwrap(), expected, "{contents}"),
                Err(expected) => assert!(found.unwrap_err().starts_with(expected), "{contents}"),
            }
        }
        std::fs::remove_dir_all(&directory).unwrap();
        let missing = crate_name(&directory).unwrap_err().to_string();
        assert!(missing.starts_with("Cargo.toml can't be read"), "{missing}");
    }

    #[test]
    fn declarations_are_found_and_inserted_in_order() {
        assert_eq!(declaration_of("pub mod cerebra;", "cerebra"), Declaration::File);
        assert_eq!(declaration_of("pub(crate) mod cerebra ;", "cerebra"), Declaration::File);
        assert_eq!(
            declaration_of("#[cfg(test)] mod cerebra;", "cerebra"),
            Declaration::File
        );
        assert_eq!(declaration_of("  mod cerebra {", "cerebra"), Declaration::Inline);
        assert_eq!(declaration_of("pub mod cerebra {}", "cerebra"), Declaration::Inline);
        assert_eq!(
            declaration_of("#[path = \"x.rs\"] mod cerebra;", "cerebra"),
            Declaration::Path
        );
        assert_eq!(
            declaration_of("#[path = \"x.rs\"]\n\npub mod cerebra;", "cerebra"),
            Declaration::Path
        );
        assert_eq!(
            declaration_of("pub mod cerebra_extra;", "cerebra"),
            Declaration::Missing
        );
        assert_eq!(declaration_of("// mod cerebra;", "cerebra"), Declaration::Missing);
        assert_eq!(declaration_of("use crate::cerebra;", "cerebra"), Declaration::Missing);
        assert_eq!(with_declaration("", "b"), "pub mod b;\n");
        assert_eq!(
            with_declaration("pub mod a;\npub mod c;\n", "b"),
            "pub mod a;\npub mod b;\npub mod c;\n"
        );
        assert_eq!(with_declaration("pub mod a;\n", "z"), "pub mod a;\npub mod z;\n");
        assert_eq!(
            with_declaration("mod x;\n\nfn main() {}\npub mod m;\npub mod q;", "n"),
            "mod x;\n\nfn main() {}\npub mod m;\npub mod n;\npub mod q;\n",
            "the last run of declarations"
        );
        assert_eq!(with_declaration("//! Docs.", "a"), "//! Docs.\npub mod a;\n");
    }

    #[test]
    fn a_failed_write_undoes_the_others() {
        let base = scratch("undo");
        std::fs::write(base.join("lib.rs"), "old\n").unwrap();
        std::fs::write(base.join("blocker"), "a file").unwrap();
        let plan = Plan {
            create: vec![
                (PathBuf::from("new/deep/a.rs"), "a".into()),
                (PathBuf::from("blocker/b.rs"), "b".into()),
            ],
            edit: vec![(PathBuf::from("lib.rs"), "old\n".into(), "new\n".into())],
        };
        assert!(apply(&base, &plan).is_err());
        assert!(!base.join("new").exists(), "the created directories are gone");
        assert_eq!(std::fs::read_to_string(base.join("lib.rs")).unwrap(), "old\n");
        let edit_fails = Plan {
            create: vec![(PathBuf::from("c.rs"), "c".into())],
            edit: vec![
                (PathBuf::from("lib.rs"), "old\n".into(), "new\n".into()),
                (PathBuf::from("missing/lib.rs"), String::new(), "x".into()),
            ],
        };
        assert!(apply(&base, &edit_fails).is_err());
        assert!(!base.join("c.rs").exists());
        assert_eq!(
            std::fs::read_to_string(base.join("lib.rs")).unwrap(),
            "old\n",
            "restored"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn generation_checks_everything_before_writing() {
        let base = scratch("generate");
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/lib.rs"), "").unwrap();
        std::fs::write(base.join("Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
        let request = Request {
            name: "notify",
            test: true,
            ..Request::default()
        };
        let generated = generate(&base, &config(), Kind::Action, &request).unwrap();
        assert_eq!(
            generated.created,
            [
                PathBuf::from("src/actions/mod.rs"),
                PathBuf::from("src/actions/notify.rs"),
                PathBuf::from("tests/notify.rs")
            ]
        );
        assert_eq!(generated.declared, [PathBuf::from("src/lib.rs")]);
        assert_eq!(generated.warning, None);
        assert_eq!(
            generate(&base, &config(), Kind::Action, &request),
            Err(MakeError::Exists("src/actions/notify.rs".into()))
        );
        std::fs::write(base.join("src/queries"), "a file").unwrap();
        let query = Request {
            name: "totals",
            ..Request::default()
        };
        assert_eq!(
            generate(&base, &config(), Kind::Query, &query),
            Err(MakeError::Blocked("src/queries".into()))
        );
        std::fs::write(base.join("src/lib.rs"), "pub mod workflows {}\n").unwrap();
        let workflow = Request {
            name: "Checkout",
            ..Request::default()
        };
        assert!(matches!(
            generate(&base, &config(), Kind::Workflow, &workflow),
            Err(MakeError::Unsupported { inline: true, .. })
        ));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn domains_are_directories_that_hold_a_kind() {
        let base = scratch("domains");
        for directory in ["src/billing/actions", "src/models", "src/cerebra_app/crm/queries"] {
            std::fs::create_dir_all(base.join(directory)).unwrap();
        }
        assert_eq!(
            domains(&base, &config()),
            ["billing"],
            "not the application's own modules"
        );
        let mut rooted = config();
        rooted.root = Some("cerebra".into());
        assert_eq!(domains(&base, &rooted), ["crm"], "under the renamed root");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn an_unreadable_module_file_is_an_error() {
        let base = scratch("unreadable");
        std::fs::create_dir_all(base.join("src/actions/mod.rs")).unwrap();
        std::fs::write(base.join("src/lib.rs"), "pub mod actions;\n").unwrap();
        let request = Request {
            name: "notify",
            ..Request::default()
        };
        assert!(matches!(
            generate(&base, &config(), Kind::Action, &request),
            Err(MakeError::Io(_))
        ));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_read_only_module_file_is_refused_before_writing() {
        let base = scratch("readonly");
        std::fs::create_dir_all(base.join("src")).unwrap();
        let lib = base.join("src/lib.rs");
        std::fs::write(&lib, "").unwrap();
        let mut permissions = std::fs::metadata(&lib).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&lib, permissions.clone()).unwrap();
        let request = Request {
            name: "notify",
            ..Request::default()
        };
        let error = generate(&base, &config(), Kind::Action, &request).unwrap_err();
        assert_eq!(error, MakeError::Io("src/lib.rs is read-only".into()));
        assert!(!base.join("src/actions").exists());
        #[allow(clippy::permissions_set_readonly_false, reason = "to remove the test's directory")]
        permissions.set_readonly(false);
        std::fs::set_permissions(&lib, permissions).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
