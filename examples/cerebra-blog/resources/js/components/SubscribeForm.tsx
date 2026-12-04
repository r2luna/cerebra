import { useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

/** The public subscribe form: the `audience` domain's `Subscribe` runs it. */
export default function SubscribeForm() {
    const form = useForm({ email: '' });
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/subscriptions', { preserveScroll: true, onSuccess: () => form.reset('email') });
    };
    return (
        <form onSubmit={submit} className="rounded-lg border border-stone-200 bg-white p-5">
            <h2 className="font-serif text-xl">Get new posts by email</h2>
            <p className="mt-1 text-sm text-stone-500">
                One email per new post. Unsubscribe in one click from any of them.
            </p>
            <div className="mt-3 flex gap-2">
                <input
                    type="email"
                    required
                    value={form.data.email}
                    onChange={(event) => form.setData('email', event.target.value)}
                    placeholder="you@example.com"
                    aria-label="Email"
                    className="min-w-0 flex-1 rounded border border-stone-300 px-3 py-2"
                />
                <button
                    type="submit"
                    disabled={form.processing}
                    className="rounded bg-stone-900 px-4 py-2 text-white disabled:opacity-50"
                >
                    Subscribe
                </button>
            </div>
            {form.errors.email && <p className="mt-2 text-sm text-red-600">{form.errors.email}</p>}
        </form>
    );
}
