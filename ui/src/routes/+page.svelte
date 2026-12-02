<script lang="ts">
	import { api, type Activity, type Backup, type BonfireEvent, type Game, type Reminder } from '#lib/api.ts';
	import SyncIssues from '#lib/components/SyncIssues.svelte';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { ago, bytes, duration, statusInfo, triggerLabel } from '#lib/format.ts';
	import GameArt from '#lib/components/GameArt.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import Heatmap from '#lib/components/Heatmap.svelte';
	import { Tween } from 'svelte/motion';
	import { cubicOut } from 'svelte/easing';
	import { BellRing, ChevronRight, Flame, Gamepad2, HardDrive, MonitorSmartphone, ShieldCheck, Sparkles } from '@lucide/svelte';

	interface Overview {
		stats: { games: number; tracked: number; backups: number; backup_bytes: number; original_bytes: number; corrupt: number; played_seconds: number };
		protection: Record<string, number>;
		attention: Game[];
		recent_backups: Backup[];
		events: BonfireEvent[];
		storage: { backups_dir: string; free_bytes: number | null; disk_bytes: number } | null;
		usage: { used: number; quota: number };
		activity: Activity;
		device: { id: string; name: string; platform: string };
		hub: { enabled: boolean; paired: boolean; url: string };
	}
	let o = $state<Overview | null>(null);
	let reminders = $state<Reminder[]>([]);
	let fresh = $state<Game[]>([]);
	let freshPick = $state<Record<number, boolean>>({});
	const load = async () => {
		o = await api.get<Overview>('/overview');
		reminders = (await api.get<Reminder[]>('/reminders').catch(() => [])).filter((r) => r.kind !== 'conflict' && r.kind !== 'remote_newer');
		if (o.storage) {
			fresh = await api.get<Game[]>('/new-games').catch(() => []);
			freshPick = Object.fromEntries(fresh.map((g) => [g.id, freshPick[g.id] ?? true]));
		}
	};
	$effect(() => {
		load();
		return live.on((m) => {
			if (m.type === 'library' || m.type === 'game' || m.type === 'new_games' || (m.type === 'event' && m.kind === 'backup')) load();
		});
	});
	async function answerNew(apply: boolean) {
		const track = apply ? fresh.filter((g) => freshPick[g.id]).map((g) => g.id) : [];
		const ignore = apply ? fresh.filter((g) => !freshPick[g.id]).map((g) => g.id) : [];
		if (await attempt(() => api.post('/new-games', { track, ignore }), apply ? 'Saved' : undefined)) load();
	}

	const total = $derived(o ? Object.values(o.protection).reduce((a, b) => a + b, 0) - (o.protection.no_saves ?? 0) : 0);
	const safe = $derived(o?.protection.protected ?? 0);
	const pct = $derived(total ? Math.round((safe / total) * 100) : 100);
	const ring = new Tween(0, { duration: 1100, easing: cubicOut });
	$effect(() => {
		ring.target = pct;
	});
	const hour = new Date().getHours();
	const greeting = hour < 5 ? 'Late night session?' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
	const saved = $derived(o && o.stats.original_bytes ? Math.round((1 - o.stats.backup_bytes / o.stats.original_bytes) * 100) : 0);
</script>

