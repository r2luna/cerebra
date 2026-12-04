import { Head, Link, router } from '@inertiajs/react';
import AdminLayout from '../../../components/AdminLayout';
import { formatDate } from '../../../types';

interface Row {
    id: number;
    title: string;
    slug: string;
    status: 'draft' | 'scheduled' | 'published';
    published_at: string | null;
    updated_at: string;
}

const badge: Record<Row['status'], string> = {
    draft: 'bg-stone-100 text-stone-600',
    scheduled: 'bg-amber-100 text-amber-800',
    published: 'bg-emerald-100 text-emerald-800',
};

/** Every post, with its status, and the `publishing` procedures as buttons. */
export default function Index({ posts }: { posts: Row[] }) {
    const confirmDelete = (post: Row) => {
        if (window.confirm(`Delete "${post.title}"?`)) router.delete(`/admin/posts/${post.id}`);
    };
    return (
        <AdminLayout title="Posts">
            <Head title="Posts" />
            <div className="mb-4 flex justify-end">
                <Link href="/admin/posts/create" className="rounded bg-stone-900 px-4 py-2 text-sm text-white">
                    New post
                </Link>
            </div>
            <table className="w-full overflow-hidden rounded-lg border border-stone-200 bg-white text-sm">
                <thead className="bg-stone-100 text-left text-stone-600">
                    <tr>
                        <th className="px-4 py-2">Title</th>
                        <th className="px-4 py-2">Status</th>
                        <th className="px-4 py-2">Published</th>
                        <th className="px-4 py-2 text-right">Actions</th>
                    </tr>
                </thead>
                <tbody>
                    {posts.length === 0 && (
                        <tr>
                            <td colSpan={4} className="px-4 py-6 text-center text-stone-500">
                                No posts yet.
                            </td>
                        </tr>
                    )}
                    {posts.map((post) => (
                        <tr key={post.id} className="border-t border-stone-100">
                            <td className="px-4 py-2">
                                <div className="font-medium">{post.title}</div>
                                <div className="text-stone-500">/posts/{post.slug}</div>
                            </td>
                            <td className="px-4 py-2">
                                <span className={`rounded px-2 py-0.5 text-xs ${badge[post.status]}`}>
                                    {post.status}
                                </span>
                            </td>
                            <td className="px-4 py-2 text-stone-600">{formatDate(post.published_at)}</td>
                            <td className="space-x-2 px-4 py-2 text-right whitespace-nowrap">
                                <Link href={`/admin/posts/${post.id}/edit`} className="text-stone-700 hover:underline">
                                    Edit
                                </Link>
                                {post.status === 'draft' ? (
                                    <button
                                        type="button"
                                        onClick={() => router.post(`/admin/posts/${post.id}/publication`)}
                                        className="text-emerald-700 hover:underline"
                                    >
                                        Publish
                                    </button>
                                ) : (
                                    <button
                                        type="button"
                                        onClick={() => router.delete(`/admin/posts/${post.id}/publication`)}
                                        className="text-amber-700 hover:underline"
                                    >
                                        Unpublish
                                    </button>
                                )}
                                <button
                                    type="button"
                                    onClick={() => confirmDelete(post)}
                                    className="text-red-700 hover:underline"
                                >
                                    Delete
                                </button>
                            </td>
                        </tr>
                    ))}
                </tbody>
            </table>
        </AdminLayout>
    );
}
