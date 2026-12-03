//! `cerebra:run`: PHP Brain's `RunBrainCommand`, `PropertyInput` and `RunHistory`, from the
//! registry's field schemas (ADR 0007 D4).
//!
//! What the user types is decoded into the target's payload before it is shown: the preview,
//! the result and any error are scrubbed of every sensitive value the typed payload holds, of
//! every value typed into a hidden prompt, and of every field the history marked sensitive. The
//! history never holds one of those values.

use std::path::{Path, PathBuf};

use laravel::console::{Choice, Console};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::registry::{self, Dispatch, FieldInfo, ModelInfo, Runner};
use crate::sensitive::Secrets;

/// What `cerebra:run` shows instead of a sensitive field's value.
pub(crate) const MASK: &str = "********";

/// How many runs the history keeps, newest first.
const HISTORY_LIMIT: usize = 50;

/// A procedure or an action that `cerebra:run` can run.
pub(crate) struct Target {
    pub(crate) path: &'static str,
    pub(crate) name: &'static str,
    pub(crate) kind: Kind,
    pub(crate) fields: Option<&'static [FieldInfo]>,
    pub(crate) sensitive: &'static [&'static str],
    pub(crate) runner: Runner,
}

/// A target's kind, which with its path identifies it: a sync procedure may be named like an
/// action's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Procedure,
    Action,
}

impl Kind {
    const fn label(self) -> &'static str {
        match self {
            Self::Procedure => "procedure",
            Self::Action => "action",
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            Self::Procedure => "PROC",
            Self::Action => "ACTN",
        }
    }
}

/// How a target runs: now, queued (`dispatch`) or started durably (`start`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    Now,
    Queued,
    Durable,
}

impl Mode {
    const fn call(self) -> &'static str {
        match self {
            Self::Now => "run",
            Self::Queued => "dispatch",
            Self::Durable => "start",
        }
    }

    /// Whether a target that is sent as `dispatch` can run in this mode.
    fn allowed(self, dispatch: Option<Dispatch>) -> bool {
        match self {
            Self::Now => true,
            Self::Queued => dispatch == Some(Dispatch::Queued),
            Self::Durable => dispatch == Some(Dispatch::Durable),
        }
    }
}

impl Target {
    /// The target's identity in the picker and the history: its kind and its path.
    pub(crate) fn id(&self) -> String {
        identity(self.kind, self.path)
    }

    fn label(&self) -> String {
        format!("{}  {}", self.kind.tag(), self.name)
    }

    /// The fields that are sensitive: the payload's sensitive keys and the schema's.
    fn sensitive_fields(&self) -> Vec<String> {
        let mut names: Vec<String> = self.sensitive.iter().map(ToString::to_string).collect();
        for field in self.fields.unwrap_or_default() {
            if field.sensitive && !names.iter().any(|name| name == field.name) {
                names.push(field.name.to_owned());
            }
        }
        names
    }
}

fn identity(kind: Kind, path: &str) -> String {
    format!("{}:{path}", kind.label())
}

/// Every registered procedure and action whose payload deserializes, and the identities that
/// are registered twice, which can't be told apart and are left out.
pub(crate) fn targets() -> (Vec<Target>, Vec<String>) {
    let procedures = registry::procedures().into_iter().filter_map(|info| {
        Some(Target {
            path: info.path,
            name: info.name,
            kind: Kind::Procedure,
            fields: (info.fields)(),
            sensitive: (info.sensitive)(),
            runner: (info.runner)()?,
        })
    });
    let actions = registry::actions().into_iter().filter_map(|info| {
        Some(Target {
            path: info.path,
            name: info.name,
            kind: Kind::Action,
            fields: (info.fields)(),
            sensitive: (info.sensitive)(),
            runner: (info.runner)()?,
        })
    });
    let all: Vec<Target> = procedures.chain(actions).collect();
    let ids: Vec<String> = all.iter().map(Target::id).collect();
    let mut ambiguous: Vec<String> = ids
        .iter()
        .filter(|id| ids.iter().filter(|other| other == id).count() > 1)
        .cloned()
        .collect();
    ambiguous.dedup();
    let unique = all
        .into_iter()
        .filter(|target| !ambiguous.contains(&target.id()))
        .collect();
    (unique, ambiguous)
}

