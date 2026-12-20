<script lang="ts">
	import { page } from '$app/state';
	import { api, type Game } from '#lib/api.ts';
	import { backUp, attempt, live } from '#lib/live.svelte.ts';
	import { ago, bytes, launcherLabel, statusInfo } from '#lib/format.ts';
	import LibraryHero from '#lib/components/LibraryHero.svelte';
	import GameArt from '#lib/components/GameArt.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import { CirclePlay, Hourglass, LayoutGrid, List, LoaderCircle, ShieldCheck, Star } from '@lucide/svelte';
	import { flip } from 'svelte/animate';
	import { scale } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { prefs } from '#lib/prefs.svelte.ts';

	// Tilt the hovered cover toward the pointer.
	function tilt(node: HTMLElement) {
		const move = (e: PointerEvent) => {
			if (!prefs.animate) return;
			const r = node.getBoundingClientRect();
			const x = (e.clientX - r.left) / r.width - 0.5;
			const y = (e.clientY - r.top) / r.height - 0.5;
			node.style.transform = `perspective(700px) rotateY(${x * 10}deg) rotateX(${-y * 10}deg) translateY(-4px)`;
			node.style.setProperty('--mx', `${(x + 0.5) * 100}%`);
			node.style.setProperty('--my', `${(y + 0.5) * 100}%`);
		};
		const leave = () => (node.style.transform = '');
		node.addEventListener('pointermove', move);
		node.addEventListener('pointerleave', leave);
		return { destroy: () => { node.removeEventListener('pointermove', move); node.removeEventListener('pointerleave', leave); } };
	}

	let games = $state<Game[]>([]);
	let loaded = $state(false);
	let q = $state(page.url.searchParams.get('q') ?? '');
	let status = $state(page.url.searchParams.get('status') ?? 'all');
	let launcher = $state('all');
	let sort = $state<'title' | 'recent' | 'size' | 'status'>('title');
	let view = $state<'grid' | 'list'>((typeof localStorage !== 'undefined' && (localStorage.getItem('bf-view') as 'grid' | 'list')) || 'grid');
	let showHidden = $state(false);
	let showMissing = $state(false);

	const load = async () => {
		games = await api.get<Game[]>('/games');
		loaded = true;
	};
	$effect(() => {
		load();
		return live.on((m) => {
			if (m.type === 'library') load();
			if (m.type === 'game') api.get<{ game: Game }>(`/games/${m.id}`).then((r) => (games = games.map((g) => (g.id === m.id ? r.game : g))));
		});
	});
	$effect(() => {
		q = page.url.searchParams.get('q') ?? '';
	});
	$effect(() => localStorage.setItem('bf-view', view));

	const launchers = $derived([...new Set(games.map((g) => g.launcher))].sort());
	const order = { unprotected: 0, changed: 1, protected: 2, no_saves: 3 } as Record<string, number>;
	const shown = $derived(
		games
			.filter((g) => showHidden || !g.hidden)
			.filter((g) => showMissing || g.installed || g.custom || g.backup_count > 0)
			.filter((g) => status === 'all' || g.status === status)
			.filter((g) => launcher === 'all' || g.launcher === launcher)
			.filter((g) => !q || g.title.toLowerCase().includes(q.toLowerCase()))
			.sort((a, b) => {
				if (a.favorite !== b.favorite) return a.favorite ? -1 : 1;
				if (sort === 'recent') return (b.last_backup_at ?? '').localeCompare(a.last_backup_at ?? '');
				if (sort === 'size') return b.save_bytes - a.save_bytes;
				if (sort === 'status') return (order[a.status] ?? 9) - (order[b.status] ?? 9) || a.title.localeCompare(b.title);
				return a.title.localeCompare(b.title);
			})
	);
	const count = (s: string) => games.filter((g) => !g.hidden && (g.installed || g.custom || g.backup_count > 0) && (s === 'all' || g.status === s)).length;
	const backup = (g: Game) => backUp(g.id);
</script>

