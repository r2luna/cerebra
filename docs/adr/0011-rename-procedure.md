# ADR 0011: Cerebra's workflows are procedures

- **Status:** Accepted (decided by the maintainer)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Supersedes the name used in:** ADRs 0001–0010, which keep it as history.

## Context

Brain calls its unit of orchestration a *workflow* (earlier, a *process*). Cerebra kept the
name. Laravel Rust has its own, very different *workflows*: durable, replayed runs of a
`#[workflow]` struct (<https://laravel.com/rust/docs/workflows>). The overlap caused real
collisions:

- Laravel's docs put durable workflows in `src/workflows/`, Cerebra's default layout directory.
- `#[workflow]` and `#[cerebra::workflow]`, and the `Workflow` trait names, were ambiguous in
  imports.
- Durable mode read as "the workflow's workflow": `<Name>Durable` *was* a Laravel workflow.
- Laravel's `workflow` span and `workflow:*` commands sat next to Cerebra's `cerebra.workflow`
  span and `Workflow*` events.

## Decision

Cerebra's concept is a **procedure**. "Workflow" now means only Laravel's durable workflows. It
also brings the concept back to Brain's original name, `Process`. Cerebra is unpublished, so
there are no deprecated aliases.

| Before | After |
| --- | --- |
| `cerebra::Workflow`, `#[cerebra::workflow]` | `cerebra::Procedure`, `#[cerebra::procedure]` |
| `registry::workflows()`, `WorkflowInfo`, `StepKind::Workflow` | `registry::procedures()`, `ProcedureInfo`, `StepKind::Procedure` |
| `WorkflowProcessing`, `WorkflowProcessed`, `WorkflowError`; event and `CurrentRun` fields `workflow` | `ProcedureProcessing`, `ProcedureProcessed`, `ProcedureError`; fields `procedure` (`parent_run_id` kept) |
| the `cerebra.workflow` tracing span; log lines `Workflow Event: ..` | `cerebra.procedure`; `Procedure Event: ..` |
| `src/workflows/`, `make:workflow`, the `workflow` stubs | `src/procedures/`, `make:procedure`, the `procedure` stubs |
| `cerebra:show --workflows`, the `FLOW` label and the `W` step letter | `--procedures`, `PROC` and `P`, Brain's labels for its processes |
| `CEREBRA_WORKFLOW_SUFFIX` (`Workflow`) | `CEREBRA_PROCEDURE_SUFFIX` (`Procedure`) |
| a durable workflow's adapter `<Name>Durable` | `<Name>Workflow`: **a durable procedure runs on a Laravel workflow**, and the name says so |
| `cerebra:run` history kinds `workflow:<path>` | `procedure:<path>` |

**Persisted names.** Nothing is deployed, so the clean names win:

- The `cerebra:run` history kind is `procedure`. A history file written before the rename
  lists its procedure runs under `workflow:`, which no target matches any more, so they aren't
  offered for `--rerun`.
- The step names a durable run records (`cerebra:processing`, `cerebra:processed`,
  `cerebra:failure`, `cerebra:follow-ups`, `<action>`, `<nested>/<action>`) contain no
  "workflow" and are unchanged.
- Job names and durable workflow names are the user's (`name = ".."`) or module paths, so they
  change only with the user's own types. A queued procedure's job is still `<Name>Job`.
- Laravel's own names stay as they are: `laravel::workflow`, `#[workflow]`, `workflow:retry`,
  `WORKFLOW_STORE`, the `workflow_runs` and `workflow_steps` tables, and `app.workflow(..)` in
  tests.

## Consequences

- `grep -i workflow` in the code and the current docs finds Laravel's workflows, Brain's PHP
  names in `docs/coming-from-brain.md`, and ADR history.
- ADRs 0001–0010 are left as written, each with a note pointing here.
