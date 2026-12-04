import { Head, Link } from '@inertiajs/react';
import Layout from '../../components/Layout';
import { formatDate, type Summary } from '../../types';

/** The home page: every published post, newest first. */
export default function Index({ posts }: { posts: Summary[] }) {
    return (
        <Layout>
            <Head title="Blog" />
            {posts.length === 0 && <p className="text-stone-500">Nothing published yet.</p>}
            <ul className="space-y-10">
                {posts.map((post) => (
                    <li key={post.slug}>
                        <article>
                            <time className="text-sm text-stone-500">{formatDate(post.published_at)}</time>
                            <h2 className="mt-1 font-serif text-3xl">
                                <Link href={`/posts/${post.slug}`} className="hover:underline">
                                    {post.title}
                                </Link>
                            </h2>
                            <p className="mt-2 text-stone-700">{post.excerpt}</p>
                        </article>
                    </li>
                ))}
            </ul>
        </Layout>
    );
}