/// How a field is asked for, from its Rust type (Brain's `PropertyInput`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input {
    /// `bool`: a yes/no question.
    Bool,
    /// An integer type.
    Integer,
    /// `f32` or `f64`.
    Float,
    /// A string type, `SensitiveString` included.
    Text,
    /// Anything else: JSON when the answer parses as JSON, else the text as a string.
    Auto,
}

/// The input kind of a type as written, such as `Option < Sensitive < u32 > >`.
pub(crate) fn input(ty: &str) -> Input {
    let mut ty: String = ty.chars().filter(|character| !character.is_whitespace()).collect();
    for wrapper in ["Option<", "Sensitive<", "cerebra::Sensitive<", "Box<"] {
        while let Some(inner) = ty.strip_prefix(wrapper).and_then(|inner| inner.strip_suffix('>')) {
            ty = inner.to_owned();
        }
    }
    let last = ty.rsplit("::").next().unwrap_or(&ty);
    match last {
        "bool" => Input::Bool,
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" => {
            Input::Integer
        }
        "f32" | "f64" => Input::Float,
        "String" | "&str" | "&'staticstr" | "str" | "SensitiveString" | "Cow<'static,str>" => Input::Text,
        _ => Input::Auto,
    }
}

/// The value typed for a field of `kind`, or why it isn't one.
pub(crate) fn parse(kind: Input, text: &str) -> Result<Value, &'static str> {
    match kind {
        Input::Integer => text
            .trim()
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| text.trim().parse::<u64>().map(Value::from))
            .map_err(|_| "Enter a whole number."),
        Input::Float => text
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .ok_or("Enter a number."),
        // Strict: an answer that is neither yes nor no is asked again, never read as `false`.
        Input::Bool => match text.trim().to_lowercase().as_str() {
            "true" | "yes" | "y" | "1" | "on" => Ok(Value::Bool(true)),
            "false" | "no" | "n" | "0" | "off" => Ok(Value::Bool(false)),
            _ => Err("Enter yes or no."),
        },
        Input::Text => Ok(Value::String(text.to_owned())),
        Input::Auto => Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))),
    }
}

/// A value as a table shows it: a string as is, anything else as JSON (Brain's `formatValue`).
pub(crate) fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// What to keep private in a run: the typed payload's secrets, every value typed for a
/// sensitive field, and the fields that are sensitive now or were when the run was recorded.
#[derive(Clone, Default)]
pub(crate) struct Private {
    pub(crate) secrets: Secrets,
    pub(crate) fields: Vec<String>,
}

impl Private {
    /// Add the value of every sensitive field of `input`, as typed.
    pub(crate) fn typed(&mut self, input: &Value) {
        if let Value::Object(values) = input {
            for name in &self.fields {
                if let Some(value) = values.get(name) {
                    self.secrets.record(shown(value));
                }
            }
        }
    }

    /// `text` with every private value replaced (Brain's F10).
    pub(crate) fn redact(&self, text: &str) -> String {
        self.secrets.redact(text)
    }

    /// A payload's rows, its sensitive fields masked and any private value redacted (F7, F9).
    pub(crate) fn rows(&self, payload: &Value) -> Vec<[String; 2]> {
        match payload {
            Value::Object(fields) => fields
                .iter()
                .map(|(name, value)| {
                    let value = if self.fields.contains(name) {
                        MASK.to_owned()
                    } else {
                        self.redact(&shown(value))
                    };
                    [name.clone(), value]
                })
                .collect(),
            Value::Null => Vec::new(),
            other => vec![["payload".to_owned(), self.redact(&shown(other))]],
        }
    }

