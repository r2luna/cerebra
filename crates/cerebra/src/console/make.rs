//! `make:procedure`, `make:action` and `make:query`: PHP Brain's generators, for a Rust crate
//! (ADR 0007 D2).
//!
//! A file goes under `src/<root>/[<domain>/]<kind>/<name>.rs`, and every module on the way is
//! declared in its parent (`src/lib.rs`, a `mod.rs`, or a `<dir>.rs`), since Rust skips
//! undeclared modules silently. Nothing is overwritten.

use std::fmt;
use std::path::{Path, PathBuf};

use super::modules::{How, PathAttribute, scan};
use crate::CerebraConfig;

/// What a generator makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Procedure,
    Action,
    Query,
}

impl Kind {
    /// The directory of this kind, Brain's `Procedures`, `Actions` and `Queries`.
    pub(crate) const fn directory(self) -> &'static str {
        match self {
            Self::Procedure => "procedures",
            Self::Action => "actions",
            Self::Query => "queries",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Procedure => "procedure",
            Self::Action => "action",
            Self::Query => "query",
        }
    }

    /// The variable that sets this kind's suffix.
    const fn suffix_variable(self) -> &'static str {
        match self {
            Self::Procedure => "CEREBRA_PROCEDURE_SUFFIX",
            Self::Action => "CEREBRA_ACTION_SUFFIX",
            Self::Query => "CEREBRA_QUERY_SUFFIX",
        }
    }

    fn suffix(self, config: &CerebraConfig) -> &str {
        match self {
            Self::Procedure => &config.procedure_suffix,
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
    /// The name isn't a Rust identifier once converted; the message says why (ADR 0013 D2).
    InvalidName(String),
    /// A procedure's struct would shadow a name of `cerebra::prelude`, which its file uses.
    Shadows(String),
    /// A domain inside a domain, such as `billing/invoices`: not supported (ADR 0013 D2).
    NestedDomain(String),
    /// A suffix setting that can't end a Rust name, such as `CEREBRA_ACTION_SUFFIX=Do-It!`.
    Suffix { variable: &'static str, value: String },
    /// `CEREBRA_USE_DOMAINS` is on and no domain was given.
    MissingDomain,
    /// The file exists already.
    Exists(PathBuf),
    /// The crate has neither `src/lib.rs` nor `src/main.rs`.
    NoCrateRoot,
    /// A module on the way is declared in a way the generator can't follow safely: `reason`
    /// says how (ADR 0009 D2).
    Unsupported {
        file: PathBuf,
        module: String,
        reason: String,
    },
    /// A part of a destination's path is a file.
    Blocked(PathBuf),
    /// A destination resolves outside the crate's directory, through a symbolic link.
    Outside(PathBuf),
    /// `Cargo.toml` can't be read, isn't TOML, or names no library.
    Manifest(String),
    /// Reading or writing failed.
    Io(String),
}

impl fmt::Display for MakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "`{name}` isn't a valid Rust name: {}", why_invalid(name)),
            Self::Shadows(name) => write!(
                f,
                "a procedure named `{name}` would shadow `cerebra::prelude::{name}`, which its file uses: \
                 choose another name, such as `{name}Procedure`"
            ),
            Self::NestedDomain(domain) => write!(
                f,
                "`{domain}` is a domain inside a domain, which isn't supported: `cerebra:show` groups by one \
                 domain level. Use one name, such as `{}`, or set CEREBRA_ROOT to the outer domain",
                snake(&domain.replace("::", "_").replace(['/', '\\', '.'], "_"))
            ),
            Self::Suffix { variable, value } => write!(
                f,
                "{variable} is `{value}`, which can't end a Rust name: use letters, digits and `_`, \
                 such as `Action`"
            ),
            Self::MissingDomain => f.write_str("a domain is required: CEREBRA_USE_DOMAINS is on"),
            Self::Exists(path) => write!(f, "{} already exists", path.display()),
            Self::NoCrateRoot => f.write_str("the crate has neither src/lib.rs nor src/main.rs"),
            Self::Unsupported { file, module, reason } => write!(
                f,
                "{} declares `{module}` {reason}, so the generator can't tell where a new file under it \
                 belongs; declare it as `pub mod {module};`, or choose another CEREBRA_ROOT",
                file.display()
            ),
            Self::Blocked(path) => write!(f, "{} is a file, not a directory", path.display()),
            Self::Outside(path) => write!(
                f,
                "{} resolves outside the crate's directory, through a symbolic link; nothing was written",
                path.display()
            ),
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

/// Rust's keywords, strict and reserved, in every edition the generated code can use: none can
/// name a module, a file module or a function without `r#`, and `crate`, `self` and `super` not
/// even with it, so the generators refuse them (ADR 0013 D2).
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate", "do", "dyn", "else",
    "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "macro", "match", "mod",
    "move", "mut", "override", "priv", "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true",
    "try", "type", "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Whether `name` is a plain Rust identifier that isn't a keyword.
fn is_identifier(name: &str) -> bool {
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

/// Why `name` isn't a valid Rust name once written in `snake_case`, and what to do instead.
fn why_invalid(name: &str) -> String {
    let converted = snake(name);
    if converted.is_empty() {
        return "nothing of it is left in snake_case: use letters".to_owned();
    }
    if KEYWORDS.contains(&converted.as_str()) {
        return format!(
            "`{converted}` is a Rust keyword, which can't name a module or a function: choose another, such as \
             `my_{converted}`"
        );
    }
    if converted.starts_with(|first: char| first.is_ascii_digit()) {
        return format!("a Rust name can't start with a digit: put a word first, such as `v{converted}`");
    }
    let bad = converted
        .chars()
        .find(|character| !(character.is_ascii_alphanumeric() || *character == '_'))
        .unwrap_or('?');
    if bad.is_ascii() {
        format!("a Rust name can't hold `{bad}`: use letters, digits and `_`")
    } else {
        format!("it holds `{bad}`: generated names are ASCII (letters, digits and `_`), for every file system")
    }
}

/// The names a procedure's struct can't take: those of `cerebra::prelude`, which its file
/// imports with `use cerebra::prelude::*`, and `Serialize`, which it imports too.
const SHADOWING: &[&str] = &[
    "Flow",
    "Payload",
    "Procedure",
    "Sensitive",
    "SensitiveString",
    "Serialize",
    "Step",
    "Steps",
];

/// The names for `name`, with the kind's suffix when `use_suffix` is on (Brain's
/// `getNameInput`: not added twice).
pub(crate) fn names(kind: Kind, name: &str, config: &CerebraConfig) -> Result<Names, MakeError> {
    let mut file = snake(name);
    let suffix = snake(kind.suffix(config));
    if config.use_suffix
        && !suffix.is_empty()
        && !suffix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(MakeError::Suffix {
            variable: kind.suffix_variable(),
            value: kind.suffix(config).to_owned(),
        });
    }
    if config.use_suffix && !suffix.is_empty() && file != suffix && !file.ends_with(&format!("_{suffix}")) {
        file = format!("{file}_{suffix}");
    }
    if !is_identifier(&file) {
        return Err(MakeError::InvalidName(name.to_owned()));
    }
    let item = match kind {
        Kind::Procedure => pascal(&file),
        Kind::Action | Kind::Query => file.clone(),
    };
    if SHADOWING.contains(&item.as_str()) {
        return Err(MakeError::Shadows(item));
    }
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
        if let Some(nested) = domain.filter(|domain| is_nested(domain)) {
            return Err(MakeError::NestedDomain(nested.to_owned()));
        }
        // A blank domain is a missing one; one typed but empty in `snake_case`, such as `__`,
        // is an invalid name.
        let Some(typed) = domain.filter(|domain| !domain.trim().is_empty()) else {
            return Err(MakeError::MissingDomain);
        };
        let domain = snake(typed);
        if domain.is_empty() {
            return Err(MakeError::InvalidName(typed.to_owned()));
        }
        segments.push(domain);
    }
    segments.push(kind.directory().to_owned());
    if let Some(bad) = segments.iter().find(|segment| !is_identifier(segment)) {
        return Err(MakeError::InvalidName(bad.clone()));
    }
    Ok(segments)
}

