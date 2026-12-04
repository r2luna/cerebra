import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';
import type { SharedProps } from '../types';
import SubscribeForm from './SubscribeForm';

/** The public pages' frame: the blog's name, a link to the admin, and the subscribe form. */
export default function Layout({ children, subscribe = true }: { children: ReactNode; subscribe?: boolean }) {
    const page = usePage<SharedProps>();
    const status = page.flash.status;
    return (
        <div className="min-h-screen bg-stone-50 text-stone-900">
            <header className="border-b border-stone-200 bg-white">
                <div className="mx-auto flex max-w-3xl items-center justify-between px-6 py-5">
                    <Link href="/" className="font-serif text-2xl">
                        {page.props.name}
                    </Link>
                    <Link href="/admin" className="text-sm text-stone-500 hover:text-stone-900">
                        Admin
                    </Link>
                </div>
            </header>
            <main className="mx-auto max-w-3xl px-6 py-10">
                {typeof status === 'string' && (
                    <p className="mb-8 rounded border border-emerald-200 bg-emerald-50 px-4 py-2 text-sm text-emerald-800">
                        {status}
                    </p>
                )}
                {children}
                {subscribe && (
                    <div className="mt-16">
                        <SubscribeForm />
                    </div>
                )}
            </main>
        </div>
    );
}
