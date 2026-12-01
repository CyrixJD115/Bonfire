<!-- Ctrl/⌘+K: jump to any game or page, or run an action. -->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { fade, fly } from 'svelte/transition';
	import { api, type Game } from '#lib/api.ts';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { prefs, themes } from '#lib/prefs.svelte.ts';
	import { launcherLabel } from '#lib/format.ts';
	import GameArt from './GameArt.svelte';
	import { CornerDownLeft, Search } from '@lucide/svelte';

	let { open = $bindable(false), admin = false }: { open?: boolean; admin?: boolean } = $props();
	let q = $state('');
	let sel = $state(0);
	let games = $state<Game[]>([]);
	let input = $state<HTMLInputElement | null>(null);

	interface Item {
		kind: 'game' | 'page' | 'action';
		label: string;
		hint?: string;
		game?: Game;
		run: () => void;
	}

	const pages: [string, string][] = [
		['Overview', '/'],
		['Library', '/library'],
		['Backups', '/backups'],
		['Activity', '/activity'],
		['Sources', '/sources'],
		['Devices & hub', '/devices'],
		['Settings', '/settings'],
		['Appearance', '/settings#appearance']
	];

	const actions = $derived<Item[]>([
		...(admin
			? [
					{ kind: 'action' as const, label: 'Scan for games', hint: 'Rescan every launcher', run: () => attempt(() => api.post('/scan'), 'Scan started') },
					{ kind: 'action' as const, label: 'Back up all changed games', run: () => attempt(() => api.post('/backup-all'), 'Backing up') },
					{
						kind: 'action' as const,
						label: live.status.paused ? 'Resume automatic backups' : 'Pause automatic backups',
						run: () => attempt(() => api.put('/watch', { paused: !live.status.paused }))
					},
					{ kind: 'page' as const, label: 'Users', hint: 'Accounts on this hub', run: () => goto('/users') }
				]
			: []),
		...themes.map((t) => ({ kind: 'action' as const, label: `Theme: ${t.label}`, run: () => prefs.set({ theme: t.id }) })),
		{
			kind: 'action',
			label: prefs.value.glass ? 'Turn glass effect off' : 'Turn glass effect on',
			run: () => prefs.set({ glass: !prefs.value.glass })
		}
	]);

	function score(text: string, query: string): number {
		const t = text.toLowerCase();
		const s = query.toLowerCase().trim();
		if (!s) return 1;
		if (t.startsWith(s)) return 3;
		if (t.includes(s)) return 2;
		// Letters in order (fuzzy).
		let i = 0;
		for (const c of t) if (c === s[i]) i++;
		return i === s.length ? 1 : 0;
	}

	const items = $derived.by<Item[]>(() => {
		const all: Item[] = [
			...games.map((g) => ({
				kind: 'game' as const,
				label: g.title,
				hint: launcherLabel[g.launcher] ?? g.launcher,
				game: g,
				run: () => goto(`/library/${g.id}`)
			})),
			...pages.map(([label, href]) => ({ kind: 'page' as const, label, hint: 'Go to', run: () => goto(href) })),
			...actions
		];
		return all
			.map((it) => ({ it, s: score(it.label, q) }))
			.filter((x) => x.s > 0)
			.sort((a, b) => b.s - a.s)
			.slice(0, q ? 12 : 9)
			.map((x) => x.it);
	});

	$effect(() => {
		if (open) {
			q = '';
			sel = 0;
			api.get<Game[]>('/games').then((g) => (games = g.filter((x) => !x.hidden)));
			setTimeout(() => input?.focus(), 10);
		}
	});
	$effect(() => {
		q;
		sel = 0;
	});

	function key(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
			e.preventDefault();
			open = !open;
			return;
		}
		if (!open) return;
		if (e.key === 'Escape') open = false;
		else if (e.key === 'ArrowDown') {
			e.preventDefault();
			sel = Math.min(sel + 1, items.length - 1);
		} else if (e.key === 'ArrowUp') {
			e.preventDefault();
			sel = Math.max(sel - 1, 0);
		} else if (e.key === 'Enter' && items[sel]) {
			e.preventDefault();
			choose(items[sel]);
		}
	}

	function choose(it: Item) {
		open = false;
		it.run();
	}
</script>

<svelte:window onkeydown={key} />

{#if open}
	<div class="fixed inset-0 z-[60] flex items-start justify-center bg-black/60 p-4 pt-[14vh] backdrop-blur-sm" transition:fade={{ duration: 120 }} role="presentation" onclick={(e) => e.target === e.currentTarget && (open = false)}>
		<div class="card w-full max-w-xl overflow-hidden bg-ash-900" transition:fly={{ y: -12, duration: 180 }} role="dialog" aria-label="Command palette">
			<div class="flex items-center gap-3 border-b border-ash-800 px-4">
				<Search size={17} class="text-ash-500" />
				<input bind:this={input} bind:value={q} class="flex-1 bg-transparent py-3.5 text-[15px] outline-none placeholder:text-ash-500" placeholder="Search games, pages and actions…" />
				<kbd class="rounded border border-ash-700 px-1.5 text-[10px] text-ash-500">ESC</kbd>
			</div>
			<ul class="max-h-[50vh] overflow-y-auto p-1.5">
				{#each items as it, i (it.kind + it.label)}
					<li>
						<button
							class="flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left text-sm transition-colors {i === sel ? 'bg-ember-600/15 text-ash-50' : 'text-ash-300'}"
							onmouseenter={() => (sel = i)}
							onclick={() => choose(it)}
						>
							{#if it.game}
								<GameArt id={it.game.id} title={it.game.title} has={it.game.has_art} class="h-9 w-7 shrink-0 rounded" />
							{:else}
								<span class="flex h-9 w-7 items-center justify-center text-[10px] tracking-wide text-ash-500 uppercase">{it.kind === 'page' ? '→' : '⚡'}</span>
							{/if}
							<span class="flex-1 truncate">{it.label}</span>
							{#if it.hint}<span class="text-xs text-ash-500">{it.hint}</span>{/if}
							{#if i === sel}<CornerDownLeft size={13} class="text-ash-500" />{/if}
						</button>
					</li>
				{:else}
					<li class="px-3 py-6 text-center text-sm text-ash-500">Nothing matches “{q}”.</li>
				{/each}
			</ul>
		</div>
	</div>
{/if}