    /// What the history may keep of `input`: it without the sensitive fields, unless what is
    /// left still holds a private value, which then isn't stored (`None`).
    pub(crate) fn storable(&self, input: &Value) -> Option<Value> {
        let kept = match input {
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .filter(|(name, _)| !self.fields.contains(name))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
            ),
            other => other.clone(),
        };
        (!self.holds_secret(&kept)).then_some(kept)
    }

    /// Whether `value` holds a private value: checked on the decoded JSON, key by key and
    /// scalar by scalar, so a secret that JSON escapes (a `"` in it) is still found. A secret
    /// that couldn't be collected (`WITHHELD`) counts as found: secrecy can't be established.
    pub(crate) fn holds_secret(&self, value: &Value) -> bool {
        let shows = |text: &str| self.redact(text) != text;
        match value {
            Value::String(text) => shows(text),
            Value::Array(items) => items.iter().any(|item| self.holds_secret(item)),
            Value::Object(fields) => fields.iter().any(|(key, item)| shows(key) || self.holds_secret(item)),
            other => shows(&other.to_string()),
        }
    }
}

/// One run in the history. Sensitive values are never written: their fields' names are kept,
/// so a rerun asks for them again. A payload that would still hold one isn't written at all
/// (`withheld`), and a rerun asks for the whole payload again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) target: String,
    pub(crate) kind: Kind,
    pub(crate) mode: Mode,
    pub(crate) payload: Value,
    #[serde(default)]
    pub(crate) sensitive: Vec<String>,
    #[serde(default)]
    pub(crate) withheld: bool,
    pub(crate) timestamp: String,
}

/// `storage/cerebra/history.json` (Brain's `RunHistory`).
pub(crate) struct History {
    path: PathBuf,
}

impl History {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub(crate) fn default_path() -> PathBuf {
        laravel::config().app.storage_path("cerebra/history.json")
    }

    /// The runs, newest first; none when the file is missing or unreadable.
    pub(crate) fn all(&self) -> Vec<Entry> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Add a run, keeping the newest [`HISTORY_LIMIT`]. The directory gets a `.gitignore`, so
    /// the history isn't committed.
    pub(crate) fn record(&self, entry: Entry) -> std::io::Result<()> {
        let mut entries = self.all();
        entries.insert(0, entry);
        entries.truncate(HISTORY_LIMIT);
        let directory = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(directory)?;
        let ignore = directory.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(ignore, "*\n!.gitignore\n")?;
        }
        let text = serde_json::to_string_pretty(&entries).map_err(std::io::Error::other)?;
        write_private(&self.path, text.as_bytes())
    }
}

/// Write `contents` to `path` readable by its owner only (0600 on Unix), and atomically: a
/// temporary file next to it is renamed over it, so a crash never leaves half a history, and
/// the history is never readable by others, even for a moment (audit I5).
fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;

    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(contents)?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)
}

/// A payload as asked for: the input, and what of it is private.
struct Collected {
    input: Value,
    private: Private,
}

/// `cerebra:run`.
pub(crate) async fn run(console: &mut Console, rerun: bool) -> laravel::Result<u8> {
    let (targets, ambiguous) = targets();
    for id in &ambiguous {
        console.warn(format!("`{id}` is registered twice, so it can't be run from here."));
    }
    if rerun {
        return run_again(console, &targets).await;
    }
    if targets.is_empty() {
        console.warn("No procedures or actions found that cerebra:run can build a payload for.");
        return Ok(1);
    }
    let choices: Vec<Choice<String>> = targets
        .iter()
        .map(|target| Choice::new(target.id(), target.label()).hint(target.path))
        .collect();
    let id = console.choice("What do you want to run?", choices).searchable().await?;
    let target = targets
        .iter()
        .find(|target| target.id() == id)
        .ok_or(laravel::Error::msg("the chosen target is gone"))?;
    let mode = mode(console, &target.runner).await?;
    let collected = collect(console, target).await?;
    execute(console, target, mode, collected).await
}

/// Run now, or send it where it can be: queued, or started as a durable run.
async fn mode(console: &mut Console, runner: &Runner) -> laravel::Result<Mode> {
    let Some(dispatch) = runner.dispatch() else {
        return Ok(Mode::Now);
    };
    let (mode, value, label) = match dispatch {
        Dispatch::Queued => (Mode::Queued, "queued", "Queued (dispatch)"),
        Dispatch::Durable => (Mode::Durable, "durable", "Durable (start)"),
    };
    let choices = vec![
        Choice::new("now".to_owned(), "Now (run)"),
        Choice::new(value.to_owned(), label),
    ];
    let answer = console.choice("How should it run?", choices).await?;
    Ok(if answer == "now" { Mode::Now } else { mode })
}

