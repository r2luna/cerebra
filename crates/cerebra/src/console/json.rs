//! `cerebra:show --json`: the whole registry as JSON, for tools and coding agents (ADR 0012
//! D10). The format is versioned by its `schema` field and documented in `docs/ai/reference.md`
//! ("`cerebra:show --json`"): a new field is added within a version; a field removed, renamed
//! or changed in meaning takes a new version.

use serde_json::{Value, json};

use crate::StepKind;
use crate::registry::{self, FieldInfo, StepInfo};

/// The schema the output follows.
pub(crate) const SCHEMA: &str = "cerebra.registry/1";

/// Every registered procedure, action and query, sorted by path.
pub(crate) fn registry() -> Value {
    json!({
        "schema": SCHEMA,
        "procedures": registry::procedures().into_iter().map(|procedure| json!({
            "name": procedure.name,
            "path": procedure.path,
            "module": procedure.module,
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
