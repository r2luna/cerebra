//! The compile-time registry behind `cerebra:show` and `cerebra:run`.
//!
//! `#[cerebra::action]`, `#[cerebra::procedure]` and `#[cerebra::query]` submit an entry for
//! each item with [`inventory`], the mechanism Laravel's own discovery uses (ADR 0001, Q1).
//! Entries are built by the macros; their fields are public so tools can read them.

use std::fmt;

pub use crate::runnable::{Dispatch, Runner};
use crate::{Procedure, StepKind};

/// A `#[cerebra::action]` function.
#[derive(Debug)]
pub struct ActionInfo {
    /// The function's name.
    pub name: &'static str,
    /// Its full path, which is also its step name.
    pub path: &'static str,
    /// The payload's type name.
    pub payload: fn() -> &'static str,
    /// The payload's sensitive fields (`cerebra::Payload::sensitive_keys`).
    pub sensitive: fn() -> &'static [&'static str],
    /// Whether the action declares `run_if`.
    pub conditional: bool,
    /// For a queued action, its job's name and its own queue, if any (ADR 0004).
    pub queued: Option<QueuedInfo>,
    /// The types of the parameters it resolves from the application.
    pub services: &'static [&'static str],
    /// The payload's fields, for `cerebra:run` (ADR 0007).
    pub fields: fn() -> Option<&'static [FieldInfo]>,
    /// How `cerebra:run` runs it, when the payload deserializes.
    pub runner: fn() -> Option<Runner>,
}

/// A `#[cerebra::procedure]` struct.
#[derive(Debug)]
pub struct ProcedureInfo {
    /// The struct's name.
    pub name: &'static str,
    /// Its stable name: the module path, or `name = ".."`.
    pub path: &'static str,
    /// The module it is defined in, which `cerebra:show` reads its domain from.
    pub module: &'static str,
    /// The payload's type name.
    pub payload: fn() -> &'static str,
    /// The payload's sensitive fields, which every step inherits.
    pub sensitive: fn() -> &'static [&'static str],
    /// Its steps, in order.
    pub steps: fn() -> Vec<StepInfo>,
    /// Its queue, the fallback for its queued actions.
    pub queue: Option<&'static str>,
    /// With `#[cerebra::procedure(queued)]`, the name of the job `dispatch` sends.
    pub job: Option<&'static str>,
    /// With `#[cerebra::procedure(durable)]`: `start` runs it as a Laravel workflow named `path`,
    /// Brain's `$chain = true` (ADR 0005).
    pub durable: bool,
    /// The payload's fields, for `cerebra:run` (ADR 0007).
    pub fields: fn() -> Option<&'static [FieldInfo]>,
    /// How `cerebra:run` runs it, when the payload deserializes.
    pub runner: fn() -> Option<Runner>,
}

/// How a queued action is queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuedInfo {
    /// The job's name, which the queue stores and the worker finds it by.
    pub job: &'static str,
    /// The action's connection, or `None` for the default connection.
    pub connection: Option<&'static str>,
    /// The action's own queue; without one, the procedure's queue is used.
    pub queue: Option<&'static str>,
}

/// A `#[cerebra::query]` function.
#[derive(Debug)]
pub struct QueryInfo {
    /// The function's name.
    pub name: &'static str,
    /// Its full path.
    pub path: &'static str,
    /// Its parameters, as `(name, type)`.
    pub arguments: &'static [(&'static str, &'static str)],
    /// Its return type.
    pub output: &'static str,
}

/// One field of a payload, as `cerebra:run` prompts for it (ADR 0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldInfo {
    /// The field's name as serde reads it (`rename`, `rename_all` applied).
    pub name: &'static str,
    /// Its Rust type, as written, such as `Option < u32 >`.
    pub ty: &'static str,
    /// Whether it is sensitive: prompted without echo, masked, and never stored in history.
    pub sensitive: bool,
    /// Whether it may be left out: an `Option<..>` or a `#[serde(default)]` field.
    pub optional: bool,
    /// The model whose key it holds, `#[payload(model = User)]`: `cerebra:run` picks it by
    /// searching the model's table (ADR 0009 D3).
    pub model: Option<ModelInfo>,
}

pub use crate::search::Found;

/// A model a payload field holds the key of.
#[derive(Clone, Copy)]
pub struct ModelInfo {
    /// The model's type, as written.
    pub name: &'static str,
    /// Search its table for a term, as `cerebra:run` does.
    pub search: fn(String) -> crate::BoxFuture<'static, laravel::Result<Vec<Found>>>,
}

impl fmt::Debug for ModelInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelInfo")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Two fields name the same model when its type is written the same: the search is a function
/// of the type.
impl PartialEq for ModelInfo {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for ModelInfo {}

/// One step of a registered procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepInfo {
    /// The step's name.
    pub name: &'static str,
    /// Action or nested procedure.
    pub kind: StepKind,
    /// Whether the step has a `run_if`.
    pub conditional: bool,
}

inventory::collect!(ActionInfo);
inventory::collect!(ProcedureInfo);
inventory::collect!(QueryInfo);

/// Every registered action, sorted by path.
#[must_use]
pub fn actions() -> Vec<&'static ActionInfo> {
    sorted(inventory::iter::<ActionInfo>.into_iter().collect(), |info| info.path)
}

/// Every registered procedure, sorted by path.
#[must_use]
pub fn procedures() -> Vec<&'static ProcedureInfo> {
    sorted(inventory::iter::<ProcedureInfo>.into_iter().collect(), |info| info.path)
}

/// Every registered query, sorted by path.
#[must_use]
pub fn queries() -> Vec<&'static QueryInfo> {
    sorted(inventory::iter::<QueryInfo>.into_iter().collect(), |info| info.path)
}

fn sorted<T>(mut items: Vec<&'static T>, key: fn(&T) -> &'static str) -> Vec<&'static T> {
    items.sort_by_key(|item| key(item));
    items
}

/// The steps of `W`, described for the registry.
#[doc(hidden)]
#[must_use]
pub fn __steps<W: Procedure>() -> Vec<StepInfo> {
    W::steps()
        .iter()
        .map(|step| StepInfo {
            name: step.name(),
            kind: step.kind(),
            conditional: step.is_conditional(),
        })
        .collect()
}