<div class="mx-auto max-w-7xl space-y-6 p-6">
	{#if !o}
		<div class="skeleton h-44"></div>
		<div class="stagger grid gap-6 lg:grid-cols-3"><div class="skeleton h-72 lg:col-span-2"></div><div class="skeleton h-72"></div></div>
	{:else}
		<section class="card relative flex flex-wrap items-center gap-8 overflow-hidden bg-gradient-to-br from-ash-900 to-ember-900/25 p-6">
			<Flame size={220} class="pointer-events-none absolute -right-10 -bottom-16 text-ember-500/5" />
			<div class="relative size-32 shrink-0">
				<svg viewBox="0 0 36 36" class="size-32 -rotate-90">
					<circle cx="18" cy="18" r="15.9" fill="none" class="stroke-ash-800" stroke-width="3" />
					<circle cx="18" cy="18" r="15.9" fill="none" class="stroke-ember-500" style="filter: drop-shadow(0 0 3px var(--glow))" stroke-width="3" stroke-linecap="round" stroke-dasharray="{ring.current} 100" />
				</svg>
				<div class="absolute inset-0 flex flex-col items-center justify-center">
					<span class="text-3xl font-bold tabular-nums">{Math.round(ring.current)}%</span>
					<span class="text-[11px] text-ash-400">protected</span>
				</div>
			</div>
			<div class="min-w-64 flex-1">
				<p class="text-sm text-ash-400">{greeting}</p>
				<h1 class="text-gradient text-2xl font-semibold">
					{#if total === 0}No saves found yet{:else if pct === 100}Every save is safe{:else}{safe} of {total} games are backed up{/if}
				</h1>
				<p class="mt-1 text-ash-400">
					{o.stats.backups} backups · {bytes(o.stats.backup_bytes)} on disk{#if saved > 0}{' '}({saved}% smaller than the saves){/if}
					· {o.stats.tracked} games watched{#if o.stats.played_seconds}{' '}· {duration(o.stats.played_seconds)} played{/if}
				</p>
				<div class="mt-4 flex flex-wrap gap-2">
					{#each ['protected', 'changed', 'unprotected', 'no_saves'] as s (s)}
						<a href="/library?status={s}" class="chip {statusInfo[s].cls} px-3 py-1 text-xs hover:brightness-125">
							<span class="size-1.5 rounded-full {statusInfo[s].dot}"></span>{o.protection[s] ?? 0} {statusInfo[s].label.toLowerCase()}
						</a>
					{/each}
				</div>
			</div>
			{#if o.stats.corrupt > 0}
				<a href="/backups?status=corrupt" class="chip border-red-800 bg-red-950/50 px-3 py-1.5 text-red-300">{o.stats.corrupt} corrupt backups</a>
			{/if}
		</section>

		<SyncIssues />

		{#if fresh.length}
			<section class="card overflow-hidden border-amber-900/60">
				<div class="flex flex-wrap items-center gap-3 border-b border-ash-800 bg-amber-950/20 px-5 py-3.5">
					<Sparkles size={17} class="text-amber-300" />
					<div class="flex-1">
						<h2 class="font-semibold">{fresh.length} new game{fresh.length === 1 ? '' : 's'} found</h2>
						<p class="text-xs text-ash-400">Checked games are backed up automatically. You can change this per game later.</p>
					</div>
					<button class="btn-ghost btn-sm" onclick={() => answerNew(false)}>Not now</button>
					<button class="btn-primary btn-sm" onclick={() => answerNew(true)}>Save choices</button>
				</div>
				<div class="grid gap-2 p-4 md:grid-cols-2 lg:grid-cols-3">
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
						<a href="/library/{r.game_id}" class="min-w-60 flex-1 hover:underline">{r.message}</a>
						<button class="btn-secondary btn-sm" onclick={() => attempt(() => api.post(`/games/${r.game_id}/backup`), 'Backup started').then(load)}><ShieldCheck size={13} /> Back up</button>
						<button class="btn-ghost btn-sm" onclick={() => attempt(() => api.post(`/games/${r.game_id}/snooze`, { hours: 24 }), 'Snoozed for a day').then(load)}>Tomorrow</button>
						<button class="btn-ghost btn-sm" onclick={() => attempt(() => api.post(`/games/${r.game_id}/snooze`, { hours: 24 * 7 }), 'Snoozed for a week').then(load)}>Next week</button>
					</div>
				{/each}
			</section>
		{/if}

		<div class="grid gap-6 lg:grid-cols-3">
			<section class="card lg:col-span-2">
				<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
					<h2 class="font-semibold">Needs attention</h2>
					<a href="/library?status=unprotected" class="text-xs text-ash-400 hover:text-ash-200">View all</a>
				</div>
				{#each o.attention as g (g.id)}
					<div class="flex items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 transition-colors last:border-0 hover:bg-ash-850/40">
						{#if live.status.running_games.includes(g.id)}<Gamepad2 size={14} class="shrink-0 text-emerald-300" />{/if}
						<GameArt id={g.id} title={g.title} has={g.has_art} class="h-12 w-9 shrink-0 rounded" />
						<a href="/library/{g.id}" class="min-w-0 flex-1">
							<p class="truncate text-sm font-medium">{g.title}</p>
							<p class="text-xs text-ash-400">{bytes(g.save_bytes)} · {g.save_files} files · changed {ago(g.saves_modified_at)}</p>
						</a>
						<StatusBadge status={g.status} />
						<button
							class="btn-secondary btn-sm"
							disabled={live.status.backing_up.includes(g.id)}
							onclick={() => attempt(() => api.post(`/games/${g.id}/backup`), `Backed up ${g.title}`)}
						>
							<ShieldCheck size={14} /> Back up
						</button>
					</div>
				{:else}
					<p class="px-5 py-10 text-center text-sm text-ash-400">Nothing needs attention. Your saves are protected.</p>
				{/each}
			</section>

			<section class="card">
				<div class="border-b border-ash-800 px-5 py-3.5"><h2 class="font-semibold">Storage</h2></div>
				<div class="space-y-3 px-5 py-4 text-sm">
					{#if o.storage}
						<div class="flex items-center gap-3">
							<HardDrive size={18} class="shrink-0 text-ember-400" />
							<div class="min-w-0">
								<p class="truncate font-mono text-xs text-ash-300" title={o.storage.backups_dir}>{o.storage.backups_dir}</p>
								<p class="text-xs text-ash-500">{bytes(o.storage.disk_bytes)} used{#if o.storage.free_bytes != null} · {bytes(o.storage.free_bytes)} free{/if}</p>
							</div>
						</div>
					{/if}
					{#if o.usage.quota > 0}
						<div>
							<div class="mb-1 flex justify-between text-xs text-ash-400"><span>Your storage</span><span>{bytes(o.usage.used)} of {bytes(o.usage.quota)}</span></div>
							<div class="h-2 overflow-hidden rounded-full bg-ash-800"><div class="h-full rounded-full bg-ember-500 transition-all duration-700" style="width: {Math.min(100, (o.usage.used / o.usage.quota) * 100)}%"></div></div>
						</div>
					{/if}
					<div class="flex items-center gap-3">
						<MonitorSmartphone size={18} class="shrink-0 text-ember-400" />
						<div>
							<p>{o.device.name} <span class="text-ash-500">({o.device.platform})</span></p>
							<p class="text-xs text-ash-500">
								{#if o.hub.paired}Syncing to {o.hub.url}{:else if o.hub.enabled}Hub for other devices{:else}Not connected to a hub{/if}
							</p>
						</div>
					</div>
					<a href="/devices" class="btn-secondary btn-sm w-full">Devices & hub</a>
				</div>
			</section>

			<section class="card lg:col-span-2">
				<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
					<h2 class="font-semibold">Recent backups</h2>
					<a href="/backups" class="text-xs text-ash-400 hover:text-ash-200">All backups</a>
				</div>
				{#each o.recent_backups as b (b.id)}
					<a href="/library/{b.game_id}" class="flex items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0 hover:bg-ash-850">
						<span class="min-w-0 flex-1 truncate">{b.game_title}</span>
						<span class="text-xs text-ash-400">{triggerLabel[b.trigger] ?? b.trigger}</span>
						<span class="w-16 text-right text-xs text-ash-400">{bytes(b.size)}</span>
						<span class="w-24 text-right text-xs text-ash-500">{ago(b.created_at)}</span>
						<ChevronRight size={14} class="text-ash-600" />
					</a>
				{:else}
					<p class="px-5 py-10 text-center text-sm text-ash-400">No backups yet — press <strong>Back up all</strong>.</p>
				{/each}
			</section>

			<section class="card lg:col-span-2">
				<div class="border-b border-ash-800 px-5 py-3.5"><h2 class="font-semibold">Backup activity</h2></div>
				<div class="px-5 py-4"><Heatmap days={o.activity.days} /></div>
			</section>

			<section class="card">
				<div class="border-b border-ash-800 px-5 py-3.5"><h2 class="font-semibold">Space by game</h2></div>
				<ul class="space-y-2.5 px-5 py-4 text-sm">
					{#each o.activity.by_game.slice(0, 7) as s (s.game_id)}
						{@const top = o.activity.by_game[0]?.bytes || 1}
						<li>
							<a href="/library/{s.game_id}" class="group block">
								<div class="mb-1 flex justify-between gap-2 text-xs"><span class="truncate text-ash-200 group-hover:text-ember-300">{s.title}</span><span class="shrink-0 text-ash-500">{bytes(s.bytes)}</span></div>
								<div class="h-1.5 overflow-hidden rounded-full bg-ash-800"><div class="h-full rounded-full bg-gradient-to-r from-ember-700 to-ember-400 transition-all duration-700" style="width: {(s.bytes / top) * 100}%"></div></div>
							</a>
						</li>
					{:else}
						<li class="text-ash-400">No backups yet.</li>
					{/each}
				</ul>
			</section>

			<section class="card">
				<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
					<h2 class="font-semibold">Activity</h2>
					<a href="/activity" class="text-xs text-ash-400 hover:text-ash-200">Log</a>
				</div>
				<ul class="space-y-2.5 px-5 py-4 text-sm">
					{#each o.events as e (e.id)}
						<li class="flex gap-2.5">
							<span class="mt-1.5 size-1.5 shrink-0 rounded-full {e.level === 'error' ? 'bg-red-400' : e.level === 'warning' ? 'bg-amber-400' : e.level === 'success' ? 'bg-emerald-400' : 'bg-sky-400'}"></span>
							<div class="min-w-0">
								<p class="text-ash-200">{e.message}</p>
								<p class="text-xs text-ash-500">{ago(e.ts)}</p>
							</div>
						</li>
					{/each}
				</ul>
			</section>
		</div>
	{/if}
</div>
