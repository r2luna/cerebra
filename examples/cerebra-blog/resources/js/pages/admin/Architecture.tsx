import { Head } from '@inertiajs/react';
import AdminLayout from '../../components/AdminLayout';

interface Step {
    name: string;
    kind: 'action' | 'queued' | 'procedure';
    conditional: boolean;
}

interface Domain {
    name: string;
    procedures: { name: string; module: string; durable: boolean; steps: Step[] }[];
    actions: { name: string; module: string; queued: boolean }[];
    queries: { name: string; module: string; queued: boolean }[];
}

const purpose: Record<string, string> = {
    blog: 'What the public reads: queries only, published posts only.',
    publishing: "The admin's post CRUD: procedures, each a transaction of actions.",
    identity: "The admin's login: a password that is never shown or stored.",
    audience: 'Subscribers: signed links with hashed tokens, and the durable announcement of each new post.',
};

/** The application's Cerebra domains, from its registry: what `cerebra:show` prints. */
export default function Architecture({ domains }: { domains: Domain[] }) {
    return (
        <AdminLayout title="Architecture">
            <Head title="Architecture" />
            <p className="mb-6 max-w-2xl text-sm text-stone-600">
                Every procedure, action and query of this blog, grouped by its Cerebra domain: the directory it lives in
                under <code>src/</code>. This is the data <code>cerebra:show --json</code> prints.
            </p>
            <div className="grid gap-6 md:grid-cols-2">
                {domains
                    .filter((domain) => domain.name !== '')
                    .map((domain) => (
                        <section key={domain.name} className="rounded-lg border border-stone-200 bg-white p-5">
                            <h2 className="font-mono text-lg font-semibold">src/{domain.name}</h2>
                            <p className="mb-4 text-sm text-stone-500">{purpose[domain.name]}</p>
                            {domain.procedures.map((procedure) => (
                                <div key={procedure.name} className="mb-4">
                                    <div className="text-sm font-semibold text-blue-700">
                                        {procedure.name}
                                        {procedure.durable && (
                                            <span
                                                title="Runs on a Laravel durable workflow: each step is recorded, and a failed run resumes from its failed step."
                                                className="ml-2 rounded bg-violet-100 px-1.5 text-xs font-normal text-violet-800"
                                            >
                                                durable
                                            </span>
                                        )}
                                    </div>
                                    <ol className="mt-1 ml-4 list-decimal text-sm text-stone-700">
                                        {procedure.steps.map((step) => (
                                            <li key={step.name}>
                                                {step.name}
                                                {step.conditional && (
                                                    <span className="ml-2 text-xs text-stone-400">if needed</span>
                                                )}
                                                {step.kind === 'queued' && (
                                                    <span className="ml-2 rounded bg-amber-100 px-1.5 text-xs text-amber-800">
                                                        queued
                                                    </span>
                                                )}
                                            </li>
                                        ))}
                                    </ol>
                                </div>
                            ))}
                            {domain.actions.length > 0 && (
                                <div className="mb-3">
                                    <h3 className="text-xs font-semibold tracking-wide text-stone-500 uppercase">
                                        Actions
                                    </h3>
                                    <ul className="text-sm text-stone-700">
                                        {domain.actions.map((action) => (
                                            <li key={action.name}>
                                                {action.name}
                                                {action.queued && (
                                                    <span className="ml-2 text-xs text-amber-700">queued</span>
                                                )}
                                            </li>
                                        ))}
                                    </ul>
                                </div>
                            )}
                            {domain.queries.length > 0 && (
                                <div>
                                    <h3 className="text-xs font-semibold tracking-wide text-stone-500 uppercase">
                                        Queries
                                    </h3>
                                    <ul className="text-sm text-green-700">
                                        {domain.queries.map((query) => (
                                            <li key={query.name}>{query.name}</li>
                                        ))}
                                    </ul>
                                </div>
                            )}
                        </section>
                    ))}
            </div>
        </AdminLayout>
    );
}
