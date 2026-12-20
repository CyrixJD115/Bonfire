<script lang="ts">
	import { api, type AuthStatus } from '#lib/api.ts';
	import { attempt, live, toasts } from '#lib/live.svelte.ts';
	import { ago, bytes } from '#lib/format.ts';
	import Toggle from '#lib/components/Toggle.svelte';
	import FolderPicker from '#lib/components/FolderPicker.svelte';
	import AppearancePanel from '#lib/components/AppearancePanel.svelte';
	import { Bell, BellRing, Copy, Database, FolderInput, FolderSearch, Gamepad2, KeyRound, MonitorSmartphone, Palette, PanelTop, Save, Send, Trash2 } from '@lucide/svelte';

	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let cfg = $state<any>(null);
	let saved = $state('');
	let storage = $state<{ backups_dir: string; free_bytes: number | null; config_file: string; data_dir: string } | null>(null);
	let auth = $state<AuthStatus | null>(null);
	let tokens = $state<{ id: number; name: string; prefix: string; created_at: string; last_used_at: string | null; device_id: string | null }[]>([]);
	let newToken = $state('');
	let tokenName = $state('');
	let picker = $state(false);
	let sgdbKey = $state('');
	let account = $state({ display_name: '', current: '', password: '' });
	let notifyToken = $state('');
	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let health = $state<any>(null);

	const ranges: Record<string, [number, number]> = { zstd: [1, 22], brotli: [0, 11], gzip: [0, 9], none: [0, 0] };

	async function load() {
		[auth, tokens] = await Promise.all([api.get<AuthStatus>('/auth/status'), api.get('/tokens')]);
		account.display_name = auth?.user?.display_name ?? '';
		if (auth?.admin) {
			[cfg, storage, health] = await Promise.all([api.get('/settings'), api.get('/storage'), api.get('/system/health')]);
			saved = JSON.stringify(cfg);
		}
		if (location.hash) setTimeout(() => document.querySelector(location.hash)?.scrollIntoView({ behavior: 'smooth' }), 50);
	}
	$effect(() => {
		load();
	});
	const dirty = $derived(cfg && JSON.stringify(cfg) !== saved);

	async function save() {
		const body = { ...cfg, art: { ...cfg.art, steamgriddb_key: sgdbKey || null }, notify: { ...cfg.notify, token: notifyToken || null } };
		const r = await attempt(() => api.put('/settings', body), 'Settings saved');
		if (r) {
			cfg = r;
			saved = JSON.stringify(cfg);
			sgdbKey = '';
			notifyToken = '';
		}
	}
	/** The folder in the saved settings (what backups use now). */
	const savedDir = $derived(saved ? (JSON.parse(saved).backup.dir as string) : '');
	async function moveBackups() {
		const to = (cfg.backup.dir as string).trim();
		if (!to || !confirm(`Move every backup to ${to} and use that folder from now on?`)) return;
		if (await attempt(() => api.post('/storage/move', { dir: to }), 'Moving backups in the background…')) {
			// The setting switches when the move completes.
			cfg.backup.dir = savedDir;
		}
	}
	$effect(() => {
		return live.on((m) => {
			if (m.type === 'event' && m.kind === 'system' && m.message.startsWith('Moved ')) load();
		});
	});

	async function createToken() {
		const r = await attempt(() => api.post<{ token: string }>('/tokens', { name: tokenName }));
		if (r) {
			newToken = r.token;
			tokenName = '';
			tokens = await api.get('/tokens');
		}
	}
	async function accountSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (account.display_name !== auth?.user?.display_name) await attempt(() => api.patch('/me', { display_name: account.display_name }), 'Name saved');
		if (account.password) {
			await attempt(() => api.post('/auth/password', { current: account.current, new: account.password }), 'Password changed');
		}
		account.current = account.password = '';
		auth = await api.get('/auth/status');
	}
</script>

