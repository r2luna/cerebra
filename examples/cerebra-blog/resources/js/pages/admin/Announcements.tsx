import { Head, router } from '@inertiajs/react';
import AdminLayout from '../../components/AdminLayout';
import { formatDateTime } from '../../types';

interface Step {
    name: string;
    status: string;
    tries: number;
    error: string | null;
}

interface Run {
    id: number;
    post: string | null;
    run_id: string | null;
    status: string;
    starts_at: string;
    outcome: string | null;
    subscribers: number;
    batch_size: number;
    notified: number;
    batches_done: number;
    error: string | null;
    steps: Step[];
    finished_at: string | null;
}

const badge: Record<string, string> = {
    completed: 'bg-emerald-100 text-emerald-800',
    failed: 'bg-red-100 text-red-800',
    running: 'bg-blue-100 text-blue-800',
    pending: 'bg-amber-100 text-amber-800',
    waiting: 'bg-amber-100 text-amber-800',
    cancelled: 'bg-stone-100 text-stone-600',
};

/** A step's name without its module path: `send_batch#2`. */
const short = (name: string) => name.split('::').pop() ?? name;

/** Each run of the durable `AnnounceNewPost`, from Laravel's workflow store, newest first. */
export default function Announcements({ runs }: { runs: Run[] }) {
    return (
        <AdminLayout title="Announcements">
            <Head title="Announcements" />
            <div className="mb-4 flex items-center justify-between gap-4">
                <p className="max-w-3xl text-sm text-stone-600">
                    Publishing a post starts <code>AnnounceNewPost</code>, a durable procedure: now, or when a scheduled
                    post goes live. Each batch of subscribers is a durable step. A failed run resumes from its failed
                    step with Retry, Laravel's <code>workflow:retry</code>: no one gets the post twice.
                </p>
                <button
                    type="button"
                    onClick={() => router.reload()}
                    className="shrink-0 rounded border border-stone-300 px-3 py-1.5 text-sm hover:bg-stone-100"
                >
                    Refresh
                </button>
            </div>
            {runs.length === 0 && <p className="text-stone-500">No announcement yet: publish a post.</p>}
            <div className="space-y-4">
                {runs.map((run) => (
                    <section key={run.id} className="rounded-lg border border-stone-200 bg-white p-5">
                        <div className="flex flex-wrap items-center gap-3">
                            <span className={`rounded px-2 py-0.5 text-xs ${badge[run.status] ?? 'bg-stone-100'}`}>
                                {run.status}
                            </span>
                            <h2 className="font-semibold">{run.post ?? '(deleted post)'}</h2>
                            <span className="text-xs text-stone-400">starts {formatDateTime(run.starts_at)}</span>
                            {run.status === 'failed' && (
                                <button
                                    type="button"
                                    onClick={() =>
                                        router.post(
                                            `/admin/announcements/${run.id}/retry`,
                                            {},
                                            { preserveScroll: true },
                                        )
                                    }
                                    className="ml-auto rounded bg-stone-900 px-3 py-1.5 text-sm text-white"
                                >
                                    Retry
                                </button>
                            )}
                        </div>
                        <dl className="mt-3 grid grid-cols-2 gap-2 text-sm sm:grid-cols-4">
                            <div>
                                <dt className="text-stone-500">Subscribers</dt>
                                <dd>{run.subscribers}</dd>
                            </div>
                            <div>
                                <dt className="text-stone-500">Notified</dt>
                                <dd>{run.notified}</dd>
                            </div>
                            <div>
                                <dt className="text-stone-500">Batches done</dt>
                                <dd>
                                    {run.batches_done}
                                    {run.batch_size > 0 && (
                                        <span className="text-stone-400"> of {run.batch_size} each</span>
                                    )}
                                </dd>
                            </div>
                            <div>
                                <dt className="text-stone-500">Outcome</dt>
                                <dd>{run.outcome ?? '—'}</dd>
                            </div>
                        </dl>
                        {run.error && <p className="mt-3 text-sm text-red-700">{run.error}</p>}
                        {run.steps.length > 0 && (
                            <ol className="mt-3 flex flex-wrap gap-1.5 text-xs">
                                {run.steps.map((step) => (
                                    <li
                                        key={step.name}
                                        title={step.error ?? `${step.tries} ${step.tries === 1 ? 'try' : 'tries'}`}
                                        className={`rounded px-2 py-0.5 font-mono ${badge[step.status] ?? 'bg-stone-100 text-stone-600'}`}
                                    >
                                        {short(step.name)}
                                    </li>
                                ))}
                            </ol>
                        )}
                        {run.run_id && (
                            <p className="mt-2 font-mono text-xs text-stone-400">workflow run {run.run_id}</p>
                        )}
                    </section>
                ))}
            </div>
        </AdminLayout>
    );
}
