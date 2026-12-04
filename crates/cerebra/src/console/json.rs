//! `cerebra:show --json`: the whole registry as JSON, for tools and coding agents (ADR 0012
//! D10). The format is versioned by its `schema` field and documented in `docs/ai/reference.md`
//! ("`cerebra:show --json`"): a new field is added within a version; a field removed, renamed
//! or changed in meaning takes a new version.

use serde_json::{Value, json};

use super::show::{ItemKind, domain_of, group_of};
use crate::StepKind;
use crate::registry::{self, FieldInfo, StepInfo};

/// The schema the output follows.
pub(crate) const SCHEMA: &str = "cerebra.registry/1";

/// The module of an item at `path`: the path without its last segment.
fn module_of(path: &str) -> &str {
    path.rsplit_once("::").map_or("", |(module, _)| module)
}

/// Every registered procedure, action and query, sorted by path, each with its domain and group
/// as `cerebra:show` finds them under `root` (`CEREBRA_ROOT`, ADR 0013 D3).
pub(crate) fn registry(root: Option<&str>) -> Value {
    json!({
        "schema": SCHEMA,
        "procedures": registry::procedures().into_iter().map(|procedure| json!({
            "name": procedure.name,
            "path": procedure.path,
            "module": procedure.module,
            "domain": domain_of(procedure.module, ItemKind::Procedure, root),
            "group": group_of(procedure.module, ItemKind::Procedure, procedure.name),
            "payload": (procedure.payload)(),
            "sensitive": (procedure.sensitive)(),
            "fields": fields((procedure.fields)()),
            "steps": (procedure.steps)().iter().map(step).collect::<Vec<_>>(),
            "durable": procedure.durable,
            "queued": procedure.job.is_some(),
            "job": procedure.job,
            "queue": procedure.queue,
        })).collect::<Vec<_>>(),
        "actions": registry::actions().into_iter().map(|action| json!({
            "name": action.name,
            "path": action.path,
            "module": module_of(action.path),
            "domain": domain_of(module_of(action.path), ItemKind::Action, root),
            "group": group_of(module_of(action.path), ItemKind::Action, action.name),
            "payload": (action.payload)(),
            "sensitive": (action.sensitive)(),
            "fields": fields((action.fields)()),
            "conditional": action.conditional,
            "queued": action.queued.map(|queued| json!({
                "job": queued.job,
                "connection": queued.connection,
                "queue": queued.queue,
            })),
            "services": action.services,
        })).collect::<Vec<_>>(),
        "queries": registry::queries().into_iter().map(|query| json!({
            "name": query.name,
            "path": query.path,
            "module": module_of(query.path),
            "domain": domain_of(module_of(query.path), ItemKind::Query, root),
            "group": group_of(module_of(query.path), ItemKind::Query, query.name),
            "arguments": query.arguments.iter().map(|(name, ty)| json!({ "name": name, "type": ty })).collect::<Vec<_>>(),
            "output": query.output,
        })).collect::<Vec<_>>(),
    })
}

/// One step: its name (an action's path, or a nested procedure's stable name), its kind, and
/// whether it has a `run_if`.
fn step(step: &StepInfo) -> Value {
    let kind = match step.kind {
        StepKind::Action => "action",
        StepKind::Queued => "queued",
        StepKind::Procedure => "procedure",
    };
    json!({ "name": step.name, "kind": kind, "conditional": step.conditional })
}

/// A payload's fields, or `null` when the payload doesn't describe them.
fn fields(fields: Option<&[FieldInfo]>) -> Value {
    fields.map_or(Value::Null, |fields| {
        fields
            .iter()
            .map(|field| {
                json!({
                    "name": field.name,
                    "type": field.ty,
                    "sensitive": field.sensitive,
                    "optional": field.optional,
                    "model": field.model.map(|model| model.name),
                })
            })
            .collect()
    })
}
