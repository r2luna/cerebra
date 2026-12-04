import { Head, Link } from '@inertiajs/react';
import Layout from '../../components/Layout';

const messages: Record<string, { title: string; body: string }> = {
    confirmed: { title: 'You are subscribed', body: 'You will get an email when a new post is published.' },
    already_confirmed: { title: 'Already confirmed', body: 'This subscription was confirmed before. Nothing to do.' },
    expired: {
        title: 'This link has expired',
        body: 'Confirmation links work for a day, and only the latest one sent. Subscribe again for a new link.',
    },
    unsubscribed: { title: 'You are unsubscribed', body: 'You will get no more emails from this blog.' },
    already_unsubscribed: { title: 'Already unsubscribed', body: 'You get no emails from this blog. Nothing to do.' },
    link_expired: {
        title: 'This link has expired',
        body: 'Subscribe again from the form below for a new link.',
    },
    link_invalid: {
        title: 'This link is not valid',
        body: 'It may have been cut or changed on the way. Open it again from the email, in one piece.',
    },
};

/** What a confirmation or unsubscribe link did, or why it did nothing. */
export default function Result({ outcome, email }: { outcome: string | null; email: string | null }) {
    const message = messages[outcome ?? ''] ?? messages.link_invalid;
    const subscribe = outcome !== 'confirmed' && outcome !== 'already_confirmed';
    return (
        <Layout subscribe={subscribe}>
            <Head title={message.title} />
            <h1 className="font-serif text-3xl">{message.title}</h1>
            {email && <p className="mt-2 font-mono text-sm text-stone-500">{email}</p>}
            <p className="mt-4 text-stone-700">{message.body}</p>
            <Link href="/" className="mt-6 inline-block text-blue-700 hover:underline">
                Read the blog
            </Link>
        </Layout>
    );
}