/// Whether `domain` names a domain inside a domain: two or more names joined by a path or module
/// separator (`billing/invoices`, `billing::invoices`, `billing.invoices`). A path that climbs or
/// starts at the root (`../x`, `/tmp`, `.`) isn't: it is an invalid name.
fn is_nested(domain: &str) -> bool {
    domain
        .split(['/', '\\', ':', '.'])
        .filter(|part| part.chars().any(char::is_alphanumeric))
        .count()
        > 1
}

/// The existing domains: the directories under the root that hold a `procedures`, `actions` or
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
            ["procedures", "actions", "queries"]
                .iter()
                .any(|kind| entry.path().join(kind).is_dir())
        })
        .filter_map(|entry| entry.file_name().to_str().map(ToOwned::to_owned))
        .collect();
    domains.sort();
    domains
}

const PROCEDURE: &str = include_str!("../../stubs/procedure.stub");
const ACTION: &str = include_str!("../../stubs/action.stub");
const QUERY: &str = include_str!("../../stubs/query.stub");
const QUERY_MODEL: &str = include_str!("../../stubs/query_model.stub");
const PROCEDURE_TEST: &str = include_str!("../../stubs/procedure_test.stub");
const ACTION_TEST: &str = include_str!("../../stubs/action_test.stub");
const QUERY_TEST: &str = include_str!("../../stubs/query_test.stub");

