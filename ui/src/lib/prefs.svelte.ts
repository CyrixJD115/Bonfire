// Look-and-feel preferences: applied to <html> at once, kept in localStorage (instant on the
// next load) and saved to the signed-in user's account (they follow you across devices).
import { api } from './api.ts';

export type Theme = 'harbor' | 'ember' | 'midnight' | 'abyss' | 'verdant' | 'amethyst' | 'dusk' | 'daylight';
export type Backdrop = 'embers' | 'aurora' | 'ashfall' | 'stars' | 'grid' | 'none';

export interface Prefs {
	theme: Theme;
	accent: string;
	backdrop: Backdrop;
	/** 0–100: particle count / opacity of the backdrop. */
	intensity: number;
	glass: boolean;
	motion: 'auto' | 'reduce' | 'full';
	density: 'compact' | 'normal' | 'cozy';
	/** Library: grid of covers or a dense table. */
	libraryView: 'grid' | 'list';
}

export const themes: { id: Theme; label: string; swatch: [string, string, string] }[] = [
	{ id: 'harbor', label: 'Harbor', swatch: ['#121d29', '#20364a', '#38bdf8'] },
	{ id: 'ember', label: 'Ember', swatch: ['#181412', '#2a2420', '#f97316'] },
	{ id: 'midnight', label: 'Midnight', swatch: ['#131926', '#222a38', '#60a5fa'] },
	{ id: 'abyss', label: 'Abyss (OLED)', swatch: ['#000000', '#1c1c1c', '#e5e5e5'] },
	{ id: 'verdant', label: 'Verdant', swatch: ['#131c17', '#213027', '#34d399'] },
	{ id: 'amethyst', label: 'Amethyst', swatch: ['#1a1521', '#2e2538', '#a78bfa'] },
	{ id: 'dusk', label: 'Dusk', swatch: ['#1f1211', '#33201d', '#fb7185'] },
	{ id: 'daylight', label: 'Daylight', swatch: ['#f8f5f2', '#e6e0da', '#ea580c'] }
];

export const accents: { label: string; value: string }[] = [
	{ label: 'Ember', value: '#f97316' },
	{ label: 'Crimson', value: '#ef4444' },
	{ label: 'Gold', value: '#eab308' },
	{ label: 'Estus', value: '#f59e0b' },
	{ label: 'Moss', value: '#22c55e' },
	{ label: 'Teal', value: '#14b8a6' },
	{ label: 'Sky', value: '#38bdf8' },
	{ label: 'Royal', value: '#6366f1' },
	{ label: 'Violet', value: '#a855f7' },
	{ label: 'Rose', value: '#f43f5e' }
];

export const backdrops: { id: Backdrop; label: string; hint: string }[] = [
	{ id: 'embers', label: 'Embers', hint: 'Sparks rising from a bonfire' },
	{ id: 'aurora', label: 'Aurora', hint: 'Slow drifting colour' },
	{ id: 'ashfall', label: 'Ashfall', hint: 'Grey flakes drifting down' },
	{ id: 'stars', label: 'Starlight', hint: 'Twinkling night sky' },
	{ id: 'grid', label: 'Grid', hint: 'Retro horizon grid' },
	{ id: 'none', label: 'None', hint: 'Plain and quiet' }
];

const defaults: Prefs = {
	theme: 'harbor',
	accent: '#289ce5',
	backdrop: 'none',
	intensity: 55,
	glass: true,
	motion: 'auto',
	density: 'normal',
	libraryView: 'grid'
};

const KEY = 'bonfire.prefs';

function load(): Prefs {
	try {
		return { ...defaults, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') };
	} catch {
		return { ...defaults };
	}
}

class PrefsStore {
	value = $state<Prefs>(typeof localStorage === 'undefined' ? { ...defaults } : load());
	private timer: ReturnType<typeof setTimeout> | null = null;
	private synced = false;

	apply() {
		const r = document.documentElement;
		const v = this.value;
		r.dataset.theme = v.theme;
		r.dataset.glass = v.glass ? 'on' : 'off';
		r.dataset.motion = v.motion;
		r.dataset.density = v.density;
		r.style.setProperty('--accent', v.accent);
	}

	/** Whether animations should run (user choice, else the OS setting). */
	get animate(): boolean {
		if (this.value.motion === 'reduce') return false;
		if (this.value.motion === 'full') return true;
		return !window.matchMedia('(prefers-reduced-motion: reduce)').matches;
	}

	set(patch: Partial<Prefs>) {
		this.value = { ...this.value, ...patch };
		localStorage.setItem(KEY, JSON.stringify(this.value));
		this.apply();
		if (!this.synced) return;
		if (this.timer) clearTimeout(this.timer);
		this.timer = setTimeout(() => api.patch('/me', { prefs: { ui: this.value } }).catch(() => {}), 600);
	}

	/** After sign-in: the account's saved look wins over this browser's. */
	async sync() {
		try {
			const me = await api.get<{ prefs: { ui?: Partial<Prefs> } }>('/me');
			if (me.prefs?.ui) {
				this.value = { ...defaults, ...me.prefs.ui };
				localStorage.setItem(KEY, JSON.stringify(this.value));
				this.apply();
			}
		} catch {
			/* offline or signed out */
		}
		this.synced = true;
	}

	reset() {
		this.set({ ...defaults });
	}
}

export const prefs = new PrefsStore();
