import { Head, useForm, usePage, usePoll } from '@inertiajs/react';
import type { FormEvent } from 'react';
import RunInspector from '../components/RunInspector';
import WorkerTables from '../components/WorkerTables';
import type { Plan, RecordedEvent, Workers } from '../components/run-data';

interface Todo {
    id: number;
    title: string;
    completed: boolean;
    protected: boolean;
    notified: boolean;
}

interface Chaos {
    fail_action: string | null;
    slow_action: string | null;
    slow_seconds: number;
    notify_failures: number;
    fail_after_commit: boolean;
}

interface PageProps {
    todos: Todo[];
    events: RecordedEvent[];
    workers: Workers;
    plans: Plan[];
    actions: string[];
    chaos: Chaos;
    now: number;
}

export default function Todos({ todos, events, workers, plans, actions, chaos, now }: PageProps) {
    usePoll(1000, { only: ['todos', 'events', 'workers', 'now'] });
    const notice = usePage().flash.notice;
    const open = todos.filter((todo) => !todo.completed).length;

    return (
        <>
            <Head title="Cerebra To-do" />
            <header className="site-header">
                <div className="site-header-content">
                    <span className="brand-mark" aria-hidden="true">
                        <i />
                        <i />
                        <i />
                    </span>
                    <strong>Cerebra</strong>
                    <span className="site-divider" aria-hidden="true" />
                    <span className="site-label">To-do demo</span>
                </div>
            </header>
            <main className="workspace">
                <div className="intro">
                    <h1>To-do workbench</h1>
                    <p>Manage tasks and watch the procedures behind them run.</p>
                </div>
                {typeof notice === 'string' && (
                    <p className="notice" role="status">
                        {notice}
                    </p>
                )}
                <div className="workspace-grid">
                    <div className="column">
                        <section className="panel" aria-labelledby="todos-title">
                            <div className="panel-heading">
                                <h2 id="todos-title">To-dos</h2>
                                <span className="count">
                                    {open} open · {todos.length - open} done
                                </span>
                            </div>
                            <CreateForm />
                            {todos.length ? (
                                <ul className="todo-list">
                                    {todos.map((todo) => (
                                        <TodoRow key={todo.id} todo={todo} />
                                    ))}
                                </ul>
                            ) : (
                                <p className="todo-empty">Your list is empty.</p>
                            )}
                        </section>
                        <ChaosPanel actions={actions} chaos={chaos} />
                    </div>
                    <div className="column">
                        <RunInspector events={events} workers={workers} plans={plans} now={now} />
                        <WorkerTables workers={workers} now={now} />
                    </div>
                </div>
            </main>
        </>
    );
}

function CreateForm() {
    const form = useForm({ title: '', secret_note: '', allow_duplicate: false });
    function submit(event: FormEvent) {
        event.preventDefault();
        form.post('/todos', {
            preserveScroll: true,
            onSuccess: (page) => {
                if (!page.flash.notice) form.reset('title', 'secret_note');
            },
        });
    }

    return (
        <form className="create-form" onSubmit={submit}>
            <label htmlFor="title">New to-do</label>
            <div className="input-row">
                <input
                    id="title"
                    placeholder="What needs doing?"
                    value={form.data.title}
                    onChange={(event) => form.setData('title', event.target.value)}
                    maxLength={120}
                    required
                />
                <button className="button primary" disabled={form.processing}>
                    {form.processing ? 'Adding…' : 'Add to-do'}
                </button>
            </div>
            {form.errors.title && <p className="field-error">{form.errors.title}</p>}
            <div className="create-options">
                <label>
                    Secret note <span className="muted">(optional)</span>
                    <input
                        type="password"
                        autoComplete="off"
                        placeholder="Redacted in the run"
                        maxLength={120}
                        value={form.data.secret_note}
                        onChange={(event) => form.setData('secret_note', event.target.value)}
                    />
                    {form.errors.secret_note && <span className="field-error">{form.errors.secret_note}</span>}
                </label>
                <label className="check">
                    <input
                        type="checkbox"
                        checked={form.data.allow_duplicate}
                        onChange={(event) => form.setData('allow_duplicate', event.target.checked)}
                    />{' '}
                    Skip duplicate check
                </label>
            </div>
        </form>
    );
}

