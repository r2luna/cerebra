import { Head, Link, router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';
import AdminLayout from '../../../components/AdminLayout';
import { Markdown } from '../../../lib/markdown';

interface Editable {
    id: number;
    title: string;
    body: string;
    slug: string;
}

/** Creates or edits a post: `CreatePost` or `UpdatePost`. Cerebra's validation errors show here. */
export default function Form({ post }: { post: Editable | null }) {
    const form = useForm({ title: post?.title ?? '', body: post?.body ?? '' });
    const [preview, setPreview] = useState(false);
    const [publishAt, setPublishAt] = useState('');
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (post) form.put(`/admin/posts/${post.id}`);
        else form.post('/admin/posts');
    };
    const schedule = () => {
        if (!post || !publishAt) return;
        router.post(`/admin/posts/${post.id}/publication`, { publish_at: new Date(publishAt).toISOString() });
    };
    return (
        <AdminLayout title={post ? 'Edit post' : 'New post'}>
            <Head title={post ? 'Edit post' : 'New post'} />
            <form onSubmit={submit} className="space-y-4 rounded-lg border border-stone-200 bg-white p-6">
                <label className="block">
                    <span className="text-sm text-stone-600">Title</span>
                    <input
                        value={form.data.title}
                        onChange={(event) => form.setData('title', event.target.value)}
                        className="mt-1 w-full rounded border border-stone-300 px-3 py-2"
                    />
                    {form.errors.title && <span className="mt-1 block text-sm text-red-600">{form.errors.title}</span>}
                    {post && <span className="mt-1 block text-xs text-stone-500">/posts/{post.slug}</span>}
                </label>
                <div>
                    <div className="flex items-center justify-between">
                        <span className="text-sm text-stone-600">Body (Markdown)</span>
                        <button
                            type="button"
                            onClick={() => setPreview(!preview)}
                            className="text-sm text-stone-600 underline"
                        >
                            {preview ? 'Edit' : 'Preview'}
                        </button>
                    </div>
                    {preview ? (
                        <div className="markdown mt-1 min-h-64 rounded border border-stone-200 p-4">
                            <Markdown source={form.data.body} />
                        </div>
                    ) : (
                        <textarea
                            value={form.data.body}
                            onChange={(event) => form.setData('body', event.target.value)}
                            rows={16}
                            className="mt-1 w-full rounded border border-stone-300 px-3 py-2 font-mono text-sm"
                        />
                    )}
                    {form.errors.body && <span className="mt-1 block text-sm text-red-600">{form.errors.body}</span>}
                </div>
                <div className="flex items-center gap-3">
                    <button
                        disabled={form.processing}
                        className="rounded bg-stone-900 px-4 py-2 text-white disabled:opacity-50"
                    >
                        {post ? 'Save' : 'Save draft'}
                    </button>
                    <Link href="/admin/posts" className="text-sm text-stone-600">
                        Cancel
                    </Link>
                </div>
            </form>
            {post && (
                <div className="mt-6 flex items-end gap-3 rounded-lg border border-stone-200 bg-white p-6">
                    <label className="block">
                        <span className="text-sm text-stone-600">Schedule: publish at</span>
                        <input
                            type="datetime-local"
                            value={publishAt}
                            onChange={(event) => setPublishAt(event.target.value)}
                            className="mt-1 block rounded border border-stone-300 px-3 py-2"
                        />
                    </label>
                    <button
                        type="button"
                        disabled={!publishAt}
                        onClick={schedule}
                        className="rounded border border-stone-300 px-4 py-2 text-sm disabled:opacity-50"
                    >
                        Schedule
                    </button>
                </div>
            )}
        </AdminLayout>
    );
}
