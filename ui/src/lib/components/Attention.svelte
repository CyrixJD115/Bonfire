<script lang="ts">
	import { api, type Game, type Reminder } from '#lib/api.ts';
	import { backUp, attempt, live } from '#lib/live.svelte.ts';
	import { bytes } from '#lib/format.ts';
	import GameArt from './GameArt.svelte';
	import SyncIssues from './SyncIssues.svelte';
	import { BellRing, ShieldCheck, Sparkles } from '@lucide/svelte';

	let { admin, compact = false }: { admin: boolean; compact?: boolean } = $props();

	let reminders = $state<Reminder[]>([]);
	let fresh = $state<Game[]>([]);
	let freshPick = $state<Record<number, boolean>>({});
	const load = async () => {
		reminders = (await api.get<Reminder[]>('/reminders').catch(() => [])).filter((r) => r.kind !== 'conflict' && r.kind !== 'remote_newer');
		if (admin) {
			fresh = await api.get<Game[]>('/new-games').catch(() => []);
			freshPick = Object.fromEntries(fresh.map((g) => [g.id, freshPick[g.id] ?? g.tracked]));
		}
	};
	$effect(() => {
		admin;
		let timer: ReturnType<typeof setTimeout>;
		load();
		const off = live.on((m) => {
			if (['game','library','new_games','sync'].includes(m.type)) {
				clearTimeout(timer);
				timer = setTimeout(load, 400);
			}
		});
		const poll = setInterval(load, 300000);
		return () => { off(); clearTimeout(timer); clearInterval(poll); };
	});
	async function answerNew(apply: boolean) {
		const track = apply ? fresh.filter((g) => freshPick[g.id]).map((g) => g.id) : [];
		const ignore = apply ? fresh.filter((g) => !freshPick[g.id]).map((g) => g.id) : [];
		if (await attempt(() => api.post('/new-games', { track, ignore }), apply ? 'Saved' : undefined)) load();
	}

</script>

<SyncIssues {compact} />

{#if fresh.length}
	<section class="card overflow-hidden border-amber-900/60">
		<div class="flex flex-wrap items-center gap-3 border-b border-ash-800 bg-amber-950/20 px-5 py-3.5">
			<Sparkles size={17} class="text-amber-300" />
			<div class="min-w-36 flex-1">
				<h2 class="font-semibold">{fresh.length} new game{fresh.length === 1 ? '' : 's'} found</h2>
				{#if !compact}<p class="text-xs text-ash-400">Bonfire will back up the checked games automatically.</p>{/if}
			</div>
			<button class="btn-ghost btn-sm" onclick={() => answerNew(false)}>Dismiss</button>
			<button class="btn-primary btn-sm" onclick={() => answerNew(true)}>Save choices</button>
		</div>
		<div class="grid gap-2 p-3 min-[440px]:grid-cols-2 lg:grid-cols-3">
			{#each fresh as g (g.id)}
				<label class="flex cursor-pointer items-center gap-3 rounded-lg border border-ash-800 px-3 py-2 text-sm hover:bg-ash-850/40">
					<input type="checkbox" class="accent-[var(--accent)]" bind:checked={freshPick[g.id]} />
					<GameArt id={g.id} title={g.title} has={g.has_art} class="h-10 w-7 shrink-0 rounded" />
					<span class="min-w-0 flex-1"><span class="block truncate">{g.title}</span><span class="text-xs text-ash-500">{bytes(g.save_bytes)}</span></span>
				</label>
			{/each}
		</div>
	</section>
{/if}

{#if reminders.length}
	<section class="card">
		<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
			<BellRing size={16} class="text-amber-300" />
			<h2 class="font-semibold">Reminders</h2>
		</div>
		{#each reminders as r (r.game_id + r.kind)}
			<div class="flex flex-wrap items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0">
				<a href="/library/{r.game_id}" class="min-w-48 flex-1 hover:underline">{r.message}</a>
				{#if admin}<button class="btn-secondary btn-sm" disabled={live.status.backing_up.includes(r.game_id)} onclick={() => backUp(r.game_id)}><ShieldCheck size={13} /> Back up</button>{/if}
				<button class="btn-ghost btn-sm" onclick={() => attempt(() => api.post(`/games/${r.game_id}/snooze`, { hours: 24 }), 'Snoozed for a day').then(load)}>Tomorrow</button>
				<button class="btn-ghost btn-sm" onclick={() => attempt(() => api.post(`/games/${r.game_id}/snooze`, { hours: 24 * 7 }), 'Snoozed for a week').then(load)}>Next week</button>
			</div>
		{/each}
	</section>
{/if}