{#snippet section(title: string, hint: string)}
	<div class="border-b border-ash-800 px-5 py-3.5">
		<h2 class="font-semibold">{title}</h2>
		<p class="text-xs text-ash-400">{hint}</p>
	</div>
{/snippet}

<div class="mx-auto max-w-5xl space-y-6 p-6 pb-24">
	<h1 class="text-xl font-semibold">Settings</h1>
	<section class="card" id="appearance">
		<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
			<Palette size={17} class="text-ember-400" />
			<div>
				<h2 class="font-semibold">Appearance</h2>
				<p class="text-xs text-ash-400">Saved to your account, so it follows you to every device.</p>
			</div>
		</div>
		<div class="px-5 py-5"><AppearancePanel /></div>
	</section>

	<section class="card">
		{@render section('Your account', auth?.user ? `Signed in as @${auth.user.username}${auth.via === 'local' ? ' (trusted on this computer)' : ''}.` : '')}
		<form class="grid gap-3 px-5 py-4 md:grid-cols-4" onsubmit={accountSubmit}>
			<input class="input" placeholder="Shown as" bind:value={account.display_name} />
			{#if auth?.user?.has_password}<input class="input" type="password" placeholder="Current password" bind:value={account.current} autocomplete="current-password" />{/if}
			<input class="input" type="password" placeholder={auth?.user?.has_password ? 'New password' : 'Set a password (8+)'} bind:value={account.password} minlength="8" autocomplete="new-password" />
			<button class="btn-secondary"><KeyRound size={15} /> Save</button>
		</form>
		{#if auth?.admin && !auth?.user?.has_password}
			<p class="mx-5 mb-4 text-xs text-ash-500">A password lets you sign in from your phone or another PC, and is required before exposing Bonfire to the network.</p>
		{/if}
	</section>

	{#if cfg}
		<section class="card">
			{@render section('This device', 'How it shows up on backups and on your other devices.')}
			<div class="px-5 py-4">
				<label class="label" for="dn">Device name</label>
				<input id="dn" class="input max-w-sm" bind:value={cfg.general.device_name} />
			</div>
		</section>

		<section class="card">
			{@render section('Backups', 'Where archives live and how many are kept.')}
			<div class="space-y-4 px-5 py-4">
				<div>
					<label class="label" for="bd">Backup folder</label>
					<div class="flex gap-2">
						<input id="bd" class="input font-mono text-xs" placeholder={storage?.backups_dir} bind:value={cfg.backup.dir} />
						<button class="btn-secondary" onclick={() => (picker = true)}><FolderSearch size={15} /></button>
					</div>
					{#if live.status.moving}
						<div class="mt-2">
							<p class="mb-1 text-xs text-ash-300">Moving backups: {live.status.moving[0]} of {live.status.moving[1]}…</p>
							<div class="h-1.5 overflow-hidden rounded-full bg-ash-800"><div class="h-full rounded-full bg-ember-500 transition-all" style="width: {(live.status.moving[0] / Math.max(1, live.status.moving[1])) * 100}%"></div></div>
						</div>
					{:else if cfg.backup.dir && cfg.backup.dir !== savedDir}
						<div class="mt-2 flex flex-wrap items-center gap-2">
							<button class="btn-primary btn-sm" onclick={moveBackups}><FolderInput size={13} /> Move existing backups there</button>
							<span class="text-xs text-ash-500">…or just Save to keep old backups where they are (they stay usable).</span>
						</div>
					{:else}
						<p class="mt-1 text-xs text-ash-500">{#if storage?.free_bytes}{bytes(storage.free_bytes)} free.{/if}</p>
					{/if}
				</div>
				<div class="grid gap-4 md:grid-cols-3">
					<div>
						<label class="label" for="cmp">Compression</label>
						<select id="cmp" class="input" bind:value={cfg.backup.compression} onchange={() => (cfg.backup.level = { zstd: 3, brotli: 5, gzip: 6, none: 0 }[cfg.backup.compression as string])}>
							<option value="zstd">zstd</option><option value="brotli">brotli</option><option value="gzip">gzip</option><option value="none">none</option>
						</select>
					</div>
					<div>
						<label class="label" for="lvl">Level {cfg.backup.level}</label>
						<input id="lvl" type="range" class="w-full accent-ember-500" min={ranges[cfg.backup.compression][0]} max={ranges[cfg.backup.compression][1]} bind:value={cfg.backup.level} disabled={cfg.backup.compression === 'none'} />
						<p class="text-xs text-ash-500">Higher = smaller, slower.</p>
					</div>
					<div>
						<label class="label" for="kl">Keep per game</label>
						<input id="kl" type="number" min="0" class="input" bind:value={cfg.backup.keep_last} />
						<p class="text-xs text-ash-500">0 = keep all. Pinned are always kept.</p>
					</div>
					<div>
						<label class="label" for="kd">Remove older than (days)</label>
						<input id="kd" type="number" min="0" class="input" bind:value={cfg.backup.keep_days} />
						<p class="text-xs text-ash-500">0 = never by age. The newest is always kept.</p>
					</div>
					<div>
						<label class="label" for="db">Quiet time before auto backup (s)</label>
						<input id="db" type="number" min="5" class="input" bind:value={cfg.backup.debounce_secs} />
					</div>
					<div>
						<label class="label" for="iv">Back up everything every (min)</label>
						<input id="iv" type="number" min="0" class="input" bind:value={cfg.backup.interval_minutes} />
						<p class="text-xs text-ash-500">0 = off.</p>
					</div>
				</div>
				<div class="divide-y divide-ash-800">
					<Toggle bind:checked={cfg.backup.auto_on_exit} label="Back up when a game closes" />
					<Toggle bind:checked={cfg.backup.auto_on_change} label="Back up when saves change" />
					<Toggle bind:checked={cfg.backup.skip_unchanged} label="Skip backups when nothing changed" />
					<Toggle bind:checked={cfg.backup.safety_backup_before_restore} label="Safety backup before every restore" />
					<Toggle bind:checked={cfg.backup.include_config} label="Include game settings files" hint="Ludusavi entries tagged “config” (graphics, controls), not only saves." />
					<Toggle bind:checked={cfg.backup.track_new_games} label="Protect newly found games automatically" />
				</div>
				<div class="flex items-center gap-3 border-t border-ash-800 pt-3">
					<button class="btn-secondary btn-sm" onclick={() => attempt(() => api.post('/storage/optimize'), 'Recompressing older backups in the background')}>Recompress existing backups</button>
					<span class="text-xs text-ash-500">Re-encodes backups made with another codec or a lower level; content and hashes stay identical.</span>
				</div>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<Gamepad2 size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">While you play</h2>
					<p class="text-xs text-ash-400">Games rewrite their saves every minute or so. Bonfire waits for you to quit instead of backing up each write.</p>
				</div>
			</div>
			<div class="space-y-4 px-5 py-4">
				<Toggle bind:checked={cfg.backup.hold_while_playing} label="Hold automatic backups while a game runs" hint="One backup when you quit (plus checkpoints below). Changes still show live on the game's page." />
				<div class="grid gap-4 md:grid-cols-3">
					<div>
						<label class="label" for="cp">In-game checkpoint every (min)</label>
						<input id="cp" type="number" min="0" class="input" bind:value={cfg.backup.checkpoint_minutes} disabled={!cfg.backup.hold_while_playing} />
						<p class="text-xs text-ash-500">For long sessions. 0 = only when you quit.</p>
					</div>
					<div>
						<label class="label" for="cd">Cooldown between automatic backups (min)</label>
						<input id="cd" type="number" min="0" class="input" bind:value={cfg.backup.cooldown_minutes} />
						<p class="text-xs text-ash-500">Per game. Exit and manual backups ignore it.</p>
					</div>
					<div>
						<label class="label" for="mf">Stop when free space is below (MiB)</label>
						<input id="mf" type="number" min="0" class="input" bind:value={cfg.backup.min_free_mb} />
						<p class="text-xs text-ash-500">Protects the disk from filling up. 0 = off.</p>
					</div>
				</div>
				<p class="rounded-lg border border-ash-800 bg-ash-950/50 px-3 py-2 text-xs text-ash-400">
					Saves rewritten with identical bytes never create a new backup — Bonfire compares the content, not just file dates.
				</p>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<MonitorSmartphone size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">Your other devices</h2>
					<p class="text-xs text-ash-400">With a hub, Bonfire notices when another of your devices has a newer save — or when the same game changed on two of them.</p>
				</div>
			</div>
			<div class="space-y-3 px-5 py-4">
				<Toggle bind:checked={cfg.sync.enabled} label="Compare with my other devices" />
				<Toggle bind:checked={cfg.sync.auto_pull} disabled={!cfg.sync.enabled} label="Take newer saves automatically" hint="Only when nothing changed here since; a safety backup is made first. Off: you are asked." />
				<div class="max-w-xs">
					<label class="label" for="sm">Check every (minutes)</label>
					<input id="sm" type="number" min="1" class="input" bind:value={cfg.sync.check_minutes} disabled={!cfg.sync.enabled} />
				</div>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<BellRing size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">Reminders</h2>
					<p class="text-xs text-ash-400">Nudges on the overview, in the tray and in Notifications.</p>
				</div>
			</div>
			<div class="space-y-3 px-5 py-4">
				<Toggle bind:checked={cfg.reminders.enabled} label="Remind me about unprotected saves" />
				<div class="grid gap-4 md:grid-cols-3">
					<div>
						<label class="label" for="rc">Changed, not backed up for (hours)</label>
						<input id="rc" type="number" min="0" class="input" bind:value={cfg.reminders.changed_hours} disabled={!cfg.reminders.enabled} />
					</div>
					<div>
						<label class="label" for="ru">Never backed up, found (hours) ago</label>
						<input id="ru" type="number" min="0" class="input" bind:value={cfg.reminders.unprotected_hours} disabled={!cfg.reminders.enabled} />
					</div>
					<div>
						<label class="label" for="rs">Played, no backup for (days)</label>
						<input id="rs" type="number" min="0" class="input" bind:value={cfg.reminders.stale_days} disabled={!cfg.reminders.enabled} />
					</div>
				</div>
				<p class="text-xs text-ash-500">0 turns a reminder off. Any game can be snoozed from its reminder.</p>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<PanelTop size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">Desktop notifications</h2>
					<p class="text-xs text-ash-400">
						Choose when Bonfire shows a desktop popup. Open <a class="text-ember-300 hover:underline" href="/notifications">Notifications</a> to see recent events even when popups are off.
					</p>
				</div>
			</div>
			<div class="space-y-3 px-5 py-4">
				<div class="max-w-xs">
					<label class="label" for="dash">“Open Bonfire” opens</label>
					<select id="dash" class="input" bind:value={cfg.desktop.dashboard}>
						<option value="app">The Bonfire window (when installed)</option>
						<option value="browser">My browser</option>
					</select>
				</div>
				<div class="grid gap-x-6 md:grid-cols-2">
					<Toggle bind:checked={cfg.desktop.notify_conflicts} label="Conflicts and newer saves" />
					<Toggle bind:checked={cfg.desktop.notify_reminders} label="Reminders" />
					<Toggle bind:checked={cfg.desktop.notify_new_games} label="New games found" />
					<Toggle bind:checked={cfg.desktop.notify_errors} label="Failures" />
					<Toggle bind:checked={cfg.desktop.notify_game_start} label="When a game starts" />
					<Toggle bind:checked={cfg.desktop.notify_backups} label="Every backup" />
					<Toggle bind:checked={cfg.desktop.notify_restores} label="Completed restores" />
				</div>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<Bell size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">Notifications</h2>
					<p class="text-xs text-ash-400">Get pinged on your phone when a backup fails or the disk runs low.</p>
				</div>
			</div>
			<div class="space-y-4 px-5 py-4">
				<div class="grid gap-4 md:grid-cols-3">
					<div>
						<label class="label" for="nk">Service</label>
						<select id="nk" class="input" bind:value={cfg.notify.kind}>
							<option value="">Off</option>
							<option value="ntfy">ntfy</option>
							<option value="discord">Discord webhook</option>
							<option value="gotify">Gotify</option>
							<option value="webhook">Any JSON webhook</option>
						</select>
					</div>
					<div class="md:col-span-2">
						<label class="label" for="nu">URL</label>
						<input id="nu" class="input font-mono text-xs" bind:value={cfg.notify.url} disabled={!cfg.notify.kind} placeholder={{ ntfy: 'https://ntfy.sh/my-bonfire-topic', discord: 'https://discord.com/api/webhooks/…', gotify: 'https://gotify.example.com', webhook: 'https://…' }[cfg.notify.kind as string] ?? ''} />
					</div>
				</div>
				{#if cfg.notify.kind === 'gotify' || cfg.notify.kind === 'webhook'}
					<div>
						<label class="label" for="nt">{cfg.notify.kind === 'gotify' ? 'App token' : 'Bearer token (optional)'} {cfg.notify.token_set ? '(set)' : ''}</label>
						<input id="nt" class="input max-w-md font-mono text-xs" type="password" bind:value={notifyToken} placeholder={cfg.notify.token_set ? '•••••••• (leave empty to keep)' : ''} />
					</div>
				{/if}
				<div class="grid gap-x-6 md:grid-cols-3">
					<Toggle bind:checked={cfg.notify.on_error} label="Failures & low disk" disabled={!cfg.notify.kind} />
					<Toggle bind:checked={cfg.notify.on_restore} label="Restores" disabled={!cfg.notify.kind} />
					<Toggle bind:checked={cfg.notify.on_backup} label="Every backup" disabled={!cfg.notify.kind} />
				</div>
				<button class="btn-secondary btn-sm" disabled={!cfg.notify.kind || dirty} title={dirty ? 'Save first' : ''} onclick={() => attempt(() => api.post('/notify/test'), 'Test notification sent')}><Send size={13} /> Send a test</button>
			</div>
		</section>

		<section class="card">
			<div class="flex items-center gap-2 border-b border-ash-800 px-5 py-3.5">
				<Database size={17} class="text-ember-400" />
				<div>
					<h2 class="font-semibold">Maintenance & health</h2>
					<p class="text-xs text-ash-400">Bonfire looks after itself: database snapshots and periodic checks of every archive.</p>
				</div>
			</div>
			<div class="space-y-4 px-5 py-4">
				<div class="grid gap-4 md:grid-cols-3">
					<div>
						<label class="label" for="ds">Daily database snapshots kept</label>
						<input id="ds" type="number" min="0" class="input" bind:value={cfg.maintenance.db_snapshots_keep} />
					</div>
					<div>
						<label class="label" for="vd">Re-verify archives every (days)</label>
						<input id="vd" type="number" min="0" class="input" bind:value={cfg.maintenance.verify_every_days} />
						<p class="text-xs text-ash-500">Catches disk rot early. 0 = off.</p>
					</div>
					<div class="pt-5"><Toggle bind:checked={cfg.maintenance.protondb} label="ProtonDB ratings" hint="One small cached request per Steam game." /></div>
				</div>
				{#if health}
					<div class="grid gap-3 rounded-lg border border-ash-800 bg-ash-950/50 p-3 text-sm md:grid-cols-4">
						<div><p class="text-xs text-ash-500">Database</p><p class={health.integrity === 'ok' ? 'text-emerald-300' : 'text-red-300'}>{health.integrity === 'ok' ? 'Healthy' : health.integrity}</p></div>
						<div><p class="text-xs text-ash-500">Size · schema</p><p>{bytes(health.db_bytes)} · v{health.schema_version}</p></div>
						<div><p class="text-xs text-ash-500">Snapshots</p><p>{health.snapshots.length}{health.snapshots[0] ? ` · latest ${health.snapshots[0].name.slice(8, 18)}` : ''}</p></div>
						<div><p class="text-xs text-ash-500">Save rules known</p><p>{health.manifest_entries.toLocaleString()} Ludusavi{health.steam_appinfo_apps ? ` · ${health.steam_appinfo_apps} Steam apps` : ''}</p></div>
					</div>
				{/if}
				<button class="btn-secondary btn-sm" onclick={() => attempt(() => api.post('/system/snapshot'), 'Database snapshot written').then(async () => (health = await api.get('/system/health')))}><Database size={13} /> Snapshot now</button>
			</div>
		</section>

		<section class="card">
			{@render section('Scanning', 'Save locations come from the launchers and the Ludusavi community database.')}
			<div class="grid gap-4 px-5 py-4 md:grid-cols-2">
				<Toggle bind:checked={cfg.scan.on_startup} label="Scan when Bonfire starts" />
				<Toggle bind:checked={cfg.scan.split_emulator_saves} label="One game per title for emulators" hint="RetroArch, Dolphin, PPSSPP, RPCS3, PCSX2 and DuckStation saves become separate games (own history, restore and sync)." />
				<Toggle bind:checked={cfg.scan.registry} label="Back up Windows registry saves" hint="Games that keep saves in the registry — inside Wine/Proton prefixes, and on Windows." />
				<div>
					<label class="label" for="ttl">Refresh the save database every (days)</label>
					<input id="ttl" type="number" min="1" class="input" bind:value={cfg.scan.manifest_ttl_days} />
				</div>
			</div>
		</section>

		<section class="card">
			{@render section('Artwork', 'Steam games get art from Steam. Others need a free SteamGridDB API key.')}
			<div class="space-y-3 px-5 py-4">
				<Toggle bind:checked={cfg.art.enabled} label="Download artwork" />
				<div>
					<label class="label" for="sg">SteamGridDB API key {cfg.art.steamgriddb_key_set ? '(set)' : ''}</label>
					<input id="sg" class="input font-mono text-xs" type="password" placeholder={cfg.art.steamgriddb_key_set ? '•••••••• (leave empty to keep)' : 'steamgriddb.com → Preferences → API'} bind:value={sgdbKey} />
				</div>
			</div>
		</section>

		<section class="card">
			{@render section('Server', 'Changes to the address or port apply after restarting Bonfire.')}
			<div class="grid gap-4 px-5 py-4 md:grid-cols-3">
				<div>
					<label class="label" for="bind">Listen on</label>
					<select id="bind" class="input" bind:value={cfg.server.bind}>
						<option value="127.0.0.1">This computer only (127.0.0.1)</option>
						<option value="0.0.0.0">The whole network (0.0.0.0)</option>
						{#if !['127.0.0.1', '0.0.0.0'].includes(cfg.server.bind)}<option value={cfg.server.bind}>{cfg.server.bind}</option>{/if}
					</select>
				</div>
				<div>
					<label class="label" for="port">Port</label>
					<input id="port" type="number" class="input" bind:value={cfg.server.port} />
				</div>
				<div class="pt-5"><Toggle bind:checked={cfg.server.require_auth_local} label="Require login on this computer too" /></div>
			</div>
			<div class="px-5 pb-4">
				<Toggle bind:checked={cfg.server.hub_enabled} label="Hub mode: accept backups from other devices" hint="For a home server or always-on PC. Each user's devices upload to their own space." />
			</div>
			{#if cfg.server.bind !== '127.0.0.1' && !auth?.has_admin}
				<p class="mx-5 mb-4 rounded-lg border border-amber-900/60 bg-amber-950/30 px-3 py-2 text-sm text-amber-200">Set a password in “Your account” above before exposing Bonfire to the network.</p>
			{/if}
		</section>

		<section class="card">
			{@render section('API tokens', 'For scripts and other tools: send “Authorization: Bearer <token>”. Device tokens are created by pairing.')}
			<div class="px-5 py-4">
				{#each tokens as t (t.id)}
					<div class="flex items-center gap-3 border-b border-ash-800/60 py-2 text-sm last:border-0">
						<span class="flex-1">{t.name} <span class="font-mono text-xs text-ash-500">{t.prefix}…</span></span>
						<span class="text-xs text-ash-400">used {ago(t.last_used_at)}</span>
						<button class="text-ash-500 hover:text-red-300" title="Revoke" onclick={() => confirm(`Revoke ${t.name}?`) && attempt(() => api.del(`/tokens/${t.id}`)).then(async () => (tokens = await api.get('/tokens')))}><Trash2 size={14} /></button>
					</div>
				{/each}
				<div class="mt-3 flex gap-2">
					<input class="input max-w-xs" placeholder="Token name" bind:value={tokenName} />
					<button class="btn-secondary" disabled={!tokenName} onclick={createToken}>Create token</button>
				</div>
				{#if newToken}
					<div class="mt-3 flex items-center gap-2 rounded-lg border border-ember-800 bg-ember-950/30 px-3 py-2">
						<code class="flex-1 truncate font-mono text-xs">{newToken}</code>
						<button class="btn-ghost btn-sm" onclick={() => { navigator.clipboard.writeText(newToken); toasts.push('Copied', 'success'); }}><Copy size={14} /></button>
					</div>
					<p class="mt-1 text-xs text-ash-500">Shown once — store it now.</p>
				{/if}
			</div>
		</section>

		<p class="text-xs text-ash-500">Config file: <span class="font-mono">{storage?.config_file}</span> · data: <span class="font-mono">{storage?.data_dir}</span></p>
	{/if}
</div>

{#if dirty || sgdbKey || notifyToken}
	<div class="fixed right-6 bottom-6 z-40">
		<button class="btn-primary shadow-xl shadow-black/40" onclick={save}><Save size={15} /> Save changes</button>
	</div>
{/if}

<FolderPicker bind:open={picker} title="Backup folder" onpick={(p) => (cfg.backup.dir = p)} />
