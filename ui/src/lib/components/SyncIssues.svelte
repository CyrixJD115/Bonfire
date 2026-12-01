<script lang="ts">
	// Games that changed on another of your devices: a newer save there, or a conflict
	// (changed on both). Each can be settled here; a safety backup is always taken first.
	import { api, type SyncIssue } from '#lib/api.ts';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { ago, bytes } from '#lib/format.ts';
	import { ArrowDownToLine, Copy, LoaderCircle, MonitorSmartphone, ShieldCheck, Split } from '@lucide/svelte';
	import { fly } from 'svelte/transition';

	let { gameId = null, compact = false }: { gameId?: number | null; compact?: boolean } = $props();
	let issues = $state<SyncIssue[]>([]);
	let busy = $state<number | null>(null);
	const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`;

	async function load() {
		try {
			const r = await api.get<{ active: boolean; issues: SyncIssue[] }>('/sync');
			issues = r.issues.filter((i) => gameId === null || i.game_id === gameId);
		} catch {
			issues = [];
		}
	}
	$effect(() => {
		gameId;
		load();
		return live.on((m) => {
			if (m.type === 'sync' || m.type === 'library' || (m.type === 'game' && (gameId === null || m.id === gameId))) load();
		});
	});

	async function resolve(i: SyncIssue, action: 'use_remote' | 'keep_local' | 'keep_both') {
		busy = i.game_id;
		const ok = {
			use_remote: `Using the save from ${i.remote?.device_name ?? 'the other device'} (your current one is kept as a safety backup)`,
			keep_local: "Kept this device's save",
			keep_both: "Kept this device's save; the other one is kept as a pinned backup"
		}[action];
		await attempt(() => api.post(`/games/${i.game_id}/sync`, { action }), ok);
		busy = null;
		load();
	}
</script>

{#each issues as i (i.game_id)}
	{@const conflict = i.state === 'conflict'}
	{@const from = i.remote?.device_name ?? 'another device'}
	<section class="card overflow-hidden {conflict ? 'border-red-900/70' : 'border-sky-900/70'}" in:fly={{ y: -6, duration: 200 }}>
		<div class="flex flex-wrap items-center gap-3 px-5 py-3.5 {conflict ? 'bg-red-950/25' : 'bg-sky-950/25'}">
			{#if conflict}<Split size={18} class="text-red-300" />{:else}<MonitorSmartphone size={18} class="text-sky-300" />{/if}
			<div class="min-w-60 flex-1">
				<p class="font-medium">
					{#if gameId === null}<a href="/library/{i.game_id}" class="hover:underline">{i.title}</a>:{' '}{conflict ? `changed here and on ${from}` : `${from} has a newer save`}
					{:else}{conflict ? `Changed here and on ${from}` : `${from} has a newer save`}{/if}
				</p>
				{#if !compact}
					<p class="text-xs text-ash-400">
						{conflict
							? 'Both devices played since they last agreed. Choose which save continues — the other one is never deleted.'
							: 'This device has not changed since. Taking it replaces the saves here (a safety backup is made first).'}
					</p>
				{/if}
			</div>
			{#if busy === i.game_id}<LoaderCircle size={16} class="animate-spin text-ash-400" />{/if}
		</div>
		<div class="grid gap-3 px-5 py-3 text-sm md:grid-cols-2">
			<div class="rounded-lg border border-ash-800 bg-ash-950/40 px-3 py-2">
				<p class="text-xs text-ash-500">This device</p>
				<p>{i.local ? ago(i.local.created_at) : 'no backup yet'}{i.local_changed ? ' · changed since' : ''}</p>
				{#if i.local}<p class="text-xs text-ash-400">{plural(i.local.file_count, 'file')} · {bytes(i.local.size)}</p>{/if}
			</div>
			<div class="rounded-lg border border-ash-800 bg-ash-950/40 px-3 py-2">
				<p class="text-xs text-ash-500">{from}</p>
				<p>{i.remote ? ago(i.remote.created_at) : '—'}{i.remote?.encrypted ? ' · encrypted' : ''}</p>
				{#if i.remote}<p class="text-xs text-ash-400">{plural(i.remote.file_count, 'file')} · {bytes(i.remote.size)}</p>{/if}
			</div>
		</div>
		<div class="flex flex-wrap gap-2 border-t border-ash-800/70 px-5 py-3">
			{#if i.running || live.status.running_games.includes(i.game_id)}
				<p class="text-sm text-amber-300">Quit the game to settle this.</p>
			{:else if conflict}
				<button class="btn-secondary btn-sm" disabled={busy !== null} onclick={() => resolve(i, 'keep_local')}><ShieldCheck size={13} /> Keep this device's</button>
				<button class="btn-secondary btn-sm" disabled={busy !== null} onclick={() => resolve(i, 'use_remote')}><ArrowDownToLine size={13} /> Use {from}'s</button>
				<button class="btn-primary btn-sm" disabled={busy !== null} onclick={() => resolve(i, 'keep_both')}><Copy size={13} /> Keep both</button>
			{:else}
				<button class="btn-primary btn-sm" disabled={busy !== null} onclick={() => resolve(i, 'use_remote')}><ArrowDownToLine size={13} /> Use {from}'s save</button>
				<button class="btn-ghost btn-sm" disabled={busy !== null} onclick={() => resolve(i, 'keep_local')}>Keep mine</button>
			{/if}
		</div>
	</section>
{/each}