function TodoRow({ todo }: { todo: Todo }) {
    const form = useForm({ protected: !todo.protected });
    const options = { preserveScroll: true };
    return (
        <li className="todo-row">
            <div className={`todo-status ${todo.completed ? 'checked' : ''}`} aria-hidden="true">
                {todo.completed ? '✓' : ''}
            </div>
            <div className="todo-info">
                <h3>{todo.title}</h3>
                <p>
                    {todo.completed ? 'Completed' : 'Open'}
                    {todo.protected && ' · Protected'}
                    {todo.notified && ' · Notified'}
                </p>
            </div>
            <div className="todo-controls">
                {!todo.completed && (
                    <button
                        type="button"
                        className="button secondary"
                        disabled={form.processing}
                        onClick={() => form.post(`/todos/${todo.id}/completion`, options)}
                    >
                        Complete
                    </button>
                )}
                <button
                    type="button"
                    className="button quiet"
                    disabled={form.processing}
                    onClick={() => {
                        form.transform(() => ({ protected: !todo.protected }));
                        form.put(`/todos/${todo.id}/protection`, options);
                    }}
                    title="A protected to-do cancels its delete procedure."
                >
                    {todo.protected ? 'Unprotect' : 'Protect'}
                </button>
                <button
                    type="button"
                    className="button quiet danger"
                    disabled={form.processing}
                    onClick={() => form.delete(`/todos/${todo.id}`, options)}
                >
                    Delete
                </button>
            </div>
        </li>
    );
}

function ChaosPanel({ actions, chaos }: { actions: string[]; chaos: Chaos }) {
    const form = useForm(chaos);
    function submit(event: FormEvent) {
        event.preventDefault();
        form.put('/chaos', { preserveScroll: true });
    }

    return (
        <section className="panel chaos-panel" aria-labelledby="chaos-title">
            <div className="panel-heading">
                <h2 id="chaos-title">Chaos panel</h2>
            </div>
            <form className="chaos-form" onSubmit={submit}>
                <div className="chaos-control">
                    <label htmlFor="fail-action">Fail an action</label>
                    <p>The selected action fails before it writes. Turn it off before retrying a durable run.</p>
                    <ActionSelect
                        id="fail-action"
                        actions={actions}
                        value={form.data.fail_action}
                        onChange={(value) => form.setData('fail_action', value)}
                    />
                </div>
                <div className="chaos-control">
                    <label htmlFor="slow-action">Slow an action</label>
                    <p>The selected action stays running in the timeline for this many seconds.</p>
                    <div className="input-row">
                        <ActionSelect
                            id="slow-action"
                            actions={actions}
                            value={form.data.slow_action}
                            onChange={(value) => form.setData('slow_action', value)}
                        />
                        <input
                            aria-label="Delay in seconds"
                            type="number"
                            min={1}
                            max={15}
                            required
                            value={form.data.slow_seconds}
                            onChange={(event) => form.setData('slow_seconds', event.target.valueAsNumber)}
                        />
                        <span className="muted">sec</span>
                    </div>
                    {form.errors.slow_seconds && <p className="field-error">{form.errors.slow_seconds}</p>}
                </div>
                <div className="chaos-control">
                    <label htmlFor="notify-failures">Fail notification attempts</label>
                    <p>Each new notification retries after 3s and 6s. Three failures send it to Failed jobs.</p>
                    <select
                        id="notify-failures"
                        value={form.data.notify_failures}
                        onChange={(event) => form.setData('notify_failures', Number(event.target.value))}
                    >
                        <option value={0}>Off</option>
                        <option value={1}>Fail once</option>
                        <option value={2}>Fail twice</option>
                        <option value={3}>Fail all three attempts</option>
                    </select>
                    {form.errors.notify_failures && <p className="field-error">{form.errors.notify_failures}</p>}
                </div>
                <div className="chaos-control">
                    <label className="check">
                        <input
                            type="checkbox"
                            checked={form.data.fail_after_commit}
                            onChange={(event) => form.setData('fail_after_commit', event.target.checked)}
                        />
                        Fail completion follow-up
                    </label>
                    <p>The to-do stays complete. Retry acknowledges the failure and keeps completed steps.</p>
                </div>
                <div className="chaos-footer">
                    <p>Use Protect on any to-do, then Delete to see cancellation.</p>
                    <button className="button primary" disabled={form.processing || !form.isDirty}>
                        {form.processing ? 'Saving…' : 'Save settings'}
                    </button>
                </div>
            </form>
        </section>
    );
}

function ActionSelect({
    id,
    actions,
    value,
    onChange,
}: {
    id: string;
    actions: string[];
    value: string | null;
    onChange: (value: string | null) => void;
}) {
    return (
        <select id={id} value={value ?? ''} onChange={(event) => onChange(event.target.value || null)}>
            <option value="">Off</option>
            {actions.map((action) => (
                <option key={action} value={action}>
                    {action}
                </option>
            ))}
        </select>
    );
}
