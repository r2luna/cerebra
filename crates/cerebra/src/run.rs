use std::future::Future;

use serde::{Deserialize, Serialize};
use tracing::Instrument as _;
use uuid::Uuid;

tokio::task_local! {
    /// The run whose future is being polled. Scoped to that future, so it never leaks into
    /// sibling work in the same request, and disappears when the future is dropped.
    static CURRENT: CurrentRun;
}

/// The workflow run the current code executes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentRun {
    /// The workflow's name.
    pub workflow: String,
    /// The run's ID, a UUID v7.
    pub run_id: Uuid,
}

/// The workflow run the current code executes in, or `None` outside a workflow.
///
/// The value is scoped to the run's own future (a Tokio task-local), not stored in Laravel's
/// request-wide context: another run started by the same request doesn't see it, and it's
/// gone as soon as the run finishes or is dropped. Log lines written during a run carry the
/// workflow and run ID through the `cerebra.workflow` tracing span instead (ADR 0003, D9).
/// Returns `None`, without panicking, outside any application.
#[must_use]
pub fn current_run() -> Option<CurrentRun> {
    CURRENT.try_with(Clone::clone).ok()
}

/// One run: its identity, and the run it is nested in, if any.
pub(crate) struct Scope {
    pub(crate) workflow: &'static str,
    pub(crate) run_id: Uuid,
    pub(crate) parent: Option<Uuid>,
}

impl Scope {
    pub(crate) fn new(workflow: &'static str) -> Self {
        Self {
            workflow,
            run_id: Uuid::now_v7(),
            parent: current_run().map(|parent| parent.run_id),
        }
    }

    /// Run `work` as this run: inside its span, with [`current_run`] set while `work` is polled.
    pub(crate) async fn enter<F: Future>(&self, work: F) -> F::Output {
        let run = CurrentRun {
            workflow: self.workflow.to_owned(),
            run_id: self.run_id,
        };
        let span = tracing::info_span!("cerebra.workflow", workflow = self.workflow, run_id = %self.run_id);
        CURRENT.scope(run, work.instrument(span)).await
    }
}
