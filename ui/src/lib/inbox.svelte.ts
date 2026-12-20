import { api, type AuthStatus, type BonfireEvent } from './api.ts';
import { attempt, live } from './live.svelte.ts';

class Inbox {
	events = $state<BonfireEvent[]>([]);
	through = $state(0);
	unread = $derived(this.events.filter((ev) => ev.id > this.through).length);
	error = $state('');
	auth = $state<AuthStatus | null>(null);
	private revision = 0;

	reset() {
		this.revision++;
		this.events = [];
		this.through = 0;
		this.auth = null;
		this.error = '';
	}

	async load() {
		const revision = ++this.revision;
		try {
			const data = await api.get<{ through: number; events: BonfireEvent[] }>('/notifications');
			if (this.revision !== revision) return;
			this.events = data.events;
			this.through = Math.max(data.through, this.through);
			this.error = '';
		} catch (e) {
			if (this.revision === revision) this.error = String(e);
		}
	}

	listen() {
		this.load();
		let timer: ReturnType<typeof setTimeout>;
		const off = live.on((m) => {
			if (m.type === 'event' || m.type === 'library') {
				clearTimeout(timer);
				timer = setTimeout(() => this.load(), 250);
			}
			if (m.type === 'notifications_read') this.through = Math.max(this.through, m.through);
		});
		return () => { off(); clearTimeout(timer); };
	}

	async markRead() {
		const through = this.events[0]?.id;
		if (!through) return;
		const result = await attempt(() => api.put<{ through: number }>('/notifications', { through }));
		if (result) this.through = Math.max(this.through, result.through);
	}
}

export const inbox = new Inbox();
