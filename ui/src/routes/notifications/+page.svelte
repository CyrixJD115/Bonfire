<script lang="ts">
	import { page } from '$app/state';
	import { api, type BonfireEvent } from '#lib/api.ts';
	import { inbox } from '#lib/inbox.svelte.ts';
	import { attempt, live, toasts } from '#lib/live.svelte.ts';
	import { ago, when } from '#lib/format.ts';
	import Attention from '#lib/components/Attention.svelte';
	import Logo from '#lib/components/Logo.svelte';
	import {
		ArchiveRestore, Bell, BellOff, BookmarkPlus, CheckCheck, CircleAlert, CircleCheck, Clock,
		Gamepad2, Pause, Play, RefreshCw, Settings, ShieldCheck, TriangleAlert
	} from '@lucide/svelte';

	const panel = $derived(page.url.searchParams.get('panel') === '1');
	const admin = $derived(!!inbox.auth?.admin);
	const s = $derived(live.status);
	const status = $derived(!live.connected ? 'Reconnecting…' : s.paused ? 'Automatic backups paused' :
		s.scanning ? 'Scanning for games…' : s.restoring.length ? 'Restoring saves…' : s.backing_up.length ? 'Backing up…' :
		'Watching ' + s.watching + (s.watching === 1 ? ' location' : ' locations'));
	const filters = ['Recent', 'Unread', 'Warnings & errors'] as const;
	let filter = $state<(typeof filters)[number]>('Recent');
	const visible = $derived(inbox.events.filter((e) => filter === 'Recent' ||
		(filter === 'Unread' ? e.id > inbox.through : ['warning', 'error'].includes(e.level))));
	const icon = (e: BonfireEvent) => e.level === 'error' ? CircleAlert : e.level === 'warning' ? TriangleAlert :
		e.kind === 'restore' ? ArchiveRestore : e.kind === 'play' ? Gamepad2 : e.kind === 'backup' ? ShieldCheck :
		e.level === 'success' ? CircleCheck : Clock;
	const color = { error: 'text-red-300', warning: 'text-amber-300', success: 'text-emerald-300', info: 'text-ash-300' };
	let checkpointing = $state(false);

	async function checkpoint() {
		checkpointing = true;
		const result = await attempt(() => api.post('/checkpoint'));
		if (result) toasts.push(result.status === 'created' ? 'Pinned a checkpoint for ' + result.title : result.message,
			result.status === 'created' ? 'success' : 'info');
		checkpointing = false;
	}
</script>

<svelte:head><title>Notifications · Bonfire</title></svelte:head>

<div class="mx-auto max-w-3xl space-y-5 p-4 sm:p-6">
	<div class="flex items-center gap-3">
		{#if panel}<Logo size={40} animated={!!s.backing_up.length} />{:else}<Bell size={24} class="text-ember-300" />{/if}
		<div class="min-w-0 flex-1">
			<h1 class="text-xl font-semibold tracking-tight">Notifications</h1>
			<div class="mt-1 flex flex-wrap items-center gap-x-1.5 text-xs text-ash-300">
				<span class="size-2 rounded-full {live.connected ? s.paused ? 'bg-amber-400' : 'bg-emerald-400' : 'bg-red-400'}"></span>
				{status}
				{#if s.pending_games.length} · {s.pending_games.length} pending{/if}
			</div>
		</div>
		<a href="/settings" class="btn-ghost btn-sm" title="Notification settings" aria-label="Notification settings"><Settings size={16} /></a>
	</div>

	{#if panel && admin}
		<div class="flex flex-wrap gap-2">
			<button class="btn-primary btn-sm" disabled={!live.connected || !!s.backing_up.length} onclick={() => attempt(() => api.post('/backup-all'), 'Checking for changed saves')}><ShieldCheck size={15} /> Back up all</button>
			<button class="btn-secondary btn-sm" disabled={s.scanning || !live.connected} onclick={() => attempt(() => api.post('/scan'), 'Scan started')}><RefreshCw size={14} /> Scan</button>
			<button class="btn-secondary btn-sm" disabled={!live.connected} onclick={() => attempt(() => api.put('/watch', { paused: !s.paused }))}>
				{#if s.paused}<Play size={14} /> Resume{:else}<Pause size={14} /> Pause{/if}
			</button>
			{#if s.running_games.length === 1}
				<button class="btn-secondary btn-sm" disabled={checkpointing} onclick={checkpoint}><BookmarkPlus size={14} /> Checkpoint</button>
			{/if}
		</div>
	{/if}

	<Attention {admin} compact={panel} />

	<section>
		<div class="flex flex-wrap items-center justify-between gap-2 border-b border-ash-700 pb-2">
			<div class="flex flex-wrap gap-1">
				{#each filters as item}
					<button aria-pressed={item === filter}
						class="rounded-md px-2 py-1.5 text-xs font-medium {item === filter ? 'bg-ash-800 text-ash-50' : 'text-ash-300 hover:bg-ash-850'}"
						onclick={() => filter = item}>{item}{item === 'Unread' ? ' (' + inbox.unread + ')' : ''}</button>
				{/each}
			</div>
			<button class="btn-ghost btn-sm" disabled={!inbox.unread} onclick={() => inbox.markRead()}><CheckCheck size={15} /> Mark all read</button>
		</div>
		{#if inbox.error}
			<button class="btn-secondary mt-4" onclick={() => inbox.load()}>Retry loading notifications</button>
		{:else}
			<ol class="divide-y divide-ash-800">
				{#each visible as e (e.id)}
					{@const Icon = icon(e)}
					<li class="relative flex items-start gap-3 py-3.5 pl-2">
						<Icon size={17} class="mt-0.5 shrink-0 {color[e.level]}" />
						<div class="min-w-0 flex-1 text-sm">
							{#if e.id > inbox.through}<span class="absolute top-5 right-1 size-2 rounded-full bg-ember-400"><span class="sr-only">Unread</span></span>{/if}
							<p class="pr-5 break-words {e.id <= inbox.through ? 'text-ash-300' : 'text-ash-100'}">{e.message}</p>
							<div class="mt-1 flex items-center gap-3 text-xs text-ash-400">
								<time datetime={e.ts} title={when(e.ts)}>{ago(e.ts)}</time>
								{#if e.game_id}<a class="text-ember-300 hover:underline" href="/library/{e.game_id}">View game</a>{/if}
							</div>
						</div>
					</li>
				{:else}
					<li class="grid justify-items-center gap-2 py-10 text-sm text-ash-300">
						<BellOff size={22} />
						{filter === 'Recent' ? 'Backup and sync updates will appear here.' : filter === 'Unread' ? 'You’re caught up.' : 'No recent warnings or errors.'}
					</li>
				{/each}
			</ol>
		{/if}
		<a class="btn-ghost btn-sm mt-2" href="/activity">Full activity log</a>
	</section>
</div>
