import { Head, Link } from '@inertiajs/react';
import Layout from '../../components/Layout';
import { Markdown } from '../../lib/markdown';
import { formatDate, type Summary } from '../../types';

interface Article {
    title: string;
    body: string;
    published_at: string | null;
}

/** A post's page, its body rendered from Markdown, with the other recent posts. */
export default function Show({ post, recent }: { post: Article; recent: Summary[] }) {
    return (
        <Layout>
            <Head title={post.title} />
            <article>
                <time className="text-sm text-stone-500">{formatDate(post.published_at)}</time>
                <h1 className="mt-1 mb-8 font-serif text-5xl">{post.title}</h1>
                <div className="markdown">
                    <Markdown source={post.body} />
                </div>
            </article>
            {recent.length > 0 && (
                <aside className="mt-16 border-t border-stone-200 pt-6">
                    <h2 className="mb-3 text-sm font-semibold tracking-wide text-stone-500 uppercase">Recent posts</h2>
                    <ul className="space-y-2">
                        {recent.map((other) => (
                            <li key={other.slug}>
                                <Link href={`/posts/${other.slug}`} className="hover:underline">
                                    {other.title}
                                </Link>
                            </li>
                        ))}
                    </ul>
                </aside>
            )}
        </Layout>
    );
}