fn render(stub: &str, replacements: &[(&str, &str)]) -> String {
    replacements.iter().fold(stub.to_owned(), |text, (key, value)| {
        text.replace(&format!("{{{{ {key} }}}}"), value)
    })
}

/// The modules at the crate root whose names the generated code imports: a module with one of
/// these names at the root would shadow the crate in `src/lib.rs` (ADR 0007 D2).
pub(crate) const CLASHING: &[&str] = &["cerebra", "laravel", "serde"];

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
        (Kind::Procedure, _) => (PROCEDURE, PROCEDURE_TEST),
        (Kind::Action, _) => (ACTION, ACTION_TEST),
        (Kind::Query, None) => (QUERY, QUERY_TEST),
        (Kind::Query, Some(_)) => (QUERY_MODEL, QUERY_TEST),
    };

    let (mut plan, file) = declarations(base, &root, &segments, &names.file)?;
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

/// Where the walk down the modules is: the file being read, the inline modules within it, and
/// the directory that holds the files of its child modules.
struct Cursor {
    file: PathBuf,
    scope: Vec<String>,
    directory: PathBuf,
}

/// Plan the declarations of every module from the crate root down to `file`, each in its
/// parent, and return the new file's path. The walk follows the crate's own layout, as rustc
/// resolves it (ADR 0009 D2):
///
/// - `mod x;` is the file `x.rs` or `x/mod.rs` in the parent's module directory;
/// - `#[path = "p"] mod x;` is `p`, relative to the directory of the file that declares it, or
///   to the module directory inside an inline module; its children sit next to it;
/// - `mod x { .. }` keeps its children inline: a missing declaration is inserted in the block,
///   and their files go under the module directory joined with `x`.
///
/// It refuses a module declared more than once (`#[cfg]` variants), one whose path depends on
/// the configuration (`cfg_attr`), and a `#[path]` that leaves the crate's directory.
fn declarations(base: &Path, root: &Path, segments: &[String], file: &str) -> Result<(Plan, PathBuf), MakeError> {
    let mut plan = Plan::default();
    let mut cursor = Cursor {
        file: root.to_path_buf(),
        scope: Vec::new(),
        directory: PathBuf::from("src"),
    };
    for name in segments {
        cursor = descend(base, &mut plan, cursor, name, false)?;
    }
    let new_file = cursor.directory.join(format!("{file}.rs"));
    descend(base, &mut plan, cursor, file, true)?;
    Ok((plan, new_file))
}

