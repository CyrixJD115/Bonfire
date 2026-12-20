// Live engine state over the WebSocket, plus a tiny toast queue.
import { api, type BonfireEvent, type EngineStatus } from './api.ts';

type Listener = (msg: LiveMsg) => void;
export type LiveMsg =
	| ({ type: 'status' } & EngineStatus)
	| ({ type: 'event' } & BonfireEvent)
	| { type: 'game'; id: number }
	| { type: 'artwork'; id: number }
	| { type: 'changes'; id: number }
	| { type: 'sync'; id: number; state: string }
	| { type: 'new_games'; ids: number[] }
	| { type: 'notifications_read'; through: number; user_id: number }
	| { type: 'library' };

const emptyStatus: EngineStatus = {
	scanning: false,
	backing_up: [],
	restoring: [],
	last_scan_at: null,
	watching: 0,
	running_games: [],
	pending_games: [],
	paused: false,
	hub_connected: null,
	moving: null,
	remote_newer: 0,
	conflicts: 0
};

class Live {
	status = $state<EngineStatus>({ ...emptyStatus });
	connected = $state(false);
	artRevision = $state<Record<number, number>>({});
	artChanged(id: number) {
		this.artRevision[id] = (this.artRevision[id] ?? 0) + 1;
	}
	events = $state<BonfireEvent[]>([]);
	private listeners = new Set<Listener>();
	private ws: WebSocket | null = null;
	private retry = 1000;
	private retryTimer?: ReturnType<typeof setTimeout>;

	disconnect() {
		clearTimeout(this.retryTimer);
		if (this.ws) {
			this.ws.onclose = this.ws.onmessage = null;
			this.ws.close();
			this.ws = null;
		}
		this.connected = false;
		this.events = [];
		this.status = { ...emptyStatus };
	}

	connect() {
		if (this.ws) return;
		const proto = location.protocol === 'https:' ? 'wss' : 'ws';
		const ws = new WebSocket(`${proto}://${location.host}/api/v1/ws`);
		this.ws = ws;
		ws.onopen = () => {
			this.connected = true;
			this.retry = 1000;
		};
		ws.onmessage = (e) => {
			let msg: LiveMsg;
			try {
				msg = JSON.parse(e.data);
			} catch {
				return;
			}
			if (msg.type === 'artwork') this.artChanged(msg.id);
			if (msg.type === 'status') {
				const { type: _t, ...rest } = msg;
				this.status = rest;
			} else if (msg.type === 'event') {
				const { type: _t, ...ev } = msg;
				this.events = [ev, ...this.events].slice(0, 200);
				if (ev.level === 'error' || ev.level === 'warning' || ev.kind === 'restore') {
					toasts.push(ev.message, ev.level === 'success' ? 'success' : ev.level);
				}
			}
			for (const l of this.listeners) l(msg);
		};
		ws.onclose = () => {
			this.connected = false;
			this.ws = null;
			this.retryTimer = setTimeout(() => this.connect(), this.retry);
			this.retry = Math.min(this.retry * 2, 15000);
		};
	}

	on(l: Listener) {
		this.listeners.add(l);
		return () => this.listeners.delete(l);
	}
}

export const live = new Live();

export interface Toast {
	id: number;
	text: string;
	kind: 'info' | 'success' | 'warning' | 'error';
}

class Toasts {
	items = $state<Toast[]>([]);
	private n = 0;
	push(text: string, kind: Toast['kind'] = 'info') {
		const id = ++this.n;
		this.items = [...this.items, { id, text, kind }];
		setTimeout(() => this.dismiss(id), kind === 'error' ? 8000 : 4500);
	}
	dismiss(id: number) {
		this.items = this.items.filter((t) => t.id !== id);
	}
}

export const toasts = new Toasts();

/** Run an async action and surface failures as a toast. */
export async function attempt<T>(fn: () => Promise<T>, ok?: string): Promise<T | undefined> {
	try {
		const r = await fn();
		if (ok) toasts.push(ok, 'success');
		return r;
	} catch (e) {
		toasts.push(e instanceof Error ? e.message : String(e), 'error');
		return undefined;
	}
}

export async function backUp(id: number, force = false) {
	const r = await attempt(() => api.post<{title:string;status:string;message:string}>(`/games/${id}/backup`, { force }));
	if (!r) return;
	if (r.status === 'created') toasts.push(`Backed up ${r.title}`, 'success');
	else if (r.status === 'unchanged') toasts.push(r.message);
	else if (!toasts.items.some((t) => t.text === r.message)) toasts.push(r.message, r.status === 'error' ? 'error' : 'warning');
	return r;
}
