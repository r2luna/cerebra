import { Status } from './RunInspector';
import { clock, shortAction, workerStatus } from './run-data';
import type { Workers } from './run-data';

export default function WorkerTables({ workers, now }: { workers: Workers; now: number }) {
    return (
        <section className="panel worker-panel" aria-labelledby="workers-title">
            <div className="panel-heading">
                <h2 id="workers-title">Worker state</h2>
            </div>
            <div className="worker-group">
                <h3>
                    Pending jobs <code>jobs</code>
                </h3>
                {workers.pending.length ? (
                    <ul className="worker-list">
                        {workers.pending.map((job) => (
                            <li key={job.id}>
                                <div>
                                    <strong>{shortAction(job.name ?? 'Job')}</strong>
                                    <small>
                                        #{job.id} · {job.queue} · {job.attempts} attempts · available{' '}
                                        {clock(job.available_at)}
                                    </small>
                                </div>
                                {job.reserved_at ? (
                                    <Status state="running" />
                                ) : (
                                    <Status
                                        state="queued"
                                        label={Date.parse(job.available_at) > now ? 'delayed' : 'ready'}
                                    />
                                )}
                            </li>
                        ))}
                    </ul>
                ) : (
                    <p className="muted">The queue is empty.</p>
                )}
            </div>
            <div className="worker-group">
                <h3>
                    Failed jobs <code>failed_jobs</code>
                </h3>
                {workers.failed.length ? (
                    <ul className="worker-list">
                        {workers.failed.map((job) => (
                            <li key={job.id}>
                                <div>
                                    <strong>{shortAction(job.name ?? 'Job')}</strong>
                                    <small>
                                        #{job.id} · {job.queue} · {clock(job.failed_at)}
                                    </small>
                                </div>
                                <Status state="failed" />
                            </li>
                        ))}
                    </ul>
                ) : (
                    <p className="muted">No terminal job failures.</p>
                )}
            </div>
            <div className="worker-group">
                <h3>
                    Durable runs <code>workflow_runs</code>
                </h3>
                {workers.durable.length ? (
                    <ul className="worker-list">
                        {workers.durable.map((run) => {
                            const steps = workers.durable_steps.filter((step) => step.run_id === run.id);
                            return (
                                <li key={run.id}>
                                    <div>
                                        <strong>{run.workflow}</strong>
                                        <small>
                                            {run.id.slice(-8)} · {steps.length} recorded steps
                                        </small>
                                    </div>
                                    <Status state={workerStatus(run.status)} label={run.status} />
                                </li>
                            );
                        })}
                    </ul>
                ) : (
                    <p className="muted">Complete a to-do to start a durable run.</p>
                )}
            </div>
        </section>
    );
}
