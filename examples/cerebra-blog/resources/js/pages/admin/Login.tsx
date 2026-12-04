import { Head, useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

/** The admin's login: the `identity` domain's `Authenticate` checks it. */
export default function Login() {
    const form = useForm({ email: '', password: '', remember: false });
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/admin/login', { onFinish: () => form.reset('password') });
    };
    return (
        <div className="flex min-h-screen items-center justify-center bg-stone-50 px-6">
            <Head title="Log in" />
            <form
                onSubmit={submit}
                className="w-full max-w-sm space-y-4 rounded-lg border border-stone-200 bg-white p-8"
            >
                <h1 className="text-xl font-semibold">Admin login</h1>
                <label className="block">
                    <span className="text-sm text-stone-600">Email</span>
                    <input
                        type="email"
                        autoComplete="username"
                        value={form.data.email}
                        onChange={(event) => form.setData('email', event.target.value)}
                        className="mt-1 w-full rounded border border-stone-300 px-3 py-2"
                    />
                    {form.errors.email && <span className="mt-1 block text-sm text-red-600">{form.errors.email}</span>}
                </label>
                <label className="block">
                    <span className="text-sm text-stone-600">Password</span>
                    <input
                        type="password"
                        autoComplete="current-password"
                        value={form.data.password}
                        onChange={(event) => form.setData('password', event.target.value)}
                        className="mt-1 w-full rounded border border-stone-300 px-3 py-2"
                    />
                    {form.errors.password && (
                        <span className="mt-1 block text-sm text-red-600">{form.errors.password}</span>
                    )}
                </label>
                <label className="flex items-center gap-2 text-sm text-stone-600">
                    <input
                        type="checkbox"
                        checked={form.data.remember}
                        onChange={(event) => form.setData('remember', event.target.checked)}
                    />
                    Remember me
                </label>
                <button
                    disabled={form.processing}
                    className="w-full rounded bg-stone-900 px-4 py-2 text-white hover:bg-stone-700 disabled:opacity-50"
                >
                    Log in
                </button>
            </form>
        </div>
    );
}
