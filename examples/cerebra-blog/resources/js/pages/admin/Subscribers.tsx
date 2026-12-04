import { Head } from '@inertiajs/react';
import AdminLayout from '../../components/AdminLayout';
import { formatDate } from '../../types';

interface Subscriber {
    id: number;
    email: string;
    status: 'pending' | 'confirmed' | 'unsubscribed';
    confirmed_at: string | null;
    unsubscribed_at: string | null;
    created_at: string;
}

interface Stats {
    pending: number;
    confirmed: number;
    unsubscribed: number;
}

const badge: Record<Subscriber['status'], string> = {
    pending: 'bg-amber-100 text-amber-800',
    confirmed: 'bg-emerald-100 text-emerald-800',
    unsubscribed: 'bg-stone-100 text-stone-600',
};

/** Every subscriber and its state; the counts come from the `subscriber_stats` query. */
export default function Subscribers({ subscribers, stats }: { subscribers: Subscriber[]; stats: Stats }) {
    return (
        <AdminLayout title="Subscribers">
            <Head title="Subscribers" />
            <div className="mb-6 grid grid-cols-3 gap-4">
                {(['confirmed', 'pending', 'unsubscribed'] as const).map((status) => (
                    <div key={status} className="rounded-lg border border-stone-200 bg-white p-4">
                        <div className="text-3xl font-semibold">{stats[status]}</div>
                        <div className="text-sm text-stone-500">{status}</div>
                    </div>
                ))}
            </div>
            <p className="mb-4 max-w-2xl text-sm text-stone-600">
                Only confirmed subscribers get announcements. A pending one hasn't clicked the link in its confirmation
                email yet; find it in the Outbox.
            </p>
            <table className="w-full overflow-hidden rounded-lg border border-stone-200 bg-white text-sm">
                <thead className="bg-stone-100 text-left text-stone-600">
                    <tr>
                        <th className="px-4 py-2">Email</th>
                        <th className="px-4 py-2">Status</th>
                        <th className="px-4 py-2">Subscribed</th>
                        <th className="px-4 py-2">Confirmed</th>
                        <th className="px-4 py-2">Unsubscribed</th>
                    </tr>
                </thead>
                <tbody>
                    {subscribers.length === 0 && (
                        <tr>
                            <td colSpan={5} className="px-4 py-6 text-center text-stone-500">
                                No subscribers yet: subscribe from the blog's home page.
                            </td>
                        </tr>
                    )}
                    {subscribers.map((subscriber) => (
                        <tr key={subscriber.id} className="border-t border-stone-100">
                            <td className="px-4 py-2 font-mono">{subscriber.email}</td>
                            <td className="px-4 py-2">
                                <span className={`rounded px-2 py-0.5 text-xs ${badge[subscriber.status]}`}>
                                    {subscriber.status}
                                </span>
                            </td>
                            <td className="px-4 py-2 text-stone-500">{formatDate(subscriber.created_at)}</td>
                            <td className="px-4 py-2 text-stone-500">{formatDate(subscriber.confirmed_at)}</td>
                            <td className="px-4 py-2 text-stone-500">{formatDate(subscriber.unsubscribed_at)}</td>
                        </tr>
                    ))}
                </tbody>
            </table>
        </AdminLayout>
    );
}
