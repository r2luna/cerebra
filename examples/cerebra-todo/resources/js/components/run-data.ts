export type State = 'pending' | 'running' | 'done' | 'skipped' | 'cancelled' | 'queued' | 'failed' | 'sleeping';

export interface RecordedEvent {
    id: number;
    run_id: string;
    parent_run_id: string | null;
    procedure: string;
    action: string | null;
    state: State;
    occurred_ms: number;
    payload: Record<string, unknown> | null;
    message: string | null;
    committed: boolean | null;
}

export interface Plan {
    name: string;
    label: string;
    steps: string[];
}

export interface DurableRun {
    id: string;
    workflow: string;
    status: string;
    created_at: string;
    wake_at: string | null;
    purged: boolean;
}

export interface DurableStep {
    id: number;
    run_id: string;
    kind: string;
    name: string;
    status: string;
    tries: number;
    started_at: string;
    finished_at: string | null;
}

export interface Workers {
    pending: {
        id: number;
        name: string | null;
        queue: string;
        attempts: number;
        reserved_at: string | null;
        available_at: string;
    }[];
    failed: { id: number; name: string | null; queue: string; failed_at: string }[];
    durable: DurableRun[];
    durable_steps: DurableStep[];
}

export interface Run {
    id: string;
    procedure: string;
    parent: string | null;
    start: number;
    events: RecordedEvent[];
    durable?: DurableRun;
}

export function collectRuns(events: RecordedEvent[], durable: DurableRun[]) {
    const runs = new Map<string, Run>();
    for (const event of events) {
        let run = runs.get(event.run_id);
        if (!run) {
            run = {
                id: event.run_id,
                procedure: event.procedure,
                parent: event.parent_run_id,
                start: event.occurred_ms,
                events: [],
            };
            runs.set(run.id, run);
        }
        run.events.push(event);
    }
    for (const entry of durable) {
        const run = runs.get(entry.id);
        if (run) {
            run.durable = entry;
        } else {
            runs.set(entry.id, {
                id: entry.id,
                procedure: entry.workflow,
                parent: null,
                start: Date.parse(entry.created_at),
                events: [],
                durable: entry,
            });
        }
    }
    return [...runs.values()].sort((a, b) => b.start - a.start || b.id.localeCompare(a.id));
}

export function workerStatus(status: string): State {
    switch (status) {
        case 'completed':
            return 'done';
        case 'failed':
            return 'failed';
        case 'cancelled':
            return 'cancelled';
        case 'sleeping':
        case 'waiting':
        case 'retrying':
            return 'sleeping';
        case 'running':
            return 'running';
        default:
            return 'pending';
    }
}

export function runState(run: Run): State {
    if (run.durable) return workerStatus(run.durable.status);
    const last = run.events.findLast((event) => !event.action);
    if (last?.state === 'done' && run.events.some((event) => event.state === 'cancelled')) return 'cancelled';
    return last?.state ?? 'pending';
}

export function shortAction(name: string) {
    return name.split('::').at(-1) ?? name;
}

export function clock(time: string | number) {
    return new Date(time).toLocaleTimeString([], { hour12: false });
}

export function duration(ms: number) {
    return ms < 1000 ? `${Math.max(ms, 0)} ms` : `${(ms / 1000).toFixed(1)} s`;
}
