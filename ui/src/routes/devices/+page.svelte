<script lang="ts">
	import { api, type AuthStatus, type Device, type DeviceCommand, type Peer } from '#lib/api.ts';
	import { attempt } from '#lib/live.svelte.ts';
	import { ago, bytes } from '#lib/format.ts';
	import Toggle from '#lib/components/Toggle.svelte';
	import { ArrowLeftRight, Cloud, Link, Lock, LockOpen, Plus, RefreshCw, Server, Trash2, Unlink, Upload, X } from '@lucide/svelte';

	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let cfg = $state<any>(null);
	let devices = $state<Device[]>([]);
	let hub = $state<{ paired: boolean; url?: string; online?: boolean; error?: string; hub?: { hub_name: string } } | null>(null);
	let code = $state<{ code: string; expires_at: string } | null>(null);
	let connect = $state({ url: '', code: '' });
	let auth = $state<AuthStatus | null>(null);
	let commands = $state<DeviceCommand[]>([]);
	let peers = $state<Peer[]>([]);
	let passphrase = $state('');
	let newPeer = $state({ name: '', url: '', token: '', direction: 'push', interval_minutes: 60 });
	let peerOpen = $state(false);
	let syncing = $state<number | null>(null);

	async function load() {
		[auth, devices, commands] = await Promise.all([api.get<AuthStatus>('/auth/status'), api.get<Device[]>('/devices'), api.get<DeviceCommand[]>('/commands').catch(() => [])]);
		if (auth.admin) [cfg, hub, peers] = await Promise.all([api.get('/settings'), api.get('/hub/status'), api.get<Peer[]>('/peers').catch(() => [])]);
	}
	async function setE2e(on: boolean) {
		const r = await attempt(() => api.post('/hub/e2e', { passphrase: on ? passphrase : '' }), on ? 'End-to-end encryption is on' : 'End-to-end encryption is off for new uploads');
		passphrase = '';
		if (r) load();
	}
	async function addPeer(e: SubmitEvent) {
		e.preventDefault();
		if (await attempt(() => api.post('/peers', newPeer), 'Peer added')) {
			newPeer = { name: '', url: '', token: '', direction: 'push', interval_minutes: 60 };
			peerOpen = false;
			load();
		}
	}
	async function syncPeer(p: Peer) {
		syncing = p.id;
		const r = await attempt(() => api.post<{ pushed: number; pulled: number }>(`/peers/${p.id}/sync`));
		syncing = null;
		if (r) {
			load();
		}
	}
	const statusCls: Record<string, string> = {
		pending: 'border-amber-800 text-amber-300',
		running: 'border-sky-800 text-sky-300',
		done: 'border-emerald-800 text-emerald-300',
		failed: 'border-red-800 text-red-300',
		cancelled: 'border-ash-700 text-ash-400',
		expired: 'border-ash-700 text-ash-400'
	};
	$effect(() => {
		load();
	});
	const remote = $derived(devices.filter((d) => !d.is_local));
	const me = $derived(devices.find((d) => d.is_local));
	const loopback = $derived(cfg && ['127.0.0.1', 'localhost', '::1'].includes(cfg.server.bind));
</script>