/// Declare `name` where `cursor` is, if it isn't yet, and return where its children go.
/// `last` is the new file's own module, which must be a plain file module.
fn descend(base: &Path, plan: &mut Plan, mut cursor: Cursor, name: &str, last: bool) -> Result<Cursor, MakeError> {
    let contents = planned(base, plan, &cursor.file)?;
    let scanned = scan(&contents);
    let refuse = |reason: String| MakeError::Unsupported {
        file: cursor.file.clone(),
        module: name.to_owned(),
        reason,
    };
    let how = scanned.find(&cursor.scope, name).map_err(refuse)?.cloned();
    let child = cursor.directory.join(name);
    match how {
        None => {
            let updated = scanned.insert(&contents, &cursor.scope, name);
            record(base, plan, &cursor.file, contents, updated);
        }
        Some(How::File) => {}
        Some(How::Inline { .. }) if last => return Err(refuse("inline already".to_owned())),
        Some(How::Inline { path: None, .. }) => {
            cursor.scope.push(name.to_owned());
            cursor.directory = child;
            return Ok(cursor);
        }
        Some(How::Inline {
            path: Some(PathAttribute::Path(path)),
            ..
        }) => {
            // `#[path]` on an inline module sets its directory, resolved as a file module's
            // `#[path]` is (verified with rustc, ADR 0009 D2).
            let directory = relocated(&cursor, &path).ok_or_else(|| refuse(outside(&path)))?;
            cursor.scope.push(name.to_owned());
            cursor.directory = directory;
            return Ok(cursor);
        }
        Some(
            How::ConditionalPath
            | How::Inline {
                path: Some(PathAttribute::Unknown),
                ..
            },
        ) => return Err(refuse(UNKNOWN_PATH.to_owned())),
        Some(How::Path(path)) => {
            let target = relocated(&cursor, &path).ok_or_else(|| refuse(outside(&path)))?;
            if last {
                return Err(MakeError::Exists(target));
            }
            return Ok(Cursor {
                directory: target.parent().map(Path::to_path_buf).unwrap_or_default(),
                file: target,
                scope: Vec::new(),
            });
        }
    }
    Ok(Cursor {
        file: module_file(base, &child),
        scope: Vec::new(),
        directory: child,
    })
}

/// Why a module whose `#[path]` isn't read is refused.
const UNKNOWN_PATH: &str = "with `#[cfg_attr(.., path = ..)]`, or a `#[path]` that isn't a plain or raw string, \
                            whose location can't be read with certainty";

/// Why a module whose `#[path]` leaves the crate is refused.
fn outside(path: &str) -> String {
    format!("with `#[path = \"{path}\"]`, which leads outside the crate's directory")
}

/// Where `#[path = "path"]` points from `cursor`: relative to the directory of the file that
/// declares it, or to the module directory inside an inline module; `None` outside the crate.
fn relocated(cursor: &Cursor, path: &str) -> Option<PathBuf> {
    let relative_to = if cursor.scope.is_empty() {
        cursor.file.parent().map(Path::to_path_buf).unwrap_or_default()
    } else {
        cursor.directory.clone()
    };
    normalized(&relative_to.join(path))
}

/// `path` without `.` and `..` components, or `None` when it is absolute or leaves the crate's
/// directory.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => clean.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !clean.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(clean)
}

/// The contents of `file` as the plan leaves it so far: planned, on disk, or empty.
fn planned(base: &Path, plan: &Plan, file: &Path) -> Result<String, MakeError> {
    if let Some((_, contents)) = plan.create.iter().find(|(path, _)| path == file) {
        return Ok(contents.clone());
    }
    if let Some((_, _, contents)) = plan.edit.iter().find(|(path, _, _)| path == file) {
        return Ok(contents.clone());
    }
    match std::fs::read_to_string(base.join(file)) {
        Ok(contents) => Ok(contents),
        // A part of the path that is a file is reported by `preflight`, which says which.
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(String::new())
        }
        Err(error) => Err(error.into()),
    }
}

