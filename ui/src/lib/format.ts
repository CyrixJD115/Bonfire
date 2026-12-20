export function bytes(n: number | null | undefined): string {
	if (!n) return '0 B';
	const units = ['B', 'KB', 'MB', 'GB', 'TB'];
	let v = n;
	let u = 0;
	while (v >= 1024 && u < units.length - 1) {
		v /= 1024;
		u++;
	}
	return u === 0 ? `${n} B` : `${v.toFixed(v < 10 ? 1 : 0)} ${units[u]}`;
}

export function ago(iso: string | null | undefined): string {
	if (!iso) return 'never';
	const t = new Date(iso).getTime();
	if (Number.isNaN(t)) return iso;
	const s = Math.round((Date.now() - t) / 1000);
	if (s < 45) return 'just now';
	const m = Math.round(s / 60);
	if (m < 60) return `${m} min ago`;
	const h = Math.round(m / 60);
	if (h < 24) return `${h} h ago`;
	const d = Math.round(h / 24);
	if (d < 30) return `${d} day${d === 1 ? '' : 's'} ago`;
	return new Date(t).toLocaleDateString();
}

export function when(iso: string | null | undefined): string {
	if (!iso) return '—';
	const d = new Date(iso);
	return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
}

export const launcherLabel: Record<string, string> = {
	steam: 'Steam',
	heroic: 'Heroic',
	lutris: 'Lutris',
	bottles: 'Bottles',
	legendary: 'Legendary',
	epic: 'Epic Games',
	gog: 'GOG Galaxy',
	itch: 'itch.io',
	recomp: 'RecompLauncher',
	emulator: 'Emulator',
	minecraft: 'Minecraft',
	wine: 'Wine',
	custom: 'Custom'
};

export const statusInfo: Record<string, { label: string; cls: string; dot: string }> = {
	protected: { label: 'Protected', cls: 'border-emerald-800/70 bg-emerald-950/50 text-emerald-300', dot: 'bg-emerald-400' },
	changed: { label: 'Changed', cls: 'border-amber-800/70 bg-amber-950/50 text-amber-300', dot: 'bg-amber-400' },
	unprotected: { label: 'Not backed up', cls: 'border-red-900/70 bg-red-950/40 text-red-300', dot: 'bg-red-400' },
	no_saves: { label: 'No saves found', cls: 'border-ash-700 bg-ash-850 text-ash-400', dot: 'bg-ash-500' }
};

export const triggerLabel: Record<string, string> = {
	manual: 'Manual',
	change: 'Saves changed',
	exit: 'Game closed',
	schedule: 'Scheduled',
	'pre-restore': 'Before restore',
	cli: 'Command line',
	checkpoint: 'In-game checkpoint',
	'manual-checkpoint': 'Your checkpoint',
	startup: 'On startup'
};

/** `3h 12m`, `45m`, `—`. */
export function duration(seconds: number | null | undefined): string {
	if (!seconds || seconds < 1) return '—';
	const h = Math.floor(seconds / 3600);
	const m = Math.round((seconds % 3600) / 60);
	if (h >= 100) return `${h.toLocaleString()} h`;
	if (h) return `${h}h ${m.toString().padStart(2, '0')}m`;
	return m ? `${m}m` : `${Math.round(seconds)}s`;
}

export function fromUnix(t: number | null | undefined): string | null {
	return t ? new Date(t * 1000).toISOString() : null;
}

export const originLabel: Record<string, string> = {
	manifest: 'Ludusavi',
	launcher: 'Launcher',
	steam_cloud: 'Steam Cloud',
	steam_autocloud: 'Steam Auto-Cloud',
	user: 'Added by you',
	registry: 'Windows registry'
};

/** Steam Deck compatibility categories (appinfo `steam_deck_compatibility/category`). */
export const deckLabel: Record<number, { label: string; cls: string }> = {
	0: { label: 'Unknown', cls: 'text-ash-400' },
	1: { label: 'Unsupported', cls: 'text-red-300' },
	2: { label: 'Playable', cls: 'text-amber-300' },
	3: { label: 'Verified', cls: 'text-emerald-300' }
};

/** ProtonDB tiers and their colours. */
export const tierInfo: Record<string, string> = {
	platinum: 'border-slate-300/50 bg-slate-200/10 text-slate-200',
	gold: 'border-amber-600/60 bg-amber-500/10 text-amber-300',
	silver: 'border-zinc-500/60 bg-zinc-400/10 text-zinc-300',
	bronze: 'border-orange-800/60 bg-orange-900/20 text-orange-300',
	borked: 'border-red-800/60 bg-red-950/40 text-red-300',
	native: 'border-emerald-700/60 bg-emerald-950/40 text-emerald-300',
	pending: 'border-ash-700 bg-ash-850 text-ash-400'
};

export function plural(n: number, word: string): string {
	return `${n.toLocaleString()} ${word}${n === 1 ? '' : 's'}`;
}
