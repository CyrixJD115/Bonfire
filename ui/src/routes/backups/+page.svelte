<script lang="ts">
	import { page } from '$app/state';
	import { api, type Backup } from '#lib/api.ts';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { ago, bytes, triggerLabel, when } from '#lib/format.ts';
	import { CircleCheck, Cloud, Download, Pin, Trash2, TriangleAlert } from '@lucide/svelte';

	let backups = $state<Backup[]>([]);
	let q = $state('');
	let status = $state(page.url.searchParams.get('status') ?? 'all');
	let source = $state('all');
	let verifying = $state(false);

	const load = async () => (backups = await api.get<Backup[]>('/backups?limit=2000'));
	$effect(() => {
		load();
		return live.on((m) => {
			if (m.type === 'game' || m.type === 'library') load();
		});
	});

	const shown = $derived(
		backups
			.filter((b) => status === 'all' || b.status === status)
			.filter((b) => source === 'all' || (source === 'local' ? b.source === 'local' : b.source !== 'local'))
			.filter((b) => !q || b.game_title.toLowerCase().includes(q.toLowerCase()))
	);
	const total = $derived(shown.reduce((a, b) => a + b.size, 0));

	async function verifyAll() {
		verifying = true;
		for (const b of shown) await attempt(() => api.post(`/backups/${b.id}/verify`));
		verifying = false;
		load();
	}
</script>

<div class="mx-auto max-w-7xl space-y-5 p-6">
	<div class="flex flex-wrap items-center gap-2">
		<h1 class="mr-4 text-xl font-semibold">Backups</h1>
		<input class="input w-64 py-1.5 text-xs" placeholder="Filter by game…" bind:value={q} />
		<select class="input w-auto py-1.5 text-xs" bind:value={status}>
			<option value="all">Any status</option><option value="ok">Not verified</option><option value="verified">Verified</option>
			<option value="corrupt">Corrupt</option><option value="missing">Missing</option>
		</select>
		<select class="input w-auto py-1.5 text-xs" bind:value={source}>
			<option value="all">All devices</option><option value="local">This device</option><option value="other">Other devices</option>
		</select>
		<div class="flex-1"></div>
		<span class="text-xs text-ash-400">{shown.length} backups · {bytes(total)}</span>
		<button class="btn-secondary btn-sm" disabled={verifying || !shown.length} onclick={verifyAll}><CircleCheck size={14} /> {verifying ? 'Verifying…' : 'Verify shown'}</button>
	</div>
	<div class="card overflow-hidden">
		<table class="w-full text-sm">
			<thead class="border-b border-ash-800 text-left text-xs text-ash-400 uppercase">
				<tr>
					<th class="px-4 py-2.5 font-medium">Game</th><th class="px-4 py-2.5 font-medium">When</th>
					<th class="px-4 py-2.5 font-medium">Why</th><th class="px-4 py-2.5 font-medium">Device</th>
					<th class="px-4 py-2.5 text-right font-medium">Size</th><th class="px-4 py-2.5 font-medium">Status</th><th></th>
				</tr>
			</thead>
			<tbody>
				{#each shown as b (b.id)}
					<tr class="border-b border-ash-800/60 last:border-0 hover:bg-ash-850">
						<td class="px-4 py-2"><a href="/library/{b.game_id}" class="font-medium hover:text-ember-300">{b.game_title}</a> <span class="text-xs text-ash-500">#{b.generation}</span>{#if b.pinned}<Pin size={12} class="ml-1 inline fill-ember-400 text-ember-400" />{/if}</td>
						<td class="px-4 py-2 text-ash-300" title={when(b.created_at)}>{ago(b.created_at)}</td>
						<td class="px-4 py-2 text-ash-400">{triggerLabel[b.trigger] ?? b.trigger}</td>
						<td class="px-4 py-2 text-ash-400">{b.device_name}{#if b.hub_id}<Cloud size={12} class="ml-1 inline text-sky-400" />{/if}</td>
						<td class="px-4 py-2 text-right text-ash-300">{bytes(b.size)}</td>
						<td class="px-4 py-2">
							{#if b.status === 'verified'}<span class="chip border-emerald-800 text-emerald-300"><CircleCheck size={11} /> verified</span>
							{:else if b.status === 'ok'}<span class="text-xs text-ash-500">ok</span>
							{:else}<span class="chip border-red-800 text-red-300"><TriangleAlert size={11} /> {b.status}</span>{/if}
						</td>
						<td class="px-4 py-2 text-right whitespace-nowrap">
							<a class="btn-ghost btn-sm" href="/api/v1/backups/{b.id}/download" title="Download"><Download size={14} /></a>
							<button class="btn-ghost btn-sm hover:text-red-300" title="Delete" onclick={() => confirm(`Delete this backup of ${b.game_title}?`) && attempt(() => api.del(`/backups/${b.id}`), 'Deleted').then(load)}><Trash2 size={14} /></button>
						</td>
					</tr>
				{:else}
					<tr><td colspan="7" class="px-4 py-12 text-center text-ash-400">No backups match.</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
</div>
