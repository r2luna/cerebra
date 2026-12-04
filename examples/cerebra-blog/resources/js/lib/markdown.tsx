import { Fragment, type ReactNode } from 'react';

/**
 * A small, safe Markdown renderer: it builds React elements, never HTML strings, so any HTML in a
 * post is shown as text and never runs. It knows headings (`#` to `###`), paragraphs, lists
 * (`-`, `*`, `1.`), quotes (`>`), fenced code, inline `code`, **bold**, *italic*, and links whose
 * address is `http(s)`, `mailto` or a path on this site; any other link is shown as text.
 */
export function Markdown({ source }: { source: string }) {
    return <>{blocks(source)}</>;
}

type Block =
    | { kind: 'heading'; level: 1 | 2 | 3; text: string }
    | { kind: 'paragraph'; text: string }
    | { kind: 'quote'; text: string }
    | { kind: 'code'; text: string }
    | { kind: 'list'; ordered: boolean; items: string[] };

export function parse(source: string): Block[] {
    const lines = source.replace(/\r\n?/g, '\n').split('\n');
    const parsed: Block[] = [];
    let index = 0;
    while (index < lines.length) {
        const line = lines[index];
        if (line.trim() === '') {
            index += 1;
            continue;
        }
        if (line.trimStart().startsWith('```')) {
            const code: string[] = [];
            index += 1;
            while (index < lines.length && !lines[index].trimStart().startsWith('```')) {
                code.push(lines[index]);
                index += 1;
            }
            index += 1;
            parsed.push({ kind: 'code', text: code.join('\n') });
            continue;
        }
        const heading = /^(#{1,3})\s+(.*)$/.exec(line);
        if (heading) {
            parsed.push({ kind: 'heading', level: heading[1].length as 1 | 2 | 3, text: heading[2] });
            index += 1;
            continue;
        }
        const listItem = /^\s*([-*]|\d+\.)\s+(.*)$/;
        if (listItem.test(line)) {
            const ordered = /^\s*\d+\./.test(line);
            const items: string[] = [];
            let match = listItem.exec(lines[index] ?? '');
            while (index < lines.length && match) {
                items.push(match[2]);
                index += 1;
                match = listItem.exec(lines[index] ?? '');
            }
            parsed.push({ kind: 'list', ordered, items });
            continue;
        }
        const quote = line.startsWith('>');
        const text: string[] = [];
        while (
            index < lines.length &&
            lines[index].trim() !== '' &&
            lines[index].startsWith('>') === quote &&
            !lines[index].trimStart().startsWith('```') &&
            !/^#{1,3}\s/.test(lines[index]) &&
            !(listItem.test(lines[index]) && !quote)
        ) {
            text.push(quote ? lines[index].replace(/^>\s?/, '') : lines[index]);
            index += 1;
        }
        parsed.push({ kind: quote ? 'quote' : 'paragraph', text: text.join(' ') });
    }
    return parsed;
}

function blocks(source: string): ReactNode[] {
    return parse(source).map((block, index) => {
        switch (block.kind) {
            case 'heading': {
                const Tag = (['h2', 'h3', 'h4'] as const)[block.level - 1];
                return <Tag key={index}>{inline(block.text)}</Tag>;
            }
            case 'code':
                return (
                    <pre key={index}>
                        <code>{block.text}</code>
                    </pre>
                );
            case 'quote':
                return <blockquote key={index}>{inline(block.text)}</blockquote>;
            case 'list': {
                const Tag = block.ordered ? 'ol' : 'ul';
                return (
                    <Tag key={index}>
                        {block.items.map((item, itemIndex) => (
                            <li key={itemIndex}>{inline(item)}</li>
                        ))}
                    </Tag>
                );
            }
            default:
                return <p key={index}>{inline(block.text)}</p>;
        }
    });
}

/** Whether a link may be followed: `http(s)`, `mailto`, or a path on this site. */
export function safeHref(href: string): boolean {
    return /^(https?:\/\/|mailto:|\/(?!\/))/i.test(href.trim());
}

const INLINE = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*]+\*|_[^_]+_|\[[^\]]+\]\([^)\s]+\))/;

export function inline(text: string): ReactNode[] {
    return text.split(INLINE).map((part, index) => {
        if (part.startsWith('`') && part.endsWith('`') && part.length > 1) {
            return <code key={index}>{part.slice(1, -1)}</code>;
        }
        if (part.startsWith('**') && part.endsWith('**') && part.length > 4) {
            return <strong key={index}>{inline(part.slice(2, -2))}</strong>;
        }
        if (/^(\*[^*]+\*|_[^_]+_)$/.test(part)) {
            return <em key={index}>{inline(part.slice(1, -1))}</em>;
        }
        const link = /^\[([^\]]+)\]\(([^)\s]+)\)$/.exec(part);
        if (link) {
            return safeHref(link[2]) ? (
                <a key={index} href={link[2]} rel="noopener noreferrer">
                    {link[1]}
                </a>
            ) : (
                <Fragment key={index}>{link[1]}</Fragment>
            );
        }
        return <Fragment key={index}>{part}</Fragment>;
    });
}
