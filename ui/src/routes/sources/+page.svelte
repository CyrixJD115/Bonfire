<script lang="ts">
	import { api, type Game, type LauncherStatus } from '#lib/api.ts';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { ago, bytes } from '#lib/format.ts';
	import Toggle from '#lib/components/Toggle.svelte';
	import FolderPicker from '#lib/components/FolderPicker.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import { FolderPlus, FolderSearch, RefreshCw, TriangleAlert } from '@lucide/svelte';

	let report = $state<{ launchers: LauncherStatus[]; manifest_entries?: number; manifest_error?: string | null } | null>(null);
	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let cfg = $state<any>(null);
	let customs = $state<Game[]>([]);
	let picker = $state(false);
	let form = $state({ name: '', path: '', sync_key: '', pair_key: '', include: '', exclude: '' });

	const scanKey: Record<string, string> = {
		steam: 'steam', heroic: 'heroic', lutris: 'lutris', bottles: 'bottles', legendary: 'legendary',
		epic: 'epic_windows', gog: 'gog_windows', itch: 'itch', recomp: 'recomp', emulator: 'emulators', minecraft: 'minecraft'
	};

	async function load() {
		[report, cfg] = await Promise.all([api.get('/launchers'), api.get('/settings')]);
		customs = (await api.get<Game[]>('/games')).filter((g) => g.custom);
	}
	$effect(() => {
		load();
		return live.on((m) => m.type === 'library' && load());
	});

	async function saveCfg() {
		cfg = await api.put('/settings', cfg);
	}
	async function add(e: SubmitEvent) {
		e.preventDefault();
		const split = (s: string) => s.split('\n').map((x) => x.trim()).filter(Boolean);
		const r = await attempt(() => api.post('/sources', { name: form.name, path: form.path, sync_key: form.sync_key, pair_key: form.pair_key, include: split(form.include), exclude: split(form.exclude) }), `Added ${form.name}`);
		if (r) {
			form = { name: '', path: '', sync_key: '', pair_key: '', include: '', exclude: '' };
			load();
		}
	}
	const lines = (v: string[]) => v.join('\n');
	const unlines = (v: string) => v.split('\n').map((x) => x.trim()).filter(Boolean);
</script>

