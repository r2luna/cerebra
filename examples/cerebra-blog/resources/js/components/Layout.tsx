import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';
import type { SharedProps } from '../types';

/** The public pages' frame: the blog's name, and a link to the admin. */
export default function Layout({ children }: { children: ReactNode }) {
    const { name } = usePage<SharedProps>().props;
    return (
        <div className="min-h-screen bg-stone-50 text-stone-900">
            <header className="border-b border-stone-200 bg-white">
                <div className="mx-auto flex max-w-3xl items-center justify-between px-6 py-5">
                    <Link href="/" className="font-serif text-2xl">
                        {name}
                    </Link>
                    <Link href="/admin" className="text-sm text-stone-500 hover:text-stone-900">
                        Admin
                    </Link>
                </div>
            </header>
            <main className="mx-auto max-w-3xl px-6 py-10">{children}</main>
        </div>
    );
}
