<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { api, type ArchiveInfo, type Backup, type Changes, type Diff, type Game, type GameInfo, type SaveLocation } from '#lib/api.ts';
	import { backUp, attempt, live, toasts } from '#lib/live.svelte.ts';
	import { ago, bytes, duration, launcherLabel, originLabel, triggerLabel, when } from '#lib/format.ts';
	import { fly, slide } from 'svelte/transition';
	import DiffView from '#lib/components/DiffView.svelte';
	import GameInfoPanel from '#lib/components/GameInfoPanel.svelte';
	import GameArt from '#lib/components/GameArt.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import Modal from '#lib/components/Modal.svelte';
	import Toggle from '#lib/components/Toggle.svelte';
	import FolderPicker from '#lib/components/FolderPicker.svelte';
	import SyncIssues from '#lib/components/SyncIssues.svelte';
	import ArtPicker from '#lib/components/ArtPicker.svelte';
	import RestoreToDevice from '#lib/components/RestoreToDevice.svelte';
	import {
		ArrowLeft,
		CircleCheck,
		CirclePlay,
		Cloud,
		Download,
		EyeOff,
		FileArchive,
		FolderPlus,
		LoaderCircle,
		Pin,
		RefreshCw,
		RotateCcw,
		ShieldCheck,
		Star,
		Trash2,
		TriangleAlert,
		GitCompare,
		Hourglass,
		Gamepad2,
		Info,
		History,
		FolderOpen,
		Bookmark,
		Image,
		Lock,
		Send
	} from '@lucide/svelte';

	interface Detail {
		game: Game;
		locations: SaveLocation[];
		backups: Backup[];
		art: string[];
		running: boolean;
		held: string | null;
		local: boolean;
	}
	interface Root {
		name: string;
		path: string;
		kind: string;
	}
	interface HubBackup {
		id: number;
		device_name: string;
		created_at: string;
		size: number;
		file_count: number;
		trigger: string;
	}

	const id = $derived(Number(page.params.id));
	let d = $state<Detail | null>(null);
	let missing = $state(false);
	let hub = $state<HubBackup[] | null>(null);
	let picker = $state(false);
	let addOpen = $state(false);
	let locationPath = $state('');
	const fileLabel = (n: number) => n === 1 ? "file" : "files";
	let pairLocation = $state<SaveLocation | null>(null);
	let pairing = $state('');
	let pairOpen = $state(false);

	async function addLocation() {
		const locations = await attempt(() => api.post<SaveLocation[]>('/games/' + id + '/locations', { path: locationPath }), 'Location added');
		if (d && locations) { d.locations = locations; addOpen = false; locationPath = ''; }
	}

	async function savePair() {
		if (!pairLocation || !d) return;
		const url = '/games/' + id + '/locations/' + pairLocation.id;
		const locations = await attempt(() => api.patch<SaveLocation[]>(url, { pair_key: pairing }), 'Pairing saved. Make a new backup to include it.');
		if (locations && d) { d.locations = locations; pairOpen = false; }
	}
	let restoreOpen = $state(false);
	let restoreTarget = $state<Backup | null>(null);
	let restoreInfo = $state<{ archive: ArchiveInfo; roots: Root[] } | null>(null);
	let restoreMode = $state<'original' | 'folder'>('original');
	let restoreFolder = $state('');
	let restoreSafety = $state(true);
	let restoreFiles = $state<string[]>([]);
	let restoring = $state(false);
	let restorePicker = $state(false);
	let contentsOpen = $state(false);
	let contents = $state<{ backup: Backup; archive: ArchiveInfo; roots: Root[] } | null>(null);
	let renaming = $state(false);
	let newTitle = $state('');
	let globs = $state({ include: '', exclude: '' });
	let tab = $state<'saves' | 'history' | 'info'>('saves');
	let changes = $state<Changes | null>(null);
	let changesAt = $state(0);
	let info = $state<GameInfo | null>(null);
	let picked = $state<number[]>([]);
	let compareOpen = $state(false);
	let compare = $state<{ from: number; to: number; diff: Diff } | null>(null);
	let artOpen = $state(false);
	let pushOpen = $state(false);
	let pushBackup = $state<Backup | null>(null);

	async function checkpoint() {
		const note = prompt('Name this checkpoint (it is pinned and never removed)', 'Before the next boss');
		if (note === null) return;
		await attempt(() => api.post(`/games/${id}/checkpoint`, { note }), 'Checkpoint saved and pinned');
	}

	async function loadChanges() {
		try {
			changes = await api.get<Changes>(`/games/${id}/changes`);
			changesAt = Date.now();
		} catch {
			changes = null;
		}
	}

	let changeTimer: ReturnType<typeof setTimeout> | null = null;
	function scheduleChanges() {
		if (changeTimer) clearTimeout(changeTimer);
		changeTimer = setTimeout(loadChanges, 1200);
	}

	async function openCompare(a: number, b: number) {
		compare = null;
		compareOpen = true;
		compare = (await attempt(() => api.get(`/backups/${a}/compare/${b}`))) ?? null;
	}

	async function load() {
		try {
			d = await api.get<Detail>(`/games/${id}`);
			globs = { include: d.game.include.join('\n'), exclude: d.game.exclude.join('\n') };
		} catch {
			missing = true;
		}
	}
	$effect(() => {
		id;
		load();
		loadChanges();
		info = null;
		api.get<GameInfo>(`/games/${id}/info`).then((i) => (info = i)).catch(() => (info = null));
		api.get<HubBackup[]>(`/games/${id}/hub`).then((h) => (hub = h)).catch(() => (hub = null));
		return live.on((m) => {
			if ((m.type === 'game' && m.id === id) || m.type === 'library') {
				load();
				scheduleChanges();
			}
			if (m.type === 'changes' && m.id === id) scheduleChanges();
		});
	});

	const g = $derived(d?.game);
	const busy = $derived(live.status.backing_up.includes(id) || live.status.restoring.includes(id));
	const scheduleMode = $derived(g ? (g.schedule_minutes === null ? 'global' : g.schedule_minutes === 0 ? 'none' : 'own') : 'global');

	const patch = (body: Record<string, unknown>) => attempt(async () => (d!.game = await api.patch<Game>(`/games/${id}`, body)));

	const backupNow = (force = false) => backUp(id, force);

	let plan = $state<{ original: string; destination: string; pair_key: string | null }[]>([]);
	let planError = $state('');
	$effect(() => {
		plan = [];
		planError = '';
		if (!restoreOpen || !restoreTarget || !restoreInfo) return;
		const target = restoreMode === 'folder' ? restoreFolder.trim() : null;
		if (target === '') return;
		const url = '/backups/' + restoreTarget.id + '/restore-plan';
		const files = restoreFiles.length ? [...restoreFiles] : null;
		let active = true;
		const timer = setTimeout(async () => {
			try {
				const paths = await api.post<typeof plan>(url, { target, files });
				if (active) plan = paths;
			} catch (e) {
				if (active) planError = e instanceof Error ? e.message : String(e);
			}
		}, 160);
		return () => { active = false; clearTimeout(timer); };
	});

	async function openRestore(b: Backup) {
		restoreTarget = b;
		restoreMode = 'original';
		restoreFolder = '';
		restoreSafety = true;
		restoreFiles = [];
		restoreInfo = null;
		restoreOpen = true;
		const result = await attempt(() => api.get('/backups/' + b.id));
		if (restoreTarget?.id === b.id) {
			if (result) restoreInfo = result;
			else restoreOpen = false;
		}
	}

	async function doRestore() {
		if (!restoreTarget) return;
		restoring = true;
		const r = await attempt(() =>
			api.post<{ message: string; destinations: string[]; safety_backup_id: number | null }>(`/backups/${restoreTarget!.id}/restore`, {
				target: restoreMode === 'folder' ? restoreFolder : null,
				safety_backup: restoreSafety,
				files: restoreFiles.length ? restoreFiles : null
			})
		);
		restoring = false;
		if (r) {
			restoreOpen = false;
			toasts.push(`${r.message}${r.safety_backup_id ? ' — previous saves kept as a safety backup' : ''}`, 'success');
		}
	}

	async function showContents(b: Backup) {
		contents = null;
		contentsOpen = true;
		contents = await attempt(() => api.get(`/backups/${b.id}`)) ?? null;
	}

	async function del(b: Backup) {
		if (!confirm(`Delete backup #${b.generation} from ${when(b.created_at)}? This cannot be undone.`)) return;
		await attempt(() => api.del(`/backups/${b.id}`), 'Backup deleted');
	}

	async function removeGame() {
		const n = d?.backups.length ?? 0;
		if (!confirm(n ? `Remove ${g?.title} and delete its ${n} backups?` : `Remove ${g?.title}?`)) return;
		if (await attempt(() => api.del(`/games/${id}?delete_backups=${n > 0}`))) goto('/library');
	}