<div class="mx-auto max-w-[1600px] space-y-5 p-6">
	{#if view === 'grid' && shown.length > 0}
		<LibraryHero games={shown} />
	{/if}
	<div class="flex flex-wrap items-center gap-2">
		{#each ['all', 'unprotected', 'changed', 'protected', 'no_saves'] as s (s)}
			<button
				class="chip px-3 py-1.5 text-xs {status === s ? 'border-ember-600 bg-ember-600/20 text-ember-200' : 'border-ash-700 bg-ash-900 text-ash-300 hover:border-ash-600'}"
				onclick={() => (status = s)}
			>
				{s === 'all' ? 'All' : statusInfo[s].label} <span class="text-ash-500">{count(s)}</span>
			</button>
		{/each}
		<select class="input w-auto py-1.5 text-xs" bind:value={launcher}>
			<option value="all">All launchers</option>
			{#each launchers as l (l)}<option value={l}>{launcherLabel[l] ?? l}</option>{/each}
		</select>
		<select class="input w-auto py-1.5 text-xs" bind:value={sort}>
			<option value="title">Sort: name</option>
			<option value="status">Sort: needs backup</option>
			<option value="recent">Sort: last backup</option>
			<option value="size">Sort: save size</option>
		</select>
		<input class="input w-56 py-1.5 text-xs" placeholder="Filter…" bind:value={q} />
		<div class="flex-1"></div>
		<label class="flex items-center gap-1.5 text-xs text-ash-400"><input type="checkbox" bind:checked={showMissing} /> uninstalled</label>
		<label class="flex items-center gap-1.5 text-xs text-ash-400"><input type="checkbox" bind:checked={showHidden} /> hidden</label>
		<div class="flex rounded-lg border border-ash-700">
			<button class="p-1.5 {view === 'grid' ? 'bg-ash-800 text-ash-100' : 'text-ash-400'}" onclick={() => (view = 'grid')} aria-label="Grid"><LayoutGrid size={16} /></button>
			<button class="p-1.5 {view === 'list' ? 'bg-ash-800 text-ash-100' : 'text-ash-400'}" onclick={() => (view = 'list')} aria-label="List"><List size={16} /></button>
		</div>
	</div>

	{#if !loaded}
		<div class="grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-4">{#each Array(12) as _}<div class="skeleton aspect-[2/3]"></div>{/each}</div>
	{:else if shown.length === 0}
		<div class="card px-6 py-16 text-center text-ash-400">
			{games.length === 0 ? 'No games yet. Run a scan, or add a folder under Sources.' : 'No games match these filters.'}
		</div>
	{:else if view === 'grid'}
		<div class="grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-4">
			{#each shown as g (g.id)}
				<div class="group relative" animate:flip={{ duration: prefs.animate ? 320 : 0, easing: cubicOut }} in:scale={{ start: 0.92, duration: prefs.animate ? 260 : 0 }}>
					<a href="/library/{g.id}" use:tilt class="block overflow-hidden rounded-xl border border-ash-800 bg-ash-900 transition-[transform,border-color,box-shadow] duration-200 ease-out hover:border-ember-600/60 hover:shadow-[0_18px_40px_-18px_var(--glow)]">
						<div class="relative aspect-[2/3]">
							<GameArt id={g.id} title={g.title} has={g.has_art} class="absolute inset-0 size-full" />
							<div class="pointer-events-none absolute inset-0 z-10 opacity-0 transition-opacity duration-300 group-hover:opacity-100" style="background: radial-gradient(260px circle at var(--mx, 50%) var(--my, 0%), rgba(255,255,255,.16), transparent 60%)"></div>
							<div class="absolute top-2 left-2"><StatusBadge status={g.status} compact /></div>
							{#if g.favorite}<Star size={14} class="absolute top-2 right-2 fill-amber-400 text-amber-400" />{/if}
							{#if live.status.running_games.includes(g.id)}
								<span class="chip glow-pulse absolute right-2 bottom-2 border-emerald-700 bg-emerald-950/80 text-emerald-300"><CirclePlay size={11} /> Playing</span>
							{:else if live.status.pending_games.includes(g.id)}
								<span class="chip absolute right-2 bottom-2 border-amber-700 bg-amber-950/80 text-amber-300" title="Changes waiting for a backup"><Hourglass size={11} /> Pending</span>
							{/if}
							{#if live.status.backing_up.includes(g.id)}
								<div class="absolute inset-0 flex items-center justify-center bg-black/50"><LoaderCircle class="animate-spin text-ember-300" /></div>
							{/if}
						</div>
						<div class="px-3 py-2.5">
							<p class="truncate text-sm font-medium" title={g.title}>{g.title}</p>
							<p class="truncate text-xs text-ash-400">{launcherLabel[g.launcher] ?? g.launcher} · {g.last_backup_at ? ago(g.last_backup_at) : 'no backup'}</p>
						</div>
					</a>
					{#if g.save_count > 0}
						<button
							class="btn-primary btn-sm absolute right-2 bottom-16 opacity-0 shadow-lg transition group-hover:opacity-100 focus:opacity-100"
							onclick={() => backup(g)}
							disabled={live.status.backing_up.includes(g.id)}
							aria-label="Back up {g.title}"
						>
							<ShieldCheck size={14} />
						</button>
					{/if}
				</div>
			{/each}
		</div>
	{:else}
		<div class="card overflow-hidden">
			<table class="w-full text-sm">
				<thead class="border-b border-ash-800 text-left text-xs text-ash-400 uppercase">
					<tr>
						<th class="px-4 py-2.5 font-medium">Game</th>
						<th class="px-4 py-2.5 font-medium">Status</th>
						<th class="px-4 py-2.5 font-medium">Launcher</th>
						<th class="px-4 py-2.5 text-right font-medium">Saves</th>
						<th class="px-4 py-2.5 text-right font-medium">Backups</th>
						<th class="px-4 py-2.5 font-medium">Last backup</th>
						<th></th>
					</tr>
				</thead>
				<tbody>
					{#each shown as g (g.id)}
						<tr class="border-b border-ash-800/60 last:border-0 hover:bg-ash-850">
							<td class="px-4 py-2">
								<a href="/library/{g.id}" class="flex items-center gap-3">
									<GameArt id={g.id} title={g.title} kind="icon" has={g.artwork?.includes('icon')} class="size-8 shrink-0 rounded" />
									<span class="font-medium">{g.title}</span>
								</a>
							</td>
							<td class="px-4 py-2"><StatusBadge status={g.status} /></td>
							<td class="px-4 py-2 text-ash-300">{launcherLabel[g.launcher] ?? g.launcher}</td>
							<td class="px-4 py-2 text-right text-ash-300">{bytes(g.save_bytes)}</td>
							<td class="px-4 py-2 text-right text-ash-300">{g.backup_count}</td>
							<td class="px-4 py-2 text-ash-400">{ago(g.last_backup_at)}</td>
							<td class="px-4 py-2 text-right">
								{#if g.save_count > 0}
									<button class="btn-ghost btn-sm" onclick={() => backup(g)} disabled={live.status.backing_up.includes(g.id)} aria-label="Back up">
										<ShieldCheck size={14} />
									</button>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>