<div class="mx-auto max-w-6xl space-y-6 p-6">
	<div class="flex items-center justify-between">
		<div>
			<h1 class="text-xl font-semibold">Sources</h1>
			<p class="text-sm text-ash-400">Launchers Bonfire scans, and folders you back up yourself.</p>
		</div>
		<div class="flex gap-2">
			<button class="btn-secondary" disabled={live.status.scanning} onclick={() => attempt(() => api.post('/scan', { refresh_manifest: true }), 'Updating the save database and rescanning')}>
				<RefreshCw size={15} /> Update save database
			</button>
			<button class="btn-primary" disabled={live.status.scanning} onclick={() => attempt(() => api.post('/scan'), 'Scan started')}>
				<RefreshCw size={15} class={live.status.scanning ? 'animate-spin' : ''} /> Rescan
			</button>
		</div>
	</div>

	{#if report?.manifest_error}
		<div class="card flex items-center gap-2 border-amber-900/60 bg-amber-950/30 px-4 py-3 text-sm text-amber-200"><TriangleAlert size={16} /> {report.manifest_error}</div>
	{/if}

	<section class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
		{#each report?.launchers ?? [] as l (l.launcher)}
			<div class="card p-4 {l.enabled ? '' : 'opacity-60'}">
				<div class="flex items-start justify-between gap-2">
					<div>
						<p class="font-medium">{l.label}</p>
						<p class="text-xs {l.error ? 'text-red-300' : l.detected ? 'text-emerald-300' : 'text-ash-500'}">
							{#if !l.enabled}Off{:else if l.error}{l.error}{:else if l.detected}{l.games} games · {l.with_saves} with saves{:else}Not found on this device{/if}
						</p>
					</div>
					{#if cfg && scanKey[l.launcher]}
						<Toggle checked={cfg.scan[scanKey[l.launcher]]} onchange={(v) => { cfg.scan[scanKey[l.launcher]] = v; attempt(saveCfg); }} />
					{/if}
				</div>
				{#each l.roots as r (r)}<p class="mt-2 truncate font-mono text-[11px] text-ash-500" title={r}>{r}</p>{/each}
			</div>
		{/each}
	</section>
	{#if report?.manifest_entries}<p class="text-xs text-ash-500">Ludusavi save database: {report.manifest_entries.toLocaleString()} games.</p>{/if}

	<section class="card">
		<div class="border-b border-ash-800 px-5 py-3.5">
			<h2 class="font-semibold">Custom files and folders</h2>
			<p class="text-xs text-ash-400">Anything else worth keeping: emulator saves, mods, a game Bonfire doesn't know.</p>
		</div>
		{#each customs as c (c.id)}
			<a href="/library/{c.id}" class="flex items-center gap-3 border-b border-ash-800/60 px-5 py-3 text-sm hover:bg-ash-850">
				<span class="min-w-0 flex-1 font-medium">{c.title}<code class="block truncate text-xs text-ash-400">{c.key}</code></span>
				<span class="text-xs text-ash-400">{bytes(c.save_bytes)} · last backup {ago(c.last_backup_at)}</span>
				<StatusBadge status={c.status} />
			</a>
		{/each}
		<form class="grid gap-3 px-5 py-4 md:grid-cols-2" onsubmit={add}>
			<input class="input" placeholder="Name (e.g. Dolphin memory cards)" bind:value={form.name} required />
			<div class="flex gap-2">
				<input class="input font-mono text-xs" aria-label="Local save path" placeholder="Local file or folder path" bind:value={form.path} required />
				<button type="button" aria-label="Browse files and folders" class="btn-secondary" onclick={() => (picker = true)}><FolderSearch size={15} /></button>
			</div>
			<textarea class="input h-16 font-mono text-xs" placeholder="Only include (globs, one per line) — optional" bind:value={form.include}></textarea>
			<textarea class="input h-16 font-mono text-xs" placeholder="Exclude (globs, one per line) — optional" bind:value={form.exclude}></textarea>
			<details class="md:col-span-2">
				<summary class="cursor-pointer text-sm font-medium text-ember-300">Pair paths across devices</summary>
				<p class="mt-2 max-w-prose text-sm text-ash-300">Connect both devices to the same hub. Use the same source key on each device and enter its local path above. Give matching locations the same pairing name, such as “profile” or “states”.</p>
				<div class="mt-3 grid gap-3 sm:grid-cols-2">
					<label class="text-xs text-ash-300">Source key
						<input class="input mt-1" placeholder="Defaults to the source name" bind:value={form.sync_key} />
					</label>
					<label class="text-xs text-ash-300">Pairing name
						<input class="input mt-1" maxlength="64" placeholder="profile" bind:value={form.pair_key} />
					</label>
				</div>
			</details>
			<div class="md:col-span-2"><button class="btn-primary"><FolderPlus size={15} /> Add source</button></div>
		</form>
	</section>

	{#if cfg}
		<section class="card space-y-4 p-5">
			<h2 class="font-semibold">Extra locations to scan</h2>
			<div class="grid gap-4 md:grid-cols-3">
				<div>
					<label class="label" for="sr">Steam libraries / roots</label>
					<textarea id="sr" class="input h-24 font-mono text-xs" value={lines(cfg.scan.extra_steam_roots)} onchange={(e) => (cfg.scan.extra_steam_roots = unlines(e.currentTarget.value))}></textarea>
				</div>
				<div>
					<label class="label" for="hr">Heroic config folders</label>
					<textarea id="hr" class="input h-24 font-mono text-xs" value={lines(cfg.scan.extra_heroic_roots)} onchange={(e) => (cfg.scan.extra_heroic_roots = unlines(e.currentTarget.value))}></textarea>
				</div>
				<div>
					<label class="label" for="wp">Wine prefixes</label>
					<textarea id="wp" class="input h-24 font-mono text-xs" placeholder="~/.wine" value={lines(cfg.scan.extra_wine_prefixes)} onchange={(e) => (cfg.scan.extra_wine_prefixes = unlines(e.currentTarget.value))}></textarea>
				</div>
				<div>
					<label class="label" for="epic">Epic manifest folders</label>
					<textarea id="epic" class="input h-24 font-mono text-xs" placeholder="Folder containing .item files" value={lines(cfg.scan.extra_epic_roots)} onchange={(e) => (cfg.scan.extra_epic_roots = unlines(e.currentTarget.value))}></textarea>
				</div>
				<div>
					<label class="label" for="itch">itch.io data folders</label>
					<textarea id="itch" class="input h-24 font-mono text-xs" placeholder="Folder containing db/butler.db" value={lines(cfg.scan.extra_itch_roots)} onchange={(e) => (cfg.scan.extra_itch_roots = unlines(e.currentTarget.value))}></textarea>
				</div>
				<div>
					<label class="label" for="emu">Portable emulators</label>
					<textarea id="emu" class="input h-24 font-mono text-xs" placeholder="retroarch=~/Portable/RetroArch&#10;pcsx2=~/Games/PCSX2" value={lines(cfg.scan.extra_emulator_roots)} onchange={(e) => (cfg.scan.extra_emulator_roots = unlines(e.currentTarget.value))}></textarea>
					<p class="text-xs text-ash-300">One emulator ID and path per line. RetroArch reads the save and state folders from retroarch.cfg.</p>
				</div>
			</div>
			<button class="btn-secondary btn-sm" onclick={() => attempt(saveCfg, 'Saved — rescan to apply')}>Save</button>
		</section>
	{/if}
</div>

<FolderPicker bind:open={picker} allowFiles title="Choose a save file or folder" onpick={(p) => { form.path = p; if (!form.name) form.name = p.split(/[\\/]/).filter(Boolean).at(-1) ?? ''; }} />
