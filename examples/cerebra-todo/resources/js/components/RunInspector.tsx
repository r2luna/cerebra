import { router } from '@inertiajs/react';
import { useState } from 'react';
import { clock, collectRuns, duration, runState, shortAction } from './run-data';
import type { DurableStep, Plan, RecordedEvent, Run, State, Workers } from './run-data';

export function Status({ state, label }: { state: State; label?: string }) {
    return <span className={`state state-${state}`}>{label ?? state}</span>;
}

export default function RunInspector({
    events,
    workers,
    plans,
    now,
}: {
    events: RecordedEvent[];
    workers: Workers;
    plans: Plan[];
    now: number;
}) {
    const [selectedId, setSelectedId] = useState<string | null>(null);
    const [retrying, setRetrying] = useState(false);
    const runs = collectRuns(events, workers.durable);
    const roots = runs.filter((run) => !run.parent).slice(0, 12);
    const selected = roots.find((run) => run.id === selectedId) ?? roots[0];
    const label = (procedure: string) => plans.find((plan) => plan.name === procedure)?.label ?? procedure;

    return (
        <section className="panel inspector" aria-labelledby="inspector-title">
            <div className="panel-heading">
                <h2 id="inspector-title">Live runs</h2>
                <span className="live-label">
                    <i /> Live · 1s
                </span>
            </div>
            {roots.length === 0 ? (
                <div className="empty-state">
                    <div className="empty-trace" aria-hidden="true">
                        <i />
                        <i />
                        <i />
                    </div>
                    <h3>No runs yet</h3>
                    <p>Add a to-do to watch the procedure and its queued notification.</p>
                </div>
            ) : (
                <>
                    <div className="run-picker">
                        <label htmlFor="selected-run">Recent runs</label>
                        <select
                            id="selected-run"
                            value={roots.some((run) => run.id === selectedId) ? (selectedId ?? '') : ''}
                            onChange={(event) => setSelectedId(event.target.value || null)}
                        >
                            <option value="">Follow latest run</option>
                            {roots.map((run) => (
                                <option key={run.id} value={run.id}>
                                    {label(run.procedure)} · {runState(run)} · {clock(run.start)}
                                </option>
                            ))}
                        </select>
                    </div>
                    <div className="run-header">
                        <div>
                            <h3>{label(selected.procedure)}</h3>
                            <code title={selected.id}>{selected.id}</code>
                        </div>
                        <div className="run-controls">
                            <Status state={runState(selected)} />
                            {selected.durable?.status === 'failed' && !selected.durable.purged && (
                                <button
                                    type="button"
                                    className="button secondary"
                                    disabled={retrying}
                                    onClick={() =>
                                        router.post(
                                            `/runs/${selected.id}/retry`,
                                            {},
                                            {
                                                preserveScroll: true,
                                                onStart: () => setRetrying(true),
                                                onFinish: () => setRetrying(false),
                                            },
                                        )
                                    }
                                    title="Resume the failed step or acknowledge a committed follow-up."
                                >
                                    {retrying ? 'Queuing…' : 'Retry'}
                                </button>
                            )}
                        </div>
                    </div>
                    {selected.durable?.status === 'waiting' && selected.durable.wake_at && (
                        <p className="wake-time">
                            Scheduled wake-up at <time>{clock(selected.durable.wake_at)}</time>
                        </p>
                    )}
                    <Timeline
                        run={selected}
                        runs={runs}
                        plans={plans}
                        now={now}
                        durableSteps={workers.durable_steps.filter((step) => step.run_id === selected.id)}
                    />
                </>
            )}
        </section>
    );
}