</script>

{#if missing}
	<div class="p-10 text-center text-ash-400">This game no longer exists. <a href="/library" class="text-ember-400">Back to the library</a></div>
{:else if !d || !g}
	<LoaderCircle class="mx-auto mt-24 animate-spin text-ash-500" />
{:else}
	<div class="relative">
		<div class="absolute inset-x-0 top-0 h-[23rem] overflow-hidden bg-ash-900">
			{#if d.art.includes('hero')}
				<GameArt {id} title={g.title} has kind="hero" class="size-full" />
			{/if}
			<div class="absolute inset-0 bg-gradient-to-t from-ash-950 via-ash-950/65 to-ash-950/10"></div>
		</div>

		<div class="relative mx-auto max-w-6xl space-y-6 p-6">
			<a href="/library" class="inline-flex items-center gap-1.5 rounded-md bg-ash-950/75 px-3 py-2 text-sm text-ash-100 hover:bg-ash-900"><ArrowLeft size={15} /> Library</a>

			{#if d.art.includes('logo')}
				<GameArt {id} title={g.title} has kind="logo" class="h-24 w-80 max-w-full object-left drop-shadow-[0_2px_8px_black]" />
			{/if}
			<section class="flex flex-wrap items-end gap-6">
				<GameArt id={id} title={g.title} has={d.art.includes('grid')} class="h-60 w-40 shrink-0 rounded-xl border border-ash-700 shadow-2xl" />
				<div class="min-w-72 flex-1 space-y-3">
					<div class="flex flex-wrap items-center gap-2">
						<StatusBadge status={g.status} />
						<span class="chip border-ash-700 bg-ash-900 text-ash-300">{launcherLabel[g.launcher] ?? g.launcher}</span>
						{#if g.wine_prefix}<span class="chip border-ash-700 bg-ash-900 text-ash-300">Proton / Wine</span>{/if}
						{#if d.running}<span class="chip glow-pulse border-emerald-700 bg-emerald-950 text-emerald-300"><CirclePlay size={11} /> Playing now</span>{/if}
						{#if info?.steam_cloud === 'no'}<span class="chip border-red-900/70 bg-red-950/40 text-red-300" title="Steam does not sync this game's saves. Bonfire is its only backup."><Cloud size={11} /> No Steam Cloud</span>{/if}
						{#if g.played_seconds}<span class="chip border-ash-700 bg-ash-900 text-ash-300"><Gamepad2 size={11} /> {duration(g.played_seconds)} tracked</span>{/if}
						{#if !g.installed && !g.custom}<span class="chip border-ash-700 bg-ash-900 text-ash-400">Not installed</span>{/if}
					</div>
					{#if renaming}
						<form class="flex gap-2" onsubmit={(e) => { e.preventDefault(); patch({ title: newTitle }); renaming = false; }}>
							<input class="input max-w-md text-lg" bind:value={newTitle} />
							<button class="btn-primary">Save</button>
							<button type="button" class="btn-ghost" onclick={() => (renaming = false)}>Cancel</button>
						</form>
					{:else}
						<h1 class="flex cursor-text items-center gap-3 text-3xl font-bold tracking-tight" ondblclick={() => { newTitle = g.title; renaming = true; }} title="Double-click to rename">
							{#if d.art.includes('icon')}<GameArt {id} title={g.title} has kind="icon" class="size-9 rounded-md" />{/if}
							{g.title}
						</h1>
					{/if}
					<p class="text-sm text-ash-400">
						{#if info?.steam?.developer}<span class="text-ash-300">{info.steam.developer}</span> ·{' '}{/if}{bytes(g.save_bytes)} in {g.save_files} {fileLabel(g.save_files)}{#if g.saves_modified_at}{' '}· saved {ago(g.saves_modified_at)}{/if}
						· {g.backup_count} backups ({bytes(g.backups_bytes)}){#if g.manifest_name}{' '}· Ludusavi: {g.manifest_name}{/if}
					</p>
					{#if !g.save_files && g.key.startsWith("emu:pcsx2")}
						<p class="rounded-lg border border-amber-500/30 bg-amber-900/20 p-3 text-sm text-amber-200">No memory cards or save states found. Save in PCSX2 and scan again, or add the folder shown in PCSX2 settings below.</p>
					{/if}
					<div class="flex flex-wrap gap-2">
						<button class="btn-primary" disabled={busy || g.save_count === 0} onclick={() => backupNow(false)}>
							{#if busy}<LoaderCircle size={15} class="animate-spin" />{:else}<ShieldCheck size={15} />{/if} Back up now
						</button>
						{#if d.local}
							<button class="btn-secondary" disabled={busy || g.save_count === 0} onclick={checkpoint} title="A named backup that is always kept"><Bookmark size={15} /> Checkpoint</button>
						{/if}
						{#if d.backups.length}
							<button class="btn-secondary" disabled={busy || !d.local} title={d.local ? "" : "Restore on the device this game belongs to"} onclick={() => openRestore(d!.backups[0])}><RotateCcw size={15} /> Restore latest</button>
						{/if}
						<button class="btn-ghost" onclick={() => patch({ favorite: !g.favorite })} title="Favorite">
							<Star size={15} class={g.favorite ? 'fill-amber-400 text-amber-400' : ''} />
						</button>
						<button class="btn-ghost" onclick={() => (artOpen = true)} title="Choose artwork"><Image size={15} /> Edit artwork</button>
						<button class="btn-ghost" onclick={() => attempt(() => api.post(`/games/${id}/art/refresh`), 'Artwork refreshed')} title="Refresh artwork"><RefreshCw size={15} /></button>
						<button class="btn-ghost" onclick={() => patch({ hidden: !g.hidden })} title={g.hidden ? 'Show in library' : 'Hide from library'}><EyeOff size={15} /></button>
						{#if g.custom || !g.installed}
							<button class="btn-ghost text-red-300" onclick={removeGame} title="Remove"><Trash2 size={15} /></button>
						{/if}
					</div>
				</div>
				<div class="card w-72 space-y-1 px-4 py-2">
					<Toggle checked={g.tracked} label="Automatic backups" hint="On change, on game exit and on schedule" onchange={(v) => patch({ tracked: v })} />
					{#if g.tracked && d.local}
						<div class="border-t border-ash-800 pt-2">
							<label class="label" for="sched">Schedule</label>
							<div class="flex gap-2">
								<select
									id="sched"
									class="input py-1 text-sm"
									value={scheduleMode}
									onchange={(e) => {
										const v = e.currentTarget.value;
										patch({ schedule_minutes: v === 'global' ? -1 : v === 'none' ? 0 : 60 });
									}}
								>
									<option value="global">Like every game</option>
									<option value="own">Every…</option>
									<option value="none">No timed backups</option>
								</select>
								{#if scheduleMode === 'own'}
									<input
										class="input w-20 py-1 text-sm"
										type="number"
										min="1"
										value={g.schedule_minutes}
										onchange={(e) => patch({ schedule_minutes: Math.max(1, Number(e.currentTarget.value) || 60) })}
										title="minutes"
									/>
								{/if}
							</div>
							<Toggle checked={g.on_startup} label="Also when Bonfire starts" onchange={(v) => patch({ on_startup: v })} />
						</div>
					{/if}
				</div>
			</section>

			<SyncIssues gameId={id} />

			<div class="flex gap-1 border-b border-ash-800">
				{#each [{ id: 'saves', label: 'Saves & changes', icon: FolderOpen }, { id: 'history', label: `History (${d.backups.length})`, icon: History }, { id: 'info', label: 'Game info', icon: Info }] as t (t.id)}
					{@const Icon = t.icon}
					<button
						class="relative flex items-center gap-2 px-4 py-2.5 text-sm transition-colors {tab === t.id ? 'text-ash-50' : 'text-ash-400 hover:text-ash-200'}"
						onclick={() => (tab = t.id as typeof tab)}
					>
						<Icon size={15} />{t.label}
						{#if t.id === 'saves' && changes && changes.diff.changes.length && d.backups.length}
							<span class="rounded-full bg-amber-500/20 px-1.5 text-[10px] text-amber-300">{changes.diff.changes.length}</span>
						{/if}
						{#if tab === t.id}<span class="absolute inset-x-2 -bottom-px h-0.5 rounded-full bg-ember-500" in:fly={{ y: 3, duration: 180 }}></span>{/if}
					</button>
				{/each}
			</div>

			{#if tab === 'saves'}
			<section class="card overflow-hidden" in:fly={{ y: 8, duration: 220 }}>
				<div class="flex flex-wrap items-center gap-3 border-b border-ash-800 px-5 py-3.5">
					<div class="flex-1">
						<h2 class="font-semibold">Changes since the last backup</h2>
						<p class="text-xs text-ash-400">
							{#if !changes}Comparing…{:else if changes.base_created_at}Live comparison with the backup from {ago(changes.base_created_at)}{changes.approximate ? ' (by size and date — older backup)' : ''}.{:else}No backup yet — everything below is unprotected.{/if}
						</p>
					</div>
					{#if changes?.held}
						<span class="chip border-amber-800/70 bg-amber-950/50 text-amber-300" in:fly={{ y: -4 }}><Hourglass size={11} /> {changes.held}</span>
					{/if}
					<button class="btn-ghost btn-sm" onclick={loadChanges} title="Refresh"><RefreshCw size={13} /></button>
				</div>
				{#if changes}
					{#key changesAt}
						<DiffView diff={changes.diff} empty={d.backups.length ? 'Saves match the last backup exactly.' : 'No save files found yet.'} />
					{/key}
				{:else}
					<div class="space-y-2 p-5">{#each [1, 2, 3] as _}<div class="skeleton h-6"></div>{/each}</div>
				{/if}
			</section>

			<section class="card">
				<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
					<div>
						<h2 class="font-semibold">Save locations</h2>
						<p class="text-xs text-ash-400">Source key <code class="text-ash-200">{g.key}</code>. Pair matching paths on your other devices.</p>
					</div>
					{#if d.local}<button class="btn-secondary btn-sm shrink-0" onclick={() => (addOpen = true)}><FolderPlus size={14} /> Add path</button>{/if}
				</div>
				{#each d.locations as l (l.id)}
					<div class="flex flex-wrap items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0 {l.exists ? '' : 'opacity-50'}">
						<div class="min-w-0 flex-1">
							<p class="truncate font-mono text-xs" title={l.path}>{l.path}</p>
							<p class="text-xs text-ash-500">
								{l.exists ? `${bytes(l.bytes)} · ${l.files} ${fileLabel(l.files)} · modified ${ago(l.modified_at)}` : 'not present on this device'}
							</p>
						</div>
						{#if d.local}
							<button class="btn-secondary btn-sm max-w-36" title="Pair this path" onclick={() => { pairLocation = l; pairing = l.pair_key; pairOpen = true; }}>
								<span class="truncate">{l.pair_key || 'Pair path'}</span>
							</button>
						{/if}
						<span class="chip border-ash-700 bg-ash-850 text-ash-400">{originLabel[l.origin] ?? l.origin}</span>
						{#each l.tags as t (t)}<span class="chip border-ash-800 text-ash-500">{t}</span>{/each}
						<Toggle checked={l.enabled} onchange={(v) => attempt(async () => { d!.locations = await api.patch(`/games/${id}/locations/${l.id}`, { enabled: v }); })} />
						{#if l.origin === 'user'}
							<button class="text-ash-500 hover:text-red-300" aria-label="Remove" onclick={() => attempt(async () => { d!.locations = await api.del(`/games/${id}/locations/${l.id}`); })}><Trash2 size={14} /></button>
						{/if}
					</div>
				{:else}
					<div class="px-5 py-8 text-center text-sm text-ash-400">
						<TriangleAlert size={18} class="mx-auto mb-2 text-amber-400" />
						Bonfire doesn't know where this game saves. Add its save folder and it will be protected from now on.
					</div>
				{/each}
				{#if g.custom}
					<div class="grid gap-4 border-t border-ash-800 px-5 py-4 md:grid-cols-2">
						<div>
							<label class="label" for="inc">Only include (one glob per line)</label>
							<textarea id="inc" class="input h-24 font-mono text-xs" placeholder="saves&#10;*.srm" bind:value={globs.include}></textarea>
						</div>
						<div>
							<label class="label" for="exc">Exclude</label>
							<textarea id="exc" class="input h-24 font-mono text-xs" placeholder="ROMs&#10;*.iso" bind:value={globs.exclude}></textarea>
						</div>
						<div class="md:col-span-2">
							<button class="btn-secondary btn-sm" onclick={() => patch({ include: globs.include.split('\n').map((s) => s.trim()).filter(Boolean), exclude: globs.exclude.split('\n').map((s) => s.trim()).filter(Boolean) })}>Save filters</button>
						</div>
					</div>
				{/if}
			</section>

			{:else if tab === 'history'}
			<section class="card" in:fly={{ y: 8, duration: 220 }}>
				<div class="flex flex-wrap items-center gap-3 border-b border-ash-800 px-5 py-3.5">
					<div class="flex-1">
						<h2 class="font-semibold">Backups</h2>
						<p class="text-xs text-ash-400">Pinned backups are never removed by retention. Tick two to compare them.</p>
					</div>
					{#if picked.length === 2}
						<button class="btn-secondary btn-sm" in:fly={{ x: 8 }} onclick={() => openCompare(picked[0], picked[1])}><GitCompare size={13} /> Compare</button>
					{/if}
				</div>
				{#each d.backups as b, i (b.id)}
					<div class="group flex flex-wrap items-center gap-3 border-b border-ash-800/60 px-5 py-3 text-sm transition-colors last:border-0 hover:bg-ash-850/40">
						<input
							type="checkbox"
							class="accent-[var(--accent)]"
							checked={picked.includes(b.id)}
							onchange={(e) => (picked = e.currentTarget.checked ? [...picked, b.id].slice(-2) : picked.filter((x) => x !== b.id))}
							aria-label="Select for comparison"
						/>
						<div class="w-10 text-center">
							<span class="text-xs text-ash-500">#{b.generation}</span>
							{#if i === 0}<p class="text-[10px] text-ember-400">latest</p>{/if}
						</div>
						<div class="min-w-48 flex-1">
							<p class="font-medium" title={when(b.created_at)}>{ago(b.created_at)} <span class="text-xs font-normal text-ash-500">{when(b.created_at)}</span></p>
							<p class="text-xs text-ash-400">
								{triggerLabel[b.trigger] ?? b.trigger} · {b.file_count} {fileLabel(b.file_count)} · {bytes(b.size)}{#if b.original_size}{' '}of {bytes(b.original_size)}{/if}
								· {b.compression}{#if b.source !== 'local'}{' '}· from {b.device_name}{/if}
							</p>
							{#if b.note}<p class="mt-0.5 text-xs text-amber-200/80">“{b.note}”</p>{/if}
						</div>
						{#if b.status === 'verified'}
							<span class="chip border-emerald-800 text-emerald-300"><CircleCheck size={11} /> verified</span>
						{:else if b.status === 'corrupt' || b.status === 'missing'}
							<span class="chip border-red-800 text-red-300"><TriangleAlert size={11} /> {b.status}</span>
						{/if}
						{#if b.hub_id}<span class="chip border-sky-800 text-sky-300" title="Also on the hub"><Cloud size={11} /> hub</span>{/if}
						{#if b.encrypted}<span class="chip border-violet-800 text-violet-300" title="End-to-end encrypted: only devices with your passphrase can open it"><Lock size={11} /> encrypted</span>{/if}
						<div class="flex gap-1">
							<button class="btn-secondary btn-sm" disabled={busy || b.status === 'missing' || !d.local} onclick={() => openRestore(b)}><RotateCcw size={13} /> Restore</button>
							<button class="btn-ghost btn-sm" title="Restore on one of your devices" disabled={b.status === 'missing'} onclick={() => { pushBackup = b; pushOpen = true; }}><Send size={14} /></button>
							<button class="btn-ghost btn-sm" title="Contents" disabled={b.encrypted} onclick={() => showContents(b)}><FileArchive size={14} /></button>
							{#if d.backups[i + 1]}
								<button class="btn-ghost btn-sm" title="What changed since the backup before" onclick={() => openCompare(d!.backups[i + 1].id, b.id)}><GitCompare size={14} /></button>
							{/if}
							<button class="btn-ghost btn-sm" title="Verify" onclick={() => attempt(() => api.post(`/backups/${b.id}/verify`))}><CircleCheck size={14} /></button>
							<a class="btn-ghost btn-sm" title="Download" href="/api/v1/backups/{b.id}/download"><Download size={14} /></a>
							<button class="btn-ghost btn-sm" title={b.pinned ? 'Unpin' : 'Pin (keep forever)'} onclick={() => attempt(() => api.patch(`/backups/${b.id}`, { pinned: !b.pinned }))}>
								<Pin size={14} class={b.pinned ? 'fill-ember-400 text-ember-400' : ''} />
							</button>
							<button class="btn-ghost btn-sm" title="Add a note" onclick={() => { const n = prompt('Note for this backup', b.note); if (n !== null) attempt(() => api.patch(`/backups/${b.id}`, { note: n })); }}>✎</button>
							<button class="btn-ghost btn-sm hover:text-red-300" title="Delete" onclick={() => del(b)}><Trash2 size={14} /></button>
						</div>
					</div>
				{:else}
					<p class="px-5 py-8 text-center text-sm text-ash-400">No backups yet.</p>
				{/each}
			</section>

			{#if hub && hub.length}
				<section class="card">
					<div class="border-b border-ash-800 px-5 py-3.5">
						<h2 class="font-semibold">On the hub</h2>
						<p class="text-xs text-ash-400">Backups of this game from all your devices. Fetch one to restore it here.</p>
					</div>
					{#each hub as h (h.id)}
						<div class="flex items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0">
							<span class="flex-1">{h.device_name} · {ago(h.created_at)} · {h.file_count} {fileLabel(h.file_count)} · {bytes(h.size)}</span>
							<button class="btn-secondary btn-sm" onclick={() => attempt(() => api.post(`/hub/fetch/${h.id}`), 'Fetched — restore it from the list above')}><Download size={13} /> Fetch</button>
						</div>
					{/each}
				</section>
			{/if}
			{:else}
				<div in:fly={{ y: 8, duration: 220 }}>
					<GameInfoPanel {info} game={g} />
				</div>
			{/if}
		</div>
	</div>

	<ArtPicker bind:open={artOpen} gameId={id} title={g.title} artwork={d.art} />
	<RestoreToDevice bind:open={pushOpen} backup={pushBackup} />

	<Modal bind:open={addOpen} title="Add a save location">
		<label class="text-sm" for="save-path">Local file or folder</label>
		<div class="mt-2 flex gap-2">
			<input id="save-path" class="input min-w-0" placeholder="Absolute path or ~/Games/Saves" bind:value={locationPath} />
			<button class="btn-secondary" onclick={() => (picker = true)}>Browse</button>
		</div>
		{#snippet footer()}
			<button class="btn-secondary" onclick={() => (addOpen = false)}>Cancel</button>
			<button class="btn-primary" disabled={!locationPath.trim()} onclick={addLocation}>Add path</button>
		{/snippet}
	</Modal>
	<FolderPicker bind:open={picker} allowFiles title="Choose a save file or folder" onpick={(p) => (locationPath = p)} />

	<Modal bind:open={pairOpen} title="Pair a save location">
		<p class="mb-3 break-all font-mono text-xs text-ash-300">{pairLocation?.path}</p>
		<label for="pair-key" class="text-sm">Pairing name</label>
		<input class="input mt-1" id="pair-key" placeholder="profile" maxlength="64" bind:value={pairing} />
		<p class="mt-3 text-sm text-ash-300">Use this name on the matching path for <code>{g.key}</code> on your other device. Each name can appear once per game. New snapshots include the pairing.</p>
		{#snippet footer()}
			{#if pairLocation?.pair_key}<button class="btn-ghost" onclick={() => { pairing = ''; savePair(); }}>Unpair</button>{/if}
			<button class="btn-primary" disabled={!pairing.trim()} onclick={savePair}>Save pairing</button>
		{/snippet}
	</Modal>

	<Modal bind:open={restoreOpen} title="Restore backup #{restoreTarget?.generation ?? ''}" wide>
		{#if restoreTarget}
			<p class="mb-4 text-sm text-ash-300">From {when(restoreTarget.created_at)} · {restoreTarget.file_count} {fileLabel(restoreTarget.file_count)} · {restoreTarget.device_name}</p>
			<div class="mb-4 grid gap-2 md:grid-cols-2">
				<button class="rounded-lg border p-3 text-left text-sm {restoreMode === 'original' ? 'border-ember-600 bg-ember-600/10' : 'border-ash-700'}" onclick={() => (restoreMode = 'original')}>
					<p class="font-medium">This device’s locations</p>
					<p class="text-xs text-ash-400">Put the saves back where the game reads them.</p>
				</button>
				<button class="rounded-lg border p-3 text-left text-sm {restoreMode === 'folder' ? 'border-ember-600 bg-ember-600/10' : 'border-ash-700'}" onclick={() => (restoreMode = 'folder')}>
					<p class="font-medium">Another folder</p>
					<p class="text-xs text-ash-400">Extract a copy without overwriting existing files.</p>
				</button>
			</div>
			{#if restoreMode === 'original'}
				<Toggle bind:checked={restoreSafety} label="Back up the current saves first" hint="Recommended — you can undo the restore." />
			{:else}
				<div class="flex gap-2">
					<input class="input font-mono text-xs" placeholder="/path/to/folder" bind:value={restoreFolder} />
					<button class="btn-secondary" onclick={() => (restorePicker = true)}>Browse</button>
				</div>
			{/if}
			{#if planError}
				<p role="alert" class="mt-3 break-words text-sm text-amber-300">{planError}</p>
			{:else if plan.length}
				<h3 class="mt-4 text-sm font-medium">Restore destinations</h3>
				<ul class="mt-2 space-y-2">
					{#each plan as row}
						<li class="rounded-lg bg-ash-950 p-3 text-xs">
							{#if row.pair_key}<span class="text-ember-300">{row.pair_key}</span>{/if}
							{#if row.original !== row.destination}<p class="break-all text-ash-400">From {row.original}</p>{/if}
							<p class="break-all font-mono text-ash-100">{row.destination}</p>
						</li>
					{/each}
				</ul>
			{/if}
			{#if restoreInfo}
				<details class="mt-4">
					<summary class="cursor-pointer text-sm text-ash-300">Only some files ({restoreFiles.length ? `${restoreFiles.length} selected` : 'all'})</summary>
					<div class="mt-2 max-h-56 overflow-y-auto rounded-lg border border-ash-800 bg-ash-950 p-2">
						{#each restoreInfo.archive.files as f (f.path)}
							<label class="flex items-center gap-2 px-1 py-0.5 text-xs">
								<input type="checkbox" value={f.path} bind:group={restoreFiles} />
								<span class="flex-1 truncate font-mono">{f.path}</span>
								<span class="text-ash-500">{bytes(f.size)}</span>
							</label>
						{/each}
					</div>
				</details>
			{/if}
		{/if}
		{#snippet footer()}
			<button class="btn-ghost" onclick={() => (restoreOpen = false)}>Cancel</button>
			<button class="btn-primary" disabled={restoring || !plan.length} onclick={doRestore}>
				{#if restoring}<LoaderCircle size={15} class="animate-spin" />{:else}<RotateCcw size={15} />{/if} Restore
			</button>
		{/snippet}
	</Modal>
	<FolderPicker bind:open={restorePicker} title="Restore into" onpick={(p) => (restoreFolder = p)} />

	<Modal bind:open={compareOpen} title="Compare backups" wide>
		{#if !compare}
			<LoaderCircle class="mx-auto animate-spin text-ash-500" />
		{:else}
			{@const from = d.backups.find((b) => b.id === compare!.from)}
			{@const to = d.backups.find((b) => b.id === compare!.to)}
			<p class="mb-3 text-sm text-ash-300">
				From <b>#{from?.generation}</b> ({when(from?.created_at)}) to <b>#{to?.generation}</b> ({when(to?.created_at)})
			</p>
			<div class="overflow-hidden rounded-lg border border-ash-800"><DiffView diff={compare.diff} empty="These two backups hold identical saves." /></div>
		{/if}
	</Modal>

	<Modal bind:open={contentsOpen} title="Backup contents" wide>
		{#if !contents}
			<LoaderCircle class="mx-auto animate-spin text-ash-500" />
		{:else}
			<p class="mb-3 text-xs text-ash-400">
				{contents.archive.file_count} {fileLabel(contents.archive.file_count)} · {bytes(contents.archive.original_size)} uncompressed → {bytes(contents.archive.compressed_size)} ({contents.archive.algorithm} level {contents.archive.level})
			</p>
			<div class="mb-3 space-y-1">
				{#each contents.roots as r (r.name)}
					<p class="truncate font-mono text-[11px] text-ash-400"><span class="text-ember-400">{r.name === '.' ? '/' : r.name + '/'}</span> ← {r.path}</p>
				{/each}
			</div>
			<div class="max-h-96 overflow-y-auto rounded-lg border border-ash-800 bg-ash-950">
				{#each contents.archive.files as f (f.path)}
					<div class="flex justify-between gap-3 border-b border-ash-900 px-3 py-1 font-mono text-xs last:border-0">
						<span class="truncate">{f.path}</span><span class="shrink-0 text-ash-500">{bytes(f.size)}</span>
					</div>
				{/each}
			</div>
			<p class="mt-3 font-mono text-[11px] text-ash-500">sha256 {contents.archive.content_hash}</p>
		{/if}
	</Modal>
{/if}
