export interface SharedProps {
    name: string;
    auth: { user: { name: string; email: string } | null };
    [key: string]: unknown;
}

export interface Summary {
    title: string;
    slug: string;
    excerpt: string;
    published_at: string | null;
}

/** A date as the reader's locale writes it. */
export function formatDate(value: string | null): string {
    if (!value) return '';
    return new Date(value).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' });
}