/// Plan `file`'s new contents: a new file, or an edit of an existing or already planned one.
fn record(base: &Path, plan: &mut Plan, file: &Path, old: String, updated: String) {
    if let Some((_, contents)) = plan.create.iter_mut().find(|(path, _)| path == file) {
        *contents = updated;
    } else if let Some((_, _, contents)) = plan.edit.iter_mut().find(|(path, _, _)| path == file) {
        *contents = updated;
    } else if base.join(file).is_file() {
        plan.edit.push((file.to_path_buf(), old, updated));
    } else {
        plan.create.push((file.to_path_buf(), updated));
    }
}

/// Check every destination before writing: a new file mustn't exist, and no existing part of
/// its path may be a file; an edited module file must be writable.
fn preflight(base: &Path, plan: &Plan) -> Result<(), MakeError> {
    let crate_dir = base.canonicalize()?;
    let destinations = plan
        .create
        .iter()
        .map(|(path, _)| path)
        .chain(plan.edit.iter().map(|(path, _, _)| path));
    for path in destinations {
        if !resolves_inside(&crate_dir, &base.join(path)) {
            return Err(MakeError::Outside(path.clone()));
        }
    }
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

/// Whether `path` stays under `crate_dir` once symbolic links are followed: its deepest existing
/// ancestor, itself included, is resolved, as a write would resolve it (review major).
fn resolves_inside(crate_dir: &Path, path: &Path) -> bool {
    path.ancestors()
        .find_map(|ancestor| ancestor.canonicalize().ok())
        .is_some_and(|resolved| resolved.starts_with(crate_dir))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> CerebraConfig {
        CerebraConfig {
            root: None,
            use_domains: false,
            use_suffix: false,
            procedure_suffix: "Procedure".into(),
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

    /// Brain's `possibleDomains` in every layout (ADR 0013 D2): the directories under the root
    /// (renamed or nested) that hold a kind directory, sorted; suffixes don't change them.
    #[test]
    fn existing_domains_are_offered_in_every_layout() {
        for (root, directory) in [
            (None, "src"),
            (Some("logic"), "src/logic"),
            (Some("cerebra"), "src/cerebra_app"),
            (Some("app/logic"), "src/app/logic"),
            (Some("./logic/"), "src/logic"),
        ] {
            for suffix in [false, true] {
                let base = scratch("layout-domains");
                for path in [
                    "shipping/queries",
                    "billing/actions",
                    "billing/procedures",
                    "notes",
                    "plain/models",
                ] {
                    std::fs::create_dir_all(base.join(directory).join(path)).unwrap();
                }
                let config = CerebraConfig {
                    root: root.map(ToOwned::to_owned),
                    use_domains: true,
                    use_suffix: suffix,
                    ..config()
                };
                assert_eq!(domains(&base, &config), ["billing", "shipping"], "{root:?}");
                std::fs::remove_dir_all(&base).unwrap();
            }
        }
        let empty = scratch("layout-no-domains");
        assert!(domains(&empty, &config()).is_empty(), "no src/ yet");
        std::fs::remove_dir_all(&empty).unwrap();
    }

    /// Every refusal names what to write instead (ADR 0013 D2).
    #[test]
    fn refusals_say_what_to_write() {
        let message = |error: MakeError| error.to_string();
        assert!(message(MakeError::InvalidName("type".into())).ends_with("such as `my_type`"));
        assert!(message(MakeError::InvalidName("2fa".into())).ends_with("such as `v2fa`"));
        assert!(message(MakeError::InvalidName("a!b".into())).contains("can't hold `!`"));
        assert!(message(MakeError::InvalidName("é".into())).contains("generated names are ASCII"));
        assert!(message(MakeError::InvalidName("__".into())).contains("nothing of it is left"));
        assert_eq!(
            message(MakeError::Shadows("Steps".into())),
            "a procedure named `Steps` would shadow `cerebra::prelude::Steps`, which its file uses: choose another \
             name, such as `StepsProcedure`"
        );
        assert!(message(MakeError::NestedDomain("Billing::Invoices".into())).contains("such as `billing_invoices`"));
        assert!(message(MakeError::NestedDomain("a/b.c\\d".into())).contains("such as `a_b_c_d`"));
        assert_eq!(
            message(MakeError::Suffix {
                variable: "CEREBRA_QUERY_SUFFIX",
                value: "Q!".into()
            }),
            "CEREBRA_QUERY_SUFFIX is `Q!`, which can't end a Rust name: use letters, digits and `_`, such as `Action`"
        );
        let mut config = config();
        config.use_suffix = true;
        for kind in [Kind::Procedure, Kind::Action, Kind::Query] {
            config.procedure_suffix = "P!".into();
            config.action_suffix = "A!".into();
            config.query_suffix = "Q!".into();
            assert!(matches!(names(kind, "x", &config), Err(MakeError::Suffix { .. })));
        }
        config.use_suffix = false;
        assert!(
            names(Kind::Action, "x", &config).is_ok(),
            "an unused suffix isn't checked"
        );
        assert_eq!(
            names(Kind::Procedure, "flow", &config),
            Err(MakeError::Shadows("Flow".into()))
        );
        assert!(names(Kind::Action, "flow", &config).is_ok());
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
            "`1x` isn't a valid Rust name: a Rust name can't start with a digit: put a word first, such as `v1x`"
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
        let unsupported = MakeError::Unsupported {
            file: "src/lib.rs".into(),
            module: "actions".into(),
            reason: "more than once".into(),
        };
        assert_eq!(
            unsupported.to_string(),
            "src/lib.rs declares `actions` more than once, so the generator can't tell where a new file \
             under it belongs; declare it as `pub mod actions;`, or choose another CEREBRA_ROOT"
        );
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

    /// The new file and every module file, after generating `name` as an action under `root`.
    fn generated_with(base: &Path, root: &str, name: &str) -> Result<Vec<(PathBuf, String)>, MakeError> {
        let config = CerebraConfig {
            root: Some(root.into()),
            ..config()
        };
        let request = Request {
            name,
            ..Request::default()
        };
        let generated = generate(base, &config, Kind::Action, &request)?;
        Ok(generated
            .created
            .into_iter()
            .chain(generated.declared)
            .map(|path| {
                let contents = std::fs::read_to_string(base.join(&path)).unwrap();
                (path, contents)
            })
            .collect())
    }

    #[test]
    fn custom_layouts_are_followed() {
        let base = scratch("layouts");
        std::fs::create_dir_all(base.join("src/custom")).unwrap();
        std::fs::create_dir_all(base.join("src/nested")).unwrap();
        std::fs::write(
            base.join("src/lib.rs"),
            "#[path = \"custom/logic_root.rs\"]\npub mod logic;\n\npub mod inline_app {\n    //! Inline.\n}\n\npub mod outer {\n    #[path = \"deep.rs\"]\n    pub mod deep;\n}\n\npub mod nested;\n",
        )
        .unwrap();
        std::fs::write(base.join("src/custom/logic_root.rs"), "//! Logic.\n").unwrap();
        std::fs::create_dir_all(base.join("src/outer")).unwrap();
        std::fs::write(base.join("src/outer/deep.rs"), "").unwrap();
        std::fs::write(base.join("src/nested.rs"), "pub mod app {}\n").unwrap();

        // `#[path]` in a mod-rs file: relative to its directory; the children sit next to it.
        let files = generated_with(&base, "logic", "archive").unwrap();
        assert_eq!(
            files,
            [
                (
                    PathBuf::from("src/custom/actions/mod.rs"),
                    "pub mod archive;\n".to_owned()
                ),
                (
                    PathBuf::from("src/custom/actions/archive.rs"),
                    std::fs::read_to_string(base.join("src/custom/actions/archive.rs")).unwrap()
                ),
                (
                    PathBuf::from("src/custom/logic_root.rs"),
                    "//! Logic.\npub mod actions;\n".to_owned()
                ),
            ]
        );
        // An inline module: the declaration goes in its block, the files under its name.
        let files = generated_with(&base, "inline_app", "notify").unwrap();
        assert_eq!(files[0].0, PathBuf::from("src/inline_app/actions/mod.rs"));
        assert_eq!(files[1].0, PathBuf::from("src/inline_app/actions/notify.rs"));
        assert_eq!(files[2].0, PathBuf::from("src/lib.rs"));
        let lib = &files[2].1;
        assert!(
            lib.contains("pub mod inline_app {\n    //! Inline.\n    pub mod actions;\n}"),
            "{lib}"
        );
        // `#[path]` inside an inline module: relative to the module directory.
        let files = generated_with(&base, "outer/deep", "audit").unwrap();
        assert_eq!(files[0].0, PathBuf::from("src/outer/actions/mod.rs"));
        assert_eq!(
            files[2],
            (PathBuf::from("src/outer/deep.rs"), "pub mod actions;\n".to_owned())
        );
        // An inline module in a non-mod-rs file: under the file's own directory.
        let files = generated_with(&base, "nested/app", "ship").unwrap();
        assert_eq!(files[1].0, PathBuf::from("src/nested/app/actions/ship.rs"));
        assert_eq!(files[2].1, "pub mod app {\n    pub mod actions;\n}\n");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn paths_are_normalized_inside_the_crate() {
        assert_eq!(
            normalized(Path::new("./src/a/../b.rs")),
            Some(PathBuf::from("src/b.rs"))
        );
        assert_eq!(normalized(Path::new("src/../../x.rs")), None);
        assert_eq!(normalized(Path::new("/x.rs")), None);
    }

    #[test]
    fn the_plan_is_read_and_updated_where_it_already_is() {
        let base = scratch("planned");
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/lib.rs"), "old\n").unwrap();
        let mut plan = Plan::default();
        record(&base, &mut plan, Path::new("src/new.rs"), String::new(), "a\n".into());
        record(&base, &mut plan, Path::new("src/lib.rs"), "old\n".into(), "b\n".into());
        assert_eq!(planned(&base, &plan, Path::new("src/new.rs")).unwrap(), "a\n");
        assert_eq!(planned(&base, &plan, Path::new("src/lib.rs")).unwrap(), "b\n");
        record(&base, &mut plan, Path::new("src/new.rs"), "a\n".into(), "c\n".into());
        record(&base, &mut plan, Path::new("src/lib.rs"), "b\n".into(), "d\n".into());
        assert_eq!(plan.create, [(PathBuf::from("src/new.rs"), "c\n".to_owned())]);
        assert_eq!(
            plan.edit,
            [(PathBuf::from("src/lib.rs"), "old\n".to_owned(), "d\n".to_owned())],
            "the original contents are kept for the undo"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Review major: `#[path]` on an inline module sets its directory.
    #[test]
    fn a_relocated_inline_module_is_followed() {
        let base = scratch("relocated-inline");
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/lib.rs"), "#[path = \"relocated\"]\npub mod logic {}\n").unwrap();
        let files = generated_with(&base, "logic", "archive").unwrap();
        assert_eq!(files[0].0, PathBuf::from("src/relocated/actions/mod.rs"));
        assert_eq!(files[1].0, PathBuf::from("src/relocated/actions/archive.rs"));
        let lib = &files[2].1;
        assert_eq!(
            lib,
            "#[path = \"relocated\"]\npub mod logic {\n    pub mod actions;\n}\n"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Review major: a `#[path]` through a symbolic link that leaves the crate is refused before
    /// anything is written, in the crate or outside it.
    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_out_of_the_crate_is_refused() {
        let base = scratch("symlinked");
        let sibling = scratch("sibling");
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(sibling.join("logic.rs"), "//! A sibling checkout.\n").unwrap();
        std::os::unix::fs::symlink(&sibling, base.join("src/shared")).unwrap();
        let lib = "#[path = \"shared/logic.rs\"]\npub mod logic;\n";
        std::fs::write(base.join("src/lib.rs"), lib).unwrap();
        let error = generated_with(&base, "logic", "archive").unwrap_err();
        assert_eq!(error, MakeError::Outside("src/shared/actions/mod.rs".into()));
        assert!(error.to_string().contains("through a symbolic link"), "{error}");
        assert_eq!(
            std::fs::read_to_string(sibling.join("logic.rs")).unwrap(),
            "//! A sibling checkout.\n"
        );
        assert!(!sibling.join("actions").exists());
        assert_eq!(std::fs::read_to_string(base.join("src/lib.rs")).unwrap(), lib);
        std::fs::remove_dir_all(&base).unwrap();
        std::fs::remove_dir_all(&sibling).unwrap();
    }

    #[test]
    fn layouts_that_can_t_be_followed_safely_are_refused() {
        let base = scratch("refused");
        std::fs::create_dir_all(base.join("src")).unwrap();
        let refused = |lib: &str, root: &str| {
            std::fs::write(base.join("src/lib.rs"), lib).unwrap();
            generated_with(&base, root, "notify").unwrap_err().to_string()
        };
        assert!(refused("#[cfg_attr(test, path = \"t.rs\")]\nmod logic;\n", "logic").contains("cfg_attr"));
        assert!(refused("#[path = \"../../elsewhere.rs\"]\nmod logic;\n", "logic").contains("outside the crate"));
        assert!(refused("#[path = \"/abs.rs\"]\nmod logic;\n", "logic").contains("outside the crate"));
        assert!(refused("mod actions {\n    mod notify {}\n}\n", "").contains("inline already"));
        assert!(refused("#[path = \"a\\\\b\"]\nmod logic {}\n", "logic").contains("isn't a plain or raw string"));
        assert!(refused("#[path = \"../..\"]\nmod logic {}\n", "logic").contains("outside the crate"));
        std::fs::write(
            base.join("src/lib.rs"),
            "pub mod actions {\n    #[path = \"./n.rs\"]\n    mod notify;\n}\n",
        )
        .unwrap();
        assert_eq!(
            generated_with(&base, "", "notify"),
            Err(MakeError::Exists("src/actions/n.rs".into()))
        );
        std::fs::remove_dir_all(&base).unwrap();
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
        std::fs::write(
            base.join("src/lib.rs"),
            "#[cfg(unix)]\npub mod procedures;\n#[cfg(not(unix))]\npub mod procedures;\n",
        )
        .unwrap();
        let procedure = Request {
            name: "Checkout",
            ..Request::default()
        };
        assert!(matches!(
            generate(&base, &config(), Kind::Procedure, &procedure),
            Err(MakeError::Unsupported { reason, .. }) if reason.contains("more than once")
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

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 1024,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        })]

        /// Whatever a user types as a name, a domain or a root, what the generators accept is a
        /// plain identifier: no separator, no dot, no drive, nothing a path could climb with
        /// (ADR 0012 D3).
        #[test]
        fn accepted_names_and_segments_are_identifiers(
            name in "\\PC{0,24}|[./\\\\a-zA-Z_ -]{0,16}",
            domain in "\\PC{0,16}|[./\\\\a-z_ -]{0,12}",
            root in "\\PC{0,16}|[./\\\\a-z_ -]{0,16}",
            suffix in proptest::prelude::any::<bool>(),
            domains in proptest::prelude::any::<bool>(),
        ) {
            let plain = |text: &str| {
                !text.is_empty()
                    && text.chars().all(|character| character.is_ascii_alphanumeric() || character == '_')
                    && !text.starts_with(|character: char| character.is_ascii_digit())
            };
            let config = CerebraConfig {
                root: Some(root.clone()),
                use_domains: domains,
                use_suffix: suffix,
                ..config()
            };
            for kind in [Kind::Procedure, Kind::Action, Kind::Query] {
                if let Ok(names) = names(kind, &name, &config) {
                    proptest::prop_assert!(plain(&names.file), "{:?}", names.file);
                    proptest::prop_assert!(plain(&names.item), "{:?}", names.item);
                    proptest::prop_assert!(plain(&names.payload), "{:?}", names.payload);
                }
                if let Ok(segments) = segments(kind, Some(&domain), &config) {
                    for segment in unclashed(segments).0 {
                        proptest::prop_assert!(plain(&segment), "{segment:?}");
                    }
                }
            }
        }
    }
}