function Timeline({
    run,
    runs,
    plans,
    now,
    durableSteps,
}: {
    run: Run;
    runs: Run[];
    plans: Plan[];
    now: number;
    durableSteps: DurableStep[];
}) {
    const children = runs.filter((child) => child.parent === run.id);
    const planned = plans.find((plan) => plan.name === run.procedure)?.steps ?? [];
    const actions = [...new Set([...planned, ...run.events.flatMap((event) => event.action ?? [])])];
    const procedureEvent = run.events.findLast((event) => !event.action);
    const failedRun = procedureEvent?.state === 'failed' ? procedureEvent : undefined;
    const followUps = durableSteps.findLast((step) => step.name === 'cerebra:follow-ups');
    const acknowledged = run.durable?.status === 'completed';
    const followUpState = run.durable ? runState(run) : 'failed';

    return (
        <>
            <ol className="timeline">
                {actions.map((action) => {
                    const child = children.find((item) => item.procedure === action);
                    const label = plans.find((plan) => plan.name === action)?.label ?? shortAction(action);
                    const sleep = durableSteps.find((step) => step.kind === 'sleep' && step.name === `${action}:delay`);
                    const recorded = run.events.filter((event) => event.action === action);
                    return (
                        <li key={action}>
                            {child ? (
                                <>
                                    <div className="step-line">
                                        <span>{label}</span>
                                        <Status state={runState(child)} />
                                    </div>
                                    <Timeline run={child} runs={runs} plans={plans} now={now} durableSteps={[]} />
                                </>
                            ) : (
                                <StepNode label={label} recorded={recorded} now={now} sleep={sleep} />
                            )}
                        </li>
                    );
                })}
                {followUps && (
                    <li>
                        <div className="step-line">
                            <span>After-commit follow-up</span>
                            <Status state={followUpState} label={acknowledged ? 'acknowledged' : undefined} />
                        </div>
                    </li>
                )}
            </ol>
            {failedRun?.message && (
                <div className="run-error">
                    <strong>{failedRun.committed ? 'Committed · follow-up failed' : 'Procedure failed'}</strong>
                    <p>{failedRun.message}</p>
                    {run.durable?.status === 'failed' && (
                        <p>
                            {failedRun.committed
                                ? 'Retry acknowledges the follow-up failure and keeps completed steps.'
                                : 'Retry resumes at the failed step and keeps completed steps.'}
                        </p>
                    )}
                </div>
            )}
        </>
    );
}

function StepNode({
    label,
    recorded,
    now,
    sleep,
}: {
    label: string;
    recorded: RecordedEvent[];
    now: number;
    sleep?: DurableStep;
}) {
    const latest = recorded.at(-1);
    const start = recorded.findLast((event) => event.state === 'running');
    const attempts = recorded.filter((event) => event.state === 'running').length;
    const waiting = !latest && sleep && sleep.status !== 'completed';
    const state = latest?.state ?? (waiting ? 'sleeping' : 'pending');
    const elapsed =
        start && latest
            ? duration((state === 'running' ? now : latest.occurred_ms) - start.occurred_ms)
            : sleep
              ? duration((sleep.finished_at ? Date.parse(sleep.finished_at) : now) - Date.parse(sleep.started_at))
              : null;

    return (
        <>
            <div className="step-line">
                <span>{label}</span>
                <div className="step-meta">
                    {attempts > 1 && <small>{attempts} attempts</small>}
                    {elapsed && <time>{elapsed}</time>}
                    <Status state={state} />
                </div>
            </div>
            {latest?.message && <p className="step-error">{latest.message}</p>}
            {(latest?.payload || recorded.some((event) => event.message)) && (
                <details className="step-details">
                    <summary>Event history &amp; payload</summary>
                    <ol className="event-list">
                        {recorded.map((event) => (
                            <li key={event.id}>
                                <time>{clock(event.occurred_ms)}</time>
                                <span>
                                    {event.state}
                                    {event.message && ` · ${event.message}`}
                                </span>
                            </li>
                        ))}
                    </ol>
                    {latest?.payload && <pre>{JSON.stringify(latest.payload, null, 2)}</pre>}
                </details>
            )}
        </>
    );
}
