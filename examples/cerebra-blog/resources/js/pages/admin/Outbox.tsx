import { Head, useForm } from '@inertiajs/react';
import { type FormEvent, useState } from 'react';
import AdminLayout from '../../components/AdminLayout';
import { formatDateTime } from '../../types';

interface Email {
    id: number;
    kind: 'confirmation' | 'announcement';
    status: 'sent' | 'failed';
    recipient: string;
    subject: string;
    post: string | null;
    html: string;
    text: string;
    error: string | null;
    sent_at: string | null;
    created_at: string;
}

interface Chaos {
    after: number;
    remaining: number;
}

/** The "Simulate failure" switch: after M more deliveries succeed, the next N fail. */
function ChaosPanel({ chaos }: { chaos: Chaos }) {
    const form = useForm({ after: chaos.after, remaining: chaos.remaining });
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put('/admin/chaos', { preserveScroll: true });
    };
    return (
        <form onSubmit={submit} className="mb-6 rounded-lg border border-red-200 bg-red-50 p-4">
            <h2 className="font-semibold text-red-900">Simulate failure</h2>
            <p className="mt-1 text-sm text-red-800">
                The next deliveries fail, like a mail provider that is down: an announcement's batch fails and rolls
                back, so its run fails and waits for Retry on the Announcements page; a confirmation email's job is
                retried by the queue. Let a few succeed first to fail a batch halfway. Armed now:{' '}
                <strong>{chaos.remaining}</strong> to fail, after <strong>{chaos.after}</strong> more succeed.
            </p>
            <div className="mt-3 flex flex-wrap items-center gap-2 text-sm text-red-900">
                Fail
                <input
                    type="number"
                    min={0}
                    max={100}
                    value={form.data.remaining}
                    onChange={(event) => form.setData('remaining', Number(event.target.value))}
                    aria-label="Deliveries that fail"
                    className="w-20 rounded border border-red-300 bg-white px-2 py-1.5"
                />
                deliveries, after
                <input
                    type="number"
                    min={0}
                    max={100}
                    value={form.data.after}
                    onChange={(event) => form.setData('after', Number(event.target.value))}
                    aria-label="Deliveries that succeed first"
                    className="w-20 rounded border border-red-300 bg-white px-2 py-1.5"
                />
                more succeed
                <button type="submit" className="ml-2 rounded bg-red-700 px-3 py-1.5 text-white">
                    Arm
                </button>
                {(form.errors.remaining || form.errors.after) && (
                    <span className="text-red-700">{form.errors.remaining ?? form.errors.after}</span>
                )}
            </div>
        </form>
    );
}

/** Every email handed to the mailer, newest first, as rendered, with its tokens redacted. */
export default function Outbox({ emails, chaos }: { emails: Email[]; chaos: Chaos }) {
    const [open, setOpen] = useState<number | null>(emails[0]?.id ?? null);
    const shown = emails.find((email) => email.id === open);
    return (
        <AdminLayout title="Outbox">
            <Head title="Outbox" />
            <ChaosPanel chaos={chaos} />
            <p className="mb-4 max-w-3xl text-sm text-stone-600">
                The blog sends nothing for real: the <code>mailbox</code> mailer writes each email to{' '}
                <code>storage/app/private/mailbox/</code>, which stands for the readers' inboxes. The copy here hides
                each link's token; <em>Open as delivered</em> shows the reader's copy, whose links work.
            </p>
            <div className="grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
                <ul className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200 bg-white text-sm">
                    {emails.length === 0 && <li className="px-4 py-6 text-center text-stone-500">No email yet.</li>}
                    {emails.map((email) => (
                        <li key={email.id}>
                            <button
                                type="button"
                                onClick={() => setOpen(email.id)}
                                className={`block w-full px-4 py-3 text-left ${open === email.id ? 'bg-stone-100' : 'hover:bg-stone-50'}`}
                            >
                                <div className="flex items-center gap-2">
                                    <span
                                        className={`rounded px-1.5 text-xs ${email.status === 'sent' ? 'bg-emerald-100 text-emerald-800' : 'bg-red-100 text-red-800'}`}
                                    >
                                        {email.status}
                                    </span>
                                    <span className="rounded bg-stone-100 px-1.5 text-xs text-stone-600">
                                        {email.kind}
                                    </span>
                                    <span className="ml-auto text-xs text-stone-400">
                                        #{email.id} · {formatDateTime(email.sent_at ?? email.created_at)}
                                    </span>
                                </div>
                                <div className="mt-1 font-medium">{email.subject}</div>
                                <div className="font-mono text-xs text-stone-500">{email.recipient}</div>
                                {email.error && <div className="mt-1 text-xs text-red-700">{email.error}</div>}
                            </button>
                        </li>
                    ))}
                </ul>
                {shown && (
                    <section className="rounded-lg border border-stone-200 bg-white p-4">
                        <div className="mb-3 flex items-center justify-between gap-4">
                            <div>
                                <div className="font-medium">{shown.subject}</div>
                                <div className="text-sm text-stone-500">
                                    To {shown.recipient}
                                    {shown.post && <> · about “{shown.post}”</>}
                                </div>
                            </div>
                            {shown.status === 'sent' && (
                                <a
                                    href={`/admin/outbox/${shown.id}/delivered`}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="shrink-0 rounded border border-stone-300 px-3 py-1.5 text-sm hover:bg-stone-100"
                                >
                                    Open as delivered
                                </a>
                            )}
                        </div>
                        {/* The email's own HTML, in a sandbox: no scripts, no access to this page. */}
                        <iframe
                            title={`Email #${shown.id}`}
                            sandbox=""
                            srcDoc={shown.html}
                            className="h-[480px] w-full rounded border border-stone-200"
                        />
                        <details className="mt-3 text-sm">
                            <summary className="cursor-pointer text-stone-600">Plain text</summary>
                            <pre className="mt-2 overflow-x-auto whitespace-pre-wrap text-stone-700">{shown.text}</pre>
                        </details>
                    </section>
                )}
            </div>
        </AdminLayout>
    );
}