/// Ask for the payload: field by field when the schema is known, else as JSON, without echo,
/// since the payload's secrets can't be told apart from the rest of it.
async fn collect(console: &mut Console, target: &Target) -> laravel::Result<Collected> {
    let mut private = Private {
        fields: target.sensitive_fields(),
        ..Private::default()
    };
    let Some(fields) = target.fields else {
        let input = ask_json(console).await?;
        return Ok(Collected { input, private });
    };
    let mut payload = Map::new();
    let (optional, required): (Vec<&FieldInfo>, Vec<&FieldInfo>) = fields.iter().partition(|field| field.optional);
    if !required.is_empty() {
        console.info("Required fields:");
    }
    for field in required {
        if let Some(value) = ask(console, field).await? {
            payload.insert(field.name.to_owned(), value);
        }
    }
    if !optional.is_empty() && console.confirm("Fill optional fields?").default(false).await? {
        for field in optional {
            if let Some(value) = ask(console, field).await? {
                payload.insert(field.name.to_owned(), value);
            }
        }
    }
    let input = Value::Object(payload);
    private.typed(&input);
    Ok(Collected { input, private })
}

/// The whole payload as JSON, without echo.
async fn ask_json(console: &mut Console) -> laravel::Result<Value> {
    let text = console
        .password("Payload (JSON)")
        .default("null")
        .validate(|text: &String| serde_json::from_str::<Value>(text).map(drop).map_err(|_| "Enter JSON."))
        .await?;
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Ask for one field: hidden input for a sensitive field, a yes/no question for a required
/// `bool`, a three-way choice for an optional one, text otherwise. An optional field left empty
/// (or left out) isn't sent, so it keeps its `None` or serde default.
async fn ask(console: &mut Console, field: &FieldInfo) -> laravel::Result<Option<Value>> {
    // A sensitive field is never searched: the term and the keys would be shown. The derive
    // refuses the combination; a hand-built `FieldInfo` gets the hidden prompt below.
    if let Some(model) = field.model.filter(|_| !field.sensitive) {
        return pick(console, field, model).await;
    }
    let kind = input(field.ty);
    if kind == Input::Bool && !field.sensitive {
        if !field.optional {
            return Ok(Some(Value::Bool(console.confirm(field.name).default(false).await?)));
        }
        let choices = vec![
            Choice::new("omit".to_owned(), "Leave it out"),
            Choice::new("true".to_owned(), "Yes"),
            Choice::new("false".to_owned(), "No"),
        ];
        let answer = console.choice(field.name, choices).default("omit").await?;
        return Ok((answer != "omit").then(|| Value::Bool(answer == "true")));
    }
    let validate = move |text: &String| {
        if text.is_empty() {
            return Ok(());
        }
        parse(kind, text).map(drop)
    };
    // A field of another type, such as a struct, may hold a secret of its own
    // (`credentials: Credentials` with a `SensitiveString` inside): it is entered without echo
    // too, as a payload without a schema is.
    let text = if field.sensitive || kind == Input::Auto {
        let label = if kind == Input::Auto {
            format!("{} (JSON or text)", field.name)
        } else {
            field.name.to_owned()
        };
        console
            .password(label)
            .required(!field.optional)
            .validate(validate)
            .await?
    } else {
        console
            .ask(field.name)
            .required(!field.optional)
            .validate(validate)
            .await?
    };
    if text.is_empty() && field.optional {
        return Ok(None);
    }
    Ok(Some(parse(kind, &text).unwrap_or(Value::String(text))))
}

/// A model's key, picked by searching its table: Brain's `promptModel`. Laravel's console has
/// no live search, so it asks for a term, then offers the rows found, or another search
/// (ADR 0009 D3). An optional field left empty isn't sent.
async fn pick(console: &mut Console, field: &FieldInfo, model: ModelInfo) -> laravel::Result<Option<Value>> {
    let label = format!("{} ({})", field.name, model.name);
    loop {
        let term = console
            .ask(format!("{label}: search"))
            .required(!field.optional)
            .await?;
        if term.is_empty() {
            return Ok(None);
        }
        let found = (model.search)(term).await?;
        if found.is_empty() {
            console.warn("Nothing matches; search again.");
            continue;
        }
        let mut choices: Vec<Choice> = found
            .iter()
            .enumerate()
            .map(|(index, row)| Choice::new(index.to_string(), row.label.clone()))
            .collect();
        choices.push(Choice::new(AGAIN.to_owned(), "Search again"));
        let answer = console.choice(label.clone(), choices).await?;
        if let Some(row) = answer.parse::<usize>().ok().and_then(|index| found.get(index)) {
            return Ok(Some(row.key.clone()));
        }
    }
}

/// The choice that searches again.
const AGAIN: &str = "again";

/// Decode, preview, confirm, run, record and show the result.
async fn execute(console: &mut Console, target: &Target, mode: Mode, collected: Collected) -> laravel::Result<u8> {
    let Collected { input, mut private } = collected;
    // Decode first: the preview shows the typed payload, scrubbed of its own secrets.
    let inspection = match target.runner.inspect(input.clone()) {
        Ok(inspection) => inspection,
        Err(error) => {
            console.error(private.redact(&error.to_string()));
            return Ok(1);
        }
    };
    private.secrets.merge(&inspection.secrets);
    let preview = private.rows(&inspection.snapshot);
    if !preview.is_empty() {
        console.table(["Field", "Value"], preview);
    }
    console.info(format!("{}::{}(..)", target.name, mode.call()));
    if !console.confirm("Execute?").default(true).await? {
        console.info("Cancelled.");
        return Ok(0);
    }
    let outcome = if mode == Mode::Now {
        target.runner.run(input.clone()).await.map(Ok)
    } else {
        target.runner.send(input.clone()).await.map(Err)
    };
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            console.error(private.redact(&error.to_string()));
            return Ok(1);
        }
    };
    let stored = private.storable(&input);
    let entry = Entry {
        target: target.path.to_owned(),
        kind: target.kind,
        mode,
        withheld: stored.is_none(),
        payload: stored.unwrap_or(Value::Null),
        sensitive: private.fields.clone(),
        timestamp: laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
    };
    // The run happened: a history that can't be written is a warning, not a failure.
    if let Err(error) = History::new(History::default_path()).record(entry) {
        console.warn(format!("The run history couldn't be saved: {error}"));
    }
    match outcome {
        Ok(result) => {
            let rows = private.rows(&result);
            if !rows.is_empty() {
                console.table(["Field", "Value"], rows);
            }
            console.success("Done.");
        }
        Err(id) => console.success(format!("Sent: {id}")),
    }
    Ok(0)
}

