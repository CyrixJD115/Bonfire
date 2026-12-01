<script lang="ts">
	import { api, type AuthStatus, type Device } from '#lib/api.ts';
	import { attempt } from '#lib/live.svelte.ts';
	import { ago, bytes } from '#lib/format.ts';
	import Toggle from '#lib/components/Toggle.svelte';
	import { Cloud, Copy, Link, Server, Trash2, Unlink, Upload } from '@lucide/svelte';

	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let cfg = $state<any>(null);
	let devices = $state<Device[]>([]);
	let hub = $state<{ paired: boolean; url?: string; online?: boolean; error?: string; hub?: { hub_name: string } } | null>(null);
	let code = $state<{ code: string; expires_at: string } | null>(null);
	let connect = $state({ url: '', code: '' });
	let auth = $state<AuthStatus | null>(null);

	async function load() {
		[auth, devices] = await Promise.all([api.get<AuthStatus>('/auth/status'), api.get<Device[]>('/devices')]);
		if (auth.admin) [cfg, hub] = await Promise.all([api.get('/settings'), api.get('/hub/status')]);
	}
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
</div>
