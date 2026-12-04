import { Link, router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';
import type { SharedProps } from '../types';

/** The admin's frame: its sections, the flashed status, and logout. */
export default function AdminLayout({ title, children }: { title: string; children: ReactNode }) {
    const page = usePage<SharedProps>();
    const status = page.flash.status;
    const user = page.props.auth.user;
    const link = (href: string, label: string) => (
        <Link
            href={href}
            className={`rounded px-3 py-1.5 text-sm ${page.url.startsWith(href) ? 'bg-stone-900 text-white' : 'text-stone-600 hover:bg-stone-100'}`}
        >
            {label}
        </Link>
    );
    return (
        <div className="min-h-screen bg-stone-50 text-stone-900">
            <header className="border-b border-stone-200 bg-white">
                <div className="mx-auto flex max-w-5xl items-center justify-between gap-4 px-6 py-4">
                    <div className="flex items-center gap-2">
                        <Link href="/" className="mr-4 font-serif text-xl">
                            {page.props.name}
                        </Link>
                        {link('/admin/posts', 'Posts')}
                        {link('/admin/subscribers', 'Subscribers')}
                        {link('/admin/outbox', 'Outbox')}
                        {link('/admin/announcements', 'Announcements')}
                        {link('/admin/architecture', 'Architecture')}
                    </div>
                    <div className="flex items-center gap-3 text-sm text-stone-500">
                        <span>{user?.email}</span>
                        <button
                            type="button"
                            onClick={() => router.post('/admin/logout')}
                            className="rounded border border-stone-300 px-3 py-1.5 text-stone-700 hover:bg-stone-100"
                        >
                            Log out
                        </button>
                    </div>
                </div>
            </header>
            <main className="mx-auto max-w-5xl px-6 py-8">
                <h1 className="mb-6 text-2xl font-semibold">{title}</h1>
                {typeof status === 'string' && (
                    <p className="mb-6 rounded border border-emerald-200 bg-emerald-50 px-4 py-2 text-sm text-emerald-800">
                        {status}
                    </p>
                )}
                {children}
            </main>
        </div>
    );
}
