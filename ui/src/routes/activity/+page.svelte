<script lang="ts">
	import { api, type BonfireEvent } from '#lib/api.ts';
	import { live } from '#lib/live.svelte.ts';
	import { when } from '#lib/format.ts';

	let events = $state<BonfireEvent[]>([]);
	let level = $state('all');
	let kind = $state('all');
	let done = $state(false);

	$effect(() => {
		api.get<BonfireEvent[]>('/events?limit=200').then((e) => (events = e));
		return live.on((m) => {
			if (m.type === 'event') {
				const { type: _t, ...ev } = m;
				events = [ev, ...events];
			}
		});
	});
	async function more() {
		const last = events.at(-1);
		const older = await api.get<BonfireEvent[]>(`/events?limit=200&before=${last?.id ?? ''}`);
		if (older.length < 200) done = true;
		events = [...events, ...older];
	}
	const kinds = $derived([...new Set(events.map((e) => e.kind))].sort());
	const shown = $derived(events.filter((e) => (level === 'all' || e.level === level) && (kind === 'all' || e.kind === kind)));
	const dot = { error: 'bg-red-400', warning: 'bg-amber-400', success: 'bg-emerald-400', info: 'bg-sky-400' };
</script>

<div class="mx-auto max-w-5xl space-y-5 p-6">
	<div class="flex flex-wrap items-center gap-2">
		<h1 class="mr-4 text-xl font-semibold">Activity</h1>
		<select class="input w-auto py-1.5 text-xs" bind:value={level}>
			<option value="all">All levels</option><option value="error">Errors</option><option value="warning">Warnings</option><option value="success">Success</option><option value="info">Info</option>
		</select>
		<select class="input w-auto py-1.5 text-xs" bind:value={kind}>
			<option value="all">Everything</option>
			{#each kinds as k (k)}<option value={k}>{k}</option>{/each}
		</select>
	</div>
	<div class="card divide-y divide-ash-800/60">
		{#each shown as e (e.id)}
			<div class="flex gap-3 px-5 py-3 text-sm">
				<span class="mt-1.5 size-2 shrink-0 rounded-full {dot[e.level]}"></span>
				<div class="min-w-0 flex-1">
					<p>{e.message}</p>
					<p class="text-xs text-ash-500">{when(e.ts)} · {e.kind}{#if e.game_id} · <a class="hover:text-ash-300" href="/library/{e.game_id}">game</a>{/if}</p>
				</div>
			</div>
		{:else}
			<p class="px-5 py-12 text-center text-ash-400">Nothing yet.</p>
		{/each}
	</div>
	{#if events.length >= 200 && !done}<button class="btn-secondary mx-auto flex" onclick={more}>Load older</button>{/if}
</div>