/// `cerebra:run --rerun`: pick a run from the history, enter its sensitive values (or its
/// withheld payload) again, and run it the way it was run. The fields it recorded as sensitive
/// stay sensitive, even if the target's type changed since.
async fn run_again(console: &mut Console, targets: &[Target]) -> laravel::Result<u8> {
    let entries = History::new(History::default_path()).all();
    if entries.is_empty() {
        console.warn("No previous runs found.");
        return Ok(0);
    }
    let choices: Vec<Choice<String>> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let name = entry.target.rsplit("::").next().unwrap_or(&entry.target);
            let label = format!(
                "{}  {name} ({}) — {}",
                entry.kind.tag(),
                entry.mode.call(),
                entry.timestamp
            );
            Choice::new(index.to_string(), label)
        })
        .collect();
    let index = console.choice("Select a previous run:", choices).searchable().await?;
    let entry = index
        .parse::<usize>()
        .ok()
        .and_then(|index| entries.get(index))
        .ok_or(laravel::Error::msg("the chosen run is gone"))?;
    let id = identity(entry.kind, &entry.target);
    let Some(target) = targets.iter().find(|target| target.id() == id) else {
        console.error(format!(
            "`{}` isn't a registered {} any more, or is registered twice.",
            entry.target,
            entry.kind.label()
        ));
        return Ok(1);
    };
    if !entry.mode.allowed(target.runner.dispatch()) {
        console.error(format!(
            "`{}` was recorded with `{}`, which it can't do any more.",
            entry.target,
            entry.mode.call()
        ));
        return Ok(1);
    }
    let mut private = Private {
        fields: target.sensitive_fields(),
        ..Private::default()
    };
    for name in &entry.sensitive {
        if !private.fields.contains(name) {
            private.fields.push(name.clone());
        }
    }
    let payload = if entry.withheld {
        console.info("This run's payload wasn't stored: enter it again.");
        ask_json(console).await?
    } else {
        let mut payload = entry.payload.clone();
        if let Value::Object(fields) = &mut payload
            && !entry.sensitive.is_empty()
        {
            console.info("Sensitive fields (enter them again):");
            for name in &entry.sensitive {
                let value = console.password(name.as_str()).required(true).await?;
                let kind = target
                    .fields
                    .unwrap_or_default()
                    .iter()
                    .find(|field| field.name == name)
                    .map_or(Input::Text, |field| input(field.ty));
                fields.insert(name.clone(), parse(kind, &value).unwrap_or(Value::String(value)));
            }
        }
        payload
    };
    private.typed(&payload);
    execute(
        console,
        target,
        entry.mode,
        Collected {
            input: payload,
            private,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn inputs_follow_the_type() {
        for (ty, expected) in [
            ("bool", Input::Bool),
            ("Option < bool >", Input::Bool),
            ("u32", Input::Integer),
            ("Option < Sensitive < i64 > >", Input::Integer),
            ("cerebra :: Sensitive < usize >", Input::Integer),
            ("f64", Input::Float),
            ("String", Input::Text),
            ("& 'static str", Input::Text),
            ("cerebra :: SensitiveString", Input::Text),
            ("Box < str >", Input::Text),
            ("Vec < String >", Input::Auto),
            ("Plan", Input::Auto),
        ] {
            assert_eq!(input(ty), expected, "{ty}");
        }
    }

    #[allow(
        clippy::cognitive_complexity,
        reason = "one assertion per case: each `assert!` expands to a branch"
    )]
    #[test]
    fn answers_parse_by_input() {
        assert_eq!(parse(Input::Integer, " 42 "), Ok(json!(42)));
        assert_eq!(parse(Input::Integer, "18446744073709551615"), Ok(json!(u64::MAX)));
        assert_eq!(parse(Input::Integer, "4.2"), Err("Enter a whole number."));
        assert_eq!(parse(Input::Float, "4.5"), Ok(json!(4.5)));
        assert_eq!(parse(Input::Float, "NaN"), Err("Enter a number."));
        assert_eq!(parse(Input::Float, "x"), Err("Enter a number."));
        assert_eq!(parse(Input::Bool, "yes"), Ok(json!(true)));
        assert_eq!(parse(Input::Bool, " Yes "), Ok(json!(true)));
        assert_eq!(parse(Input::Bool, "TRUE"), Ok(json!(true)));
        assert_eq!(parse(Input::Bool, "no"), Ok(json!(false)));
        assert_eq!(parse(Input::Bool, "Off"), Ok(json!(false)));
        assert_eq!(parse(Input::Bool, "maybe"), Err("Enter yes or no."));
        assert_eq!(parse(Input::Bool, ""), Err("Enter yes or no."));
        // Integers: no exponent, no other digits, nothing beyond `u64`.
        assert_eq!(parse(Input::Integer, "+5"), Ok(json!(5)));
        assert_eq!(parse(Input::Integer, "-0"), Ok(json!(0)));
        assert_eq!(parse(Input::Integer, "1e3"), Err("Enter a whole number."));
        assert_eq!(parse(Input::Integer, "0x10"), Err("Enter a whole number."));
        assert_eq!(parse(Input::Integer, "\u{664}\u{662}"), Err("Enter a whole number."));
        assert_eq!(
            parse(Input::Integer, "18446744073709551616"),
            Err("Enter a whole number.")
        );
        assert_eq!(
            parse(Input::Integer, "-9223372036854775809"),
            Err("Enter a whole number.")
        );
        // Floats: finite only.
        assert_eq!(parse(Input::Float, "inf"), Err("Enter a number."));
        assert_eq!(parse(Input::Float, "1e400"), Err("Enter a number."));
        assert_eq!(parse(Input::Float, "1e3"), Ok(json!(1000.0)));
        assert_eq!(parse(Input::Text, "42"), Ok(json!("42")));
        assert_eq!(parse(Input::Auto, "[1, 2]"), Ok(json!([1, 2])));
        assert_eq!(parse(Input::Auto, "monthly"), Ok(json!("monthly")));
    }

    fn keeping(fields: &[&str], input: &Value) -> Private {
        let mut private = Private {
            fields: fields.iter().map(ToString::to_string).collect(),
            ..Private::default()
        };
        private.typed(input);
        private
    }

    #[test]
    fn previews_mask_fields_and_redact_values() {
        let input = json!({ "email": "a@b.c", "token": "tok-1", "age": 3, "pin": 9 });
        let private = keeping(&["token", "pin"], &input);
        let shown = json!({ "email": "a@b.c", "token": "[redacted]", "age": 3, "pin": 9, "note": "was tok-1" });
        assert_eq!(
            private.rows(&shown),
            [
                ["email".to_owned(), "a@b.c".to_owned()],
                ["token".to_owned(), MASK.to_owned()],
                ["age".to_owned(), "3".to_owned()],
                ["pin".to_owned(), MASK.to_owned()],
                ["note".to_owned(), "was [redacted]".to_owned()],
            ]
        );
        assert_eq!(private.rows(&json!(null)), Vec::<[String; 2]>::new());
        assert_eq!(
            private.rows(&json!("tok-1")),
            [["payload".to_owned(), "[redacted]".to_owned()]]
        );
        assert_eq!(private.redact("bad tok-1 for a@b.c"), "bad [redacted] for a@b.c");
        assert_eq!(
            keeping(&["token"], &json!("tok-1")).redact("tok-1"),
            "tok-1",
            "not an object"
        );
    }

    #[test]
    fn the_history_keeps_only_what_holds_no_secret() {
        let input = json!({ "email": "a@b.c", "token": "tok-1" });
        let private = keeping(&["token"], &input);
        assert_eq!(private.storable(&input), Some(json!({ "email": "a@b.c" })));
        let copied = json!({ "email": "a@b.c", "token": "tok-1", "note": "tok-1" });
        assert_eq!(private.storable(&copied), None, "the value appears elsewhere");
        let mut typed = Private::default();
        typed.secrets.record("hunter2".to_owned());
        assert_eq!(typed.storable(&json!({ "Login": { "token": "hunter2" } })), None);
        assert_eq!(typed.storable(&json!(null)), Some(json!(null)));
        // Codex's Phase 7 blocker: a secret that JSON escapes is found in the decoded value.
        let mut escaped = Private::default();
        escaped.secrets.record(r#"synthetic"secret"#.to_owned());
        assert_eq!(
            escaped.storable(&json!({ "Login": { "token": r#"synthetic"secret"# } })),
            None
        );
        assert_eq!(escaped.storable(&json!([r#"synthetic"secret"#])), None);
        assert_eq!(escaped.storable(&json!({ r#"synthetic"secret"#: 1 })), None, "a key");
        let mut number = Private::default();
        number.secrets.record("4242".to_owned());
        assert_eq!(number.storable(&json!({ "pin": 4242 })), None, "a number");
        assert_eq!(
            number.storable(&json!({ "pin": 1, "ok": true })),
            Some(json!({ "pin": 1, "ok": true }))
        );
        let mut incomplete = Private::default();
        incomplete.secrets.mark_incomplete();
        assert_eq!(
            incomplete.storable(&json!({ "a": "b" })),
            None,
            "secrecy can't be established"
        );
    }

    #[test]
    fn modes_match_the_runner() {
        assert!(Mode::Now.allowed(None));
        assert!(Mode::Queued.allowed(Some(Dispatch::Queued)));
        assert!(!Mode::Queued.allowed(Some(Dispatch::Durable)));
        assert!(Mode::Durable.allowed(Some(Dispatch::Durable)));
        assert!(!Mode::Durable.allowed(None));
        assert_eq!(
            [Mode::Now.call(), Mode::Queued.call(), Mode::Durable.call()],
            ["run", "dispatch", "start"]
        );
    }

    #[test]
    fn targets_are_identified_by_kind_and_path() {
        static FIELDS: [FieldInfo; 2] = [
            FieldInfo {
                name: "pin",
                ty: "u32",
                sensitive: true,
                optional: false,
                model: None,
            },
            FieldInfo {
                name: "token",
                ty: "String",
                sensitive: true,
                optional: false,
                model: None,
            },
        ];
        let target = Target {
            path: "app::x",
            name: "x",
            kind: Kind::Action,
            fields: Some(&FIELDS),
            sensitive: &["token"],
            runner: crate::runnable::tests_runner(),
        };
        assert_eq!(target.sensitive_fields(), ["token", "pin"]);
        assert_eq!(target.label(), "ACTN  x");
        assert_eq!(target.id(), "action:app::x");
        assert_eq!(identity(Kind::Procedure, "app::x"), "procedure:app::x");
        assert_eq!(Kind::Procedure.tag(), "PROC");
    }

    #[test]
    fn the_history_keeps_the_newest_runs() {
        let directory = std::env::temp_dir().join(format!("cerebra-history-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let history = History::new(directory.join("cerebra/history.json"));
        assert_eq!(history.all(), []);
        let entry = |index: usize| Entry {
            target: format!("app::t{index}"),
            kind: Kind::Action,
            mode: Mode::Now,
            payload: json!(null),
            sensitive: Vec::new(),
            withheld: false,
            timestamp: String::new(),
        };
        for index in 0..=HISTORY_LIMIT {
            history.record(entry(index)).unwrap();
        }
        let all = history.all();
        assert_eq!(all.len(), HISTORY_LIMIT);
        assert_eq!(all[0].target, format!("app::t{HISTORY_LIMIT}"), "newest first");
        // Owner-only, after the first write and after overwrites, with no temporary file left.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(directory.join("cerebra/history.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let left: Vec<_> = std::fs::read_dir(directory.join("cerebra"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left.len(), 2, "history.json and .gitignore: {left:?}");
        std::fs::write(directory.join("cerebra/history.json"), "not json").unwrap();
        assert_eq!(history.all(), [], "unreadable");
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(super::super::width(Some("120")), 120);
        assert_eq!(super::super::width(Some("10")), 80, "too narrow");
        assert_eq!(super::super::width(Some("wide")), 80);
        assert_eq!(super::super::width(None), 80);
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 512,
            failure_persistence: None,
            ..proptest::test_runner::Config::default()
        })]

        /// What `cerebra:run` reads from a typed answer is the value typed (ADR 0012 D4):
        /// integers and finite floats round-trip, text is kept as typed, and `parse` never
        /// panics on any input.
        #[test]
        fn typed_answers_round_trip(
            signed in proptest::prelude::any::<i64>(),
            unsigned in proptest::prelude::any::<u64>(),
            float in proptest::prelude::any::<f64>(),
            text in "\\PC{0,32}",
        ) {
            proptest::prop_assert_eq!(parse(Input::Integer, &signed.to_string()), Ok(json!(signed)));
            proptest::prop_assert_eq!(parse(Input::Integer, &format!(" {unsigned}\t")), Ok(json!(unsigned)));
            let parsed = parse(Input::Float, &float.to_string());
            if float.is_finite() {
                proptest::prop_assert_eq!(parsed.ok().and_then(|value| value.as_f64()), Some(float));
            } else {
                proptest::prop_assert_eq!(parsed, Err("Enter a number."));
            }
            proptest::prop_assert_eq!(parse(Input::Text, &text), Ok(Value::String(text.clone())));
            for kind in [Input::Bool, Input::Integer, Input::Float, Input::Auto] {
                let _ = parse(kind, &text);
            }
        }
    }
}