<div class="mx-auto max-w-5xl space-y-6 p-6">
	<div>
		<h1 class="text-xl font-semibold">Devices & hub</h1>
		<p class="text-sm text-ash-400">
			Every Bonfire backs up its own games. Make one install the <strong>hub</strong> (a desktop, home server or NAS) and
			pair the others: their backups are copied there, so a dead drive or a new PC never costs you a save.
		</p>
	</div>

	{#if auth && !auth.admin}
		<section class="card space-y-4 p-5">
			<div>
				<h2 class="font-semibold">Pair your devices with this hub</h2>
				<p class="text-sm text-ash-400">
					Install Bonfire on your PC or Steam Deck, choose <b>Sync to a hub</b> in its setup (or Devices &amp; hub → Sync), and enter
					this hub’s address and the code below. Your backups go to your own space here — nobody else sees them.
				</p>
			</div>
			{#if auth.hub_enabled}
				<div class="flex flex-wrap items-center gap-3">
					<button class="btn-primary" onclick={async () => (code = (await attempt(() => api.post('/hub/pairing-code'))) ?? null)}><Link size={15} /> Pair a device</button>
					{#if code}
						<span class="rounded-lg border border-ember-700 bg-ember-950/40 px-4 py-2 font-mono text-2xl tracking-[0.3em] text-ember-200">{code.code}</span>
						<span class="text-xs text-ash-400">valid 10 minutes · address: <code>{location.origin}</code></span>
					{/if}
				</div>
			{:else}
				<p class="text-sm text-amber-300">This Bonfire isn’t accepting devices right now — ask its admin to turn on hub mode.</p>
			{/if}
			<div>
				<p class="label">Your devices</p>
				{#each remote as d (d.id)}
					<div class="flex items-center gap-3 border-b border-ash-800/60 py-2 text-sm last:border-0">
						<span class="flex-1">{d.name} <span class="text-xs text-ash-500">{d.platform}</span></span>
						<span class="text-xs text-ash-400">{d.backup_count} backups · {bytes(d.backup_bytes)} · seen {ago(d.last_seen_at)}</span>
						<button class="text-ash-500 hover:text-red-300" title="Remove and revoke" onclick={() => confirm(`Remove ${d.name}?`) && attempt(() => api.del(`/devices/${d.id}`)).then(load)}><Trash2 size={14} /></button>
					</div>
				{:else}
					<p class="text-sm text-ash-500">No devices paired yet.</p>
				{/each}
			</div>
		</section>
	{/if}

	{#if me && auth?.admin}
		<section class="card flex items-center gap-4 p-5">
			<Server size={22} class="text-ember-400" />
			<div class="flex-1">
				<p class="font-medium">{me.name} <span class="text-sm text-ash-500">(this device · {me.platform})</span></p>
				<p class="text-xs text-ash-400">{me.backup_count} backups · {bytes(me.backup_bytes)}</p>
			</div>
		</section>
	{/if}

	{#if cfg}
		<section class="card">
			<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
				<div>
					<h2 class="font-semibold">Use this device as a hub</h2>
					<p class="text-xs text-ash-400">Accept backups from your other devices.</p>
				</div>
				<Toggle checked={cfg.server.hub_enabled} onchange={async (v) => { cfg.server.hub_enabled = v; cfg = await api.put('/settings', cfg); }} />
			</div>
			{#if cfg.server.hub_enabled}
				<div class="space-y-4 px-5 py-4">
					{#if loopback}
						<p class="rounded-lg border border-amber-900/60 bg-amber-950/30 px-3 py-2 text-sm text-amber-200">
							Bonfire only listens on this machine ({cfg.server.bind}). Set the bind address to <code>0.0.0.0</code> in Settings → Server
							(and create an admin account) so other devices can reach it.
						</p>
					{/if}
					<p class="text-xs text-ash-400">
						A pairing code adds a device to <b>your</b> account. For family members, add them under <a href="/users" class="text-ember-300 underline">Users</a>
						— they sign in here and pair their own devices, so each person’s saves stay separate.
					</p>
					<div class="flex flex-wrap items-center gap-3">
						<button class="btn-primary" onclick={async () => (code = (await attempt(() => api.post('/hub/pairing-code'))) ?? null)}><Link size={15} /> New pairing code</button>
						{#if code}
							<span class="rounded-lg border border-ember-700 bg-ember-950/40 px-4 py-2 font-mono text-2xl tracking-[0.3em] text-ember-200">{code.code}</span>
							<span class="text-xs text-ash-400">valid for 10 minutes — enter it on the other device</span>
						{/if}
					</div>
					<div>
						<p class="label">Paired devices</p>
						{#each remote as d (d.id)}
							<div class="flex items-center gap-3 border-b border-ash-800/60 py-2 text-sm last:border-0">
								<span class="flex-1">{d.name} <span class="text-xs text-ash-500">{d.platform}</span></span>
								<span class="text-xs text-ash-400">{d.backup_count} backups · {bytes(d.backup_bytes)} · seen {ago(d.last_seen_at)}</span>
								<button class="text-ash-500 hover:text-red-300" title="Remove and revoke" onclick={() => confirm(`Remove ${d.name}? Its backups stay on this hub.`) && attempt(() => api.del(`/devices/${d.id}`)).then(load)}><Trash2 size={14} /></button>
							</div>
						{:else}
							<p class="text-sm text-ash-500">No devices paired yet.</p>
						{/each}
					</div>
				</div>
			{/if}
		</section>

		{#if cfg.server.hub_enabled}
			<section class="card">
				<div class="flex flex-wrap items-center gap-3 border-b border-ash-800 px-5 py-3.5">
					<ArrowLeftRight size={17} class="text-ember-400" />
					<div class="flex-1">
						<h2 class="font-semibold">Replicate to another hub</h2>
						<p class="text-xs text-ash-400">
							An off-site copy of everything on this hub — every person's backups — on another Bonfire (a friend's NAS, a VPS). Nothing is sent twice; encrypted backups stay encrypted.
						</p>
					</div>
					<button class="btn-secondary btn-sm" onclick={() => (peerOpen = !peerOpen)}><Plus size={13} /> Add</button>
				</div>
				{#if peerOpen}
					<form class="grid gap-3 border-b border-ash-800 px-5 py-4 md:grid-cols-2" onsubmit={addPeer}>
						<input class="input" placeholder="Name (e.g. Alex's NAS)" bind:value={newPeer.name} required />
						<input class="input" placeholder="https://other-hub:21465" bind:value={newPeer.url} required />
						<input class="input font-mono text-xs md:col-span-2" type="password" placeholder="An admin API token made on the other hub (Settings → API tokens)" bind:value={newPeer.token} required />
						<select class="input" bind:value={newPeer.direction}>
							<option value="push">Send our backups there</option>
							<option value="pull">Fetch theirs here</option>
							<option value="both">Both ways</option>
						</select>
						<div class="flex items-center gap-2"><input class="input w-24" type="number" min="0" bind:value={newPeer.interval_minutes} /><span class="text-xs text-ash-400">minutes between runs (0 = by hand)</span></div>
						<div class="md:col-span-2"><button class="btn-primary btn-sm"><Plus size={13} /> Add peer</button></div>
					</form>
				{/if}
				{#each peers as p (p.id)}
					<div class="flex flex-wrap items-center gap-3 border-b border-ash-800/60 px-5 py-3 text-sm last:border-0">
						<div class="min-w-60 flex-1">
							<p class="font-medium">{p.name} <span class="text-xs font-normal text-ash-500">{p.url} · {p.direction} · {p.interval_minutes ? `every ${p.interval_minutes} min` : 'by hand'}</span></p>
							<p class="text-xs text-ash-400">
								{#if p.last_result?.error}<span class="text-red-300">{p.last_result.error}</span>
								{:else if p.last_sync_at}Last run {ago(p.last_sync_at)}: {p.last_result?.pushed ?? 0} sent, {p.last_result?.pulled ?? 0} received{#if p.last_result?.errors?.length}, <span class="text-amber-300">{p.last_result.errors.length} failed</span>{/if}
								{:else}Never run{/if}
							</p>
						</div>
						<Toggle checked={p.enabled} onchange={(v) => attempt(() => api.patch(`/peers/${p.id}`, { ...p, enabled: v })).then(load)} />
						<button class="btn-secondary btn-sm" disabled={syncing !== null} onclick={() => syncPeer(p)}><RefreshCw size={13} class={syncing === p.id ? 'animate-spin' : ''} /> Now</button>
						<button class="text-ash-500 hover:text-red-300" title="Remove" onclick={() => confirm(`Stop replicating with ${p.name}? Copies already there stay.`) && attempt(() => api.del(`/peers/${p.id}`)).then(load)}><Trash2 size={14} /></button>
					</div>
				{:else}
					{#if !peerOpen}<p class="px-5 py-4 text-sm text-ash-500">No peers yet.</p>{/if}
				{/each}
			</section>
		{/if}

		<section class="card">
			<div class="border-b border-ash-800 px-5 py-3.5">
				<h2 class="font-semibold">Sync this device to a hub</h2>
				<p class="text-xs text-ash-400">New backups are uploaded automatically; uploads retry when the hub is offline.</p>
			</div>
			<div class="px-5 py-4">
				{#if hub?.paired}
					<div class="flex flex-wrap items-center gap-3">
						<Cloud size={20} class={hub.online ? 'text-emerald-400' : 'text-red-400'} />
						<div class="flex-1">
							<p class="font-medium">{hub.hub?.hub_name ?? hub.url}</p>
							<p class="text-xs text-ash-400">{hub.url} · {hub.online ? 'online' : `offline (${hub.error ?? 'unreachable'})`}</p>
						</div>
						<Toggle checked={cfg.hub.upload} label="Upload new backups" onchange={async (v) => { cfg.hub.upload = v; cfg = await api.put('/settings', cfg); }} />
						<button class="btn-secondary btn-sm" onclick={() => attempt(async () => { const r = await api.post<{ uploaded: number }>('/hub/sync'); return r; }, 'Synced')}><Upload size={14} /> Sync now</button>
						<button class="btn-ghost btn-sm" onclick={() => confirm('Disconnect from the hub?') && attempt(() => api.post('/hub/disconnect')).then(load)}><Unlink size={14} /> Disconnect</button>
					</div>
					<div class="mt-4 space-y-3 border-t border-ash-800 pt-4">
						<div class="flex flex-wrap items-center gap-3">
							{#if cfg.hub.e2e_enabled}<Lock size={18} class="text-violet-300" />{:else}<LockOpen size={18} class="text-ash-500" />{/if}
							<div class="min-w-60 flex-1">
								<p class="text-sm font-medium">End-to-end encryption {cfg.hub.e2e_enabled ? 'is on' : 'is off'}</p>
								<p class="text-xs text-ash-400">
									Uploads are encrypted on this device with your passphrase; the hub (and any hub it replicates to) can't read them.
									Use the <b>same passphrase on every device of yours</b> — without it, those copies can't be opened.
								</p>
							</div>
						</div>
						<form class="flex flex-wrap gap-2" onsubmit={(e) => { e.preventDefault(); setE2e(true); }}>
							<input class="input max-w-xs" type="password" minlength="8" placeholder={cfg.hub.e2e_enabled ? 'Change passphrase' : 'Passphrase (8+ characters)'} bind:value={passphrase} />
							<button class="btn-secondary" disabled={passphrase.length < 8}><Lock size={14} /> {cfg.hub.e2e_enabled ? 'Change' : 'Turn on'}</button>
							{#if cfg.hub.e2e_enabled}<button type="button" class="btn-ghost" onclick={() => confirm('Turn off end-to-end encryption for new uploads?') && setE2e(false)}>Turn off</button>{/if}
						</form>
						<Toggle checked={cfg.hub.accept_remote_restore} label="Accept “restore on this device” from the hub's web UI" hint="A safety backup is always made first; games must be closed." onchange={async (v) => { cfg.hub.accept_remote_restore = v; cfg = await api.put('/settings', cfg); }} />
					</div>
				{:else}
					<form class="grid gap-3 md:grid-cols-[1fr_10rem_auto]" onsubmit={async (e) => { e.preventDefault(); if (await attempt(() => api.post('/hub/connect', connect), 'Paired with the hub')) load(); }}>
						<input class="input" placeholder="http://hub.local:21465" bind:value={connect.url} required />
						<input class="input font-mono uppercase" placeholder="Code" bind:value={connect.code} required />
						<button class="btn-primary"><Link size={15} /> Pair</button>
					</form>
				{/if}
			</div>
		</section>
	{/if}

	{#if commands.length}
		<section class="card">
			<div class="border-b border-ash-800 px-5 py-3.5">
				<h2 class="font-semibold">Restore requests</h2>
				<p class="text-xs text-ash-400">Backups you asked a device to restore. A device picks requests up within a minute when it's online.</p>
			</div>
			{#each commands.slice(0, 20) as c (c.id)}
				<div class="flex flex-wrap items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0">
					<span class="min-w-60 flex-1">{c.game_title} <span class="text-xs text-ash-500">(backup from {ago(c.backup_created_at)}) → {c.device_name}</span>{#if c.message}<span class="block text-xs text-ash-400">{c.message}</span>{/if}</span>
					<span class="chip {statusCls[c.status] ?? 'border-ash-700'}">{c.status}</span>
					<span class="text-xs text-ash-500">{ago(c.updated_at)}</span>
					{#if c.status === 'pending'}<button class="text-ash-500 hover:text-red-300" title="Cancel" onclick={() => attempt(() => api.del(`/commands/${c.id}`)).then(load)}><X size={14} /></button>{/if}
				</div>
			{/each}
		</section>
	{/if}
</div>
