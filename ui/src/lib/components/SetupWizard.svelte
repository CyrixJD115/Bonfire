<script lang="ts">
	import { api, type AuthStatus, type LauncherStatus } from '#lib/api.ts';
	import { live } from '#lib/live.svelte.ts';
	import { bytes } from '#lib/format.ts';
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import Logo from './Logo.svelte';
	import Toggle from './Toggle.svelte';
	import FolderPicker from './FolderPicker.svelte';
	import AppearancePanel from './AppearancePanel.svelte';
	import { ArrowLeft, ArrowRight, Check, FolderSearch, LoaderCircle, Monitor, Server, Link2, ShieldCheck } from '@lucide/svelte';

	let { auth, ondone }: { auth: AuthStatus; ondone: () => void } = $props();

	type Role = 'personal' | 'hub' | 'client';
	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let cfg = $state<any>(null);
	let storage = $state<{ backups_dir: string; free_bytes: number | null } | null>(null);
	let step = $state(0);
	let dir = $state(1);
	let role = $state<Role>('personal');
	let picker = $state(false);
	let username = $state('admin');
	let password = $state('');
	let hubUrl = $state('');
	let pairCode = $state('');
	let paired = $state(false);
	let error = $state('');
	let busy = $state(false);
	let launchers = $state<LauncherStatus[]>([]);
	let scanned = $state(false);
	let summary = $state('');

	const roles: { id: Role; icon: typeof Monitor; title: string; body: string; who: string }[] = [
		{
			id: 'personal',
			icon: Monitor,
			title: 'Just this PC',
			body: 'Back up the games on this computer to a folder here (a second drive or a synced folder works great).',
			who: 'One gamer, one PC or Steam Deck.'
		},
		{
			id: 'hub',
			icon: Server,
			title: 'A hub for everyone',
			body: 'This machine keeps the saves of several devices and people — each with their own account, library and storage quota.',
			who: 'A home server, NAS or always-on PC for the family or friends.'
		},
		{
			id: 'client',
			icon: Link2,
			title: 'Sync to a hub',
			body: 'Back up this PC locally and send every backup to a Bonfire hub, so you can restore on any of your devices.',
			who: 'Someone already runs a Bonfire hub you can use.'
		}
	];

	const steps = $derived(
		role === 'client'
			? ['Welcome', 'Connect', 'Automatic', 'Look', 'Scan']
			: role === 'hub'
				? ['Welcome', 'Storage', 'Account', 'Automatic', 'Look', 'Scan']
				: ['Welcome', 'Storage', 'Automatic', 'Look', 'Account', 'Scan']
	);
	const name = $derived(steps[step]);

	$effect(() => {
		api.get('/settings').then((c) => (cfg = c));
		api.get<{ backups_dir: string; free_bytes: number | null }>('/storage').then((s) => (storage = s));
	});

	$effect(() =>
		live.on(async (m) => {
			if (m.type === 'event' && m.kind === 'scan' && m.level !== 'warning') {
				summary = m.message;
				const r = await api.get<{ launchers: LauncherStatus[] }>('/launchers');
				launchers = r.launchers;
				scanned = true;
			}
		})
	);

	async function save() {
		cfg = await api.put('/settings', cfg);
	}

	async function next() {
		error = '';
		busy = true;
		try {
			if (name === 'Welcome') {
				cfg.server.hub_enabled = role === 'hub';
				if (role === 'hub' && cfg.server.bind === '127.0.0.1') cfg.server.bind = '0.0.0.0';
				await save();
			}
			if (name === 'Storage' || name === 'Automatic') await save();
			if (name === 'Account' && password) {
				if (password.length < 8) throw new Error('Use at least 8 characters.');
				if (!auth.has_admin) await api.post('/auth/setup', { username, password });
			}
			if (name === 'Account' && role === 'hub' && !password && !auth.has_admin) {
				throw new Error('A hub is reached from other devices — it needs an admin password.');
			}
			if (name === 'Connect' && !paired) {
				if (!hubUrl || !pairCode) throw new Error('Enter the hub address and a pairing code, or go back and pick “Just this PC”.');
				await api.post('/hub/connect', { url: hubUrl, code: pairCode });
				paired = true;
			}
			dir = 1;
			step++;
			if (steps[step] === 'Scan' && !scanned) await api.post('/scan', { refresh_manifest: false });
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
		}
	}

	async function finish() {
		cfg = await api.get('/settings');
		cfg.general.setup_complete = true;
		await save();
		ondone();
	}
</script>

<div class="flex min-h-screen items-center justify-center p-6">
	<div class="card w-full max-w-3xl overflow-hidden bg-ash-900/80">
		<div class="flex items-center gap-3 border-b border-ash-800 px-6 py-4">
			<Logo size={32} animated />
			<div class="flex-1">
				<p class="font-semibold">Set up Bonfire</p>
				<p class="text-xs text-ash-400">Step {step + 1} of {steps.length} — {name}</p>
			</div>
			<div class="flex gap-1">
				{#each steps as _, i}
					<span class="h-1.5 rounded-full transition-all duration-500 {i < step ? 'w-6 bg-ember-500' : i === step ? 'w-10 bg-ember-400 shadow-[0_0_8px_var(--glow)]' : 'w-6 bg-ash-700'}"></span>
				{/each}
			</div>
		</div>

		<div class="relative min-h-96 overflow-hidden px-6 py-6">
			{#if !cfg}
				<LoaderCircle class="mx-auto animate-spin text-ash-500" />
			{:else}
				{#key step}
					<div in:fly={{ x: 40 * dir, duration: 280, easing: cubicOut }}>
						{#if name === 'Welcome'}
							<h2 class="text-gradient mb-2 text-3xl font-bold">Never lose a save again.</h2>
							<p class="mb-5 text-ash-300">
								Bonfire finds your saves — Steam (Proton too), Heroic, Lutris, Bottles, emulators, RecompLauncher and any folder —
								and keeps versioned, compressed backups. Even for games with no cloud saves at all, like Dark Souls III.
							</p>
							<p class="label">How will you use this Bonfire?</p>
							<div class="grid gap-3 md:grid-cols-3">
								{#each roles as r (r.id)}
									{@const Icon = r.icon}
									<button
										class="lift rounded-xl border p-4 text-left {role === r.id ? 'border-ember-500 bg-ember-600/10 ring-2 ring-ember-500/25' : 'border-ash-700 bg-ash-950/40'}"
										onclick={() => (role = r.id)}
									>
										<Icon size={22} class={role === r.id ? 'text-ember-400' : 'text-ash-400'} />
										<p class="mt-2 font-semibold">{r.title}</p>
										<p class="mt-1 text-xs text-ash-400">{r.body}</p>
										<p class="mt-2 text-[11px] text-ash-500 italic">{r.who}</p>
									</button>
								{/each}
							</div>
							<div class="mt-5">
								<label class="label" for="dn">Name of this device</label>
								<input id="dn" class="input max-w-sm" bind:value={cfg.general.device_name} />
							</div>
						{:else if name === 'Storage'}
							<h2 class="mb-1 text-lg font-semibold">Where should backups go?</h2>
							<p class="mb-4 text-sm text-ash-400">
								{role === 'hub' ? 'Every user’s backups land here — pick the big disk.' : 'A second drive or a synced folder (Syncthing, Nextcloud…) survives a dead SSD.'}
							</p>
							<label class="label" for="bd">Backup folder</label>
							<div class="flex gap-2">
								<input id="bd" class="input font-mono text-xs" placeholder={storage?.backups_dir} bind:value={cfg.backup.dir} />
								<button class="btn-secondary" onclick={() => (picker = true)}><FolderSearch size={16} /> Browse</button>
							</div>
							<p class="mt-1.5 text-xs text-ash-500">Leave empty for the default. {#if storage?.free_bytes}Free here: {bytes(storage.free_bytes)}.{/if}</p>
							<div class="mt-5 grid grid-cols-2 gap-4">
								<div>
									<label class="label" for="cmp">Compression</label>
									<select id="cmp" class="input" bind:value={cfg.backup.compression}>
										<option value="zstd">zstd — fast, small (recommended)</option>
										<option value="brotli">brotli — smallest, slower</option>
										<option value="gzip">gzip — most compatible</option>
										<option value="none">none</option>
									</select>
								</div>
								<div>
									<label class="label" for="keep">Backups kept per game</label>
									<input id="keep" class="input" type="number" min="0" bind:value={cfg.backup.keep_last} />
								</div>
							</div>
						{:else if name === 'Connect'}
							<h2 class="mb-1 text-lg font-semibold">Connect to your hub</h2>
							<ol class="mb-5 list-decimal space-y-1 pl-5 text-sm text-ash-300">
								<li>On the hub, sign in with <b>your</b> account (ask its admin for one, or an invite code).</li>
								<li>Open <b>Devices &amp; hub</b> and press <b>Pair a device</b> to get a 6-letter code.</li>
								<li>Enter the hub’s address and that code here. Backups stay on this PC too.</li>
							</ol>
							{#if paired}
								<p class="flex items-center gap-2 text-emerald-300"><Check size={18} /> Paired with {hubUrl}</p>
							{:else}
								<div class="grid gap-3 md:grid-cols-3">
									<input class="input md:col-span-2" placeholder="http://homeserver.local:21465" bind:value={hubUrl} />
									<input class="input font-mono uppercase" placeholder="CODE" bind:value={pairCode} maxlength="6" />
								</div>
							{/if}
						{:else if name === 'Automatic'}
							<h2 class="mb-4 text-lg font-semibold">Back up automatically</h2>
							<div class="divide-y divide-ash-800">
								<Toggle bind:checked={cfg.backup.auto_on_exit} label="When a game closes" hint="Detects running games (Proton/Wine included) and backs up after you quit." />
								<Toggle bind:checked={cfg.backup.auto_on_change} label="When save files change" hint="After a quiet period — for games you leave open." />
								<Toggle bind:checked={cfg.backup.hold_while_playing} label="Wait while a game is running" hint={`Games rewrite saves constantly; back up when you quit, plus a checkpoint every ${cfg.backup.checkpoint_minutes} min.`} />
								<Toggle bind:checked={cfg.backup.safety_backup_before_restore} label="Safety backup before restoring" hint="Undo any restore." />
								<Toggle bind:checked={cfg.backup.track_new_games} label="Protect new games automatically" hint="Games found by future scans are backed up without asking." />
							</div>
						{:else if name === 'Look'}
							<h2 class="mb-1 text-lg font-semibold">Make it yours</h2>
							<p class="mb-4 text-sm text-ash-400">Change any of this later in Settings → Appearance.</p>
							<AppearancePanel />
						{:else if name === 'Account'}
							<h2 class="mb-2 text-lg font-semibold">{role === 'hub' ? 'Your admin account' : 'Sign-in (optional)'}</h2>
							{#if auth.has_admin}
								<p class="text-ash-300">An admin account already exists.</p>
							{:else}
								<p class="mb-4 text-sm text-ash-300">
									{#if role === 'hub'}
										You will sign in with this from other devices, and add the rest of the household under <b>Users</b> afterwards
										(or hand out invite codes so they create their own).
									{:else}
										On this machine Bonfire needs no password. Set one if you want to open Bonfire from your phone or another PC.
									{/if}
								</p>
								<div class="grid max-w-md gap-3">
									<input class="input" bind:value={username} placeholder="Username" autocomplete="username" />
									<input class="input" type="password" bind:value={password} placeholder={role === 'hub' ? 'Password (8+ characters)' : 'Password (optional)'} autocomplete="new-password" />
								</div>
							{/if}
						{:else}
							<h2 class="mb-2 text-lg font-semibold">Finding your games</h2>
							{#if !scanned}
								<p class="flex items-center gap-2 text-ash-300"><LoaderCircle size={18} class="animate-spin text-ember-400" /> Scanning launchers, Steam’s own cloud rules and the Ludusavi save database…</p>
								<div class="mt-5 grid grid-cols-2 gap-2">{#each [1, 2, 3, 4, 5, 6] as _}<div class="skeleton h-10"></div>{/each}</div>
							{:else}
								<p class="mb-4 flex items-center gap-2 text-emerald-300"><ShieldCheck size={18} /> {summary}</p>
								<div class="stagger grid grid-cols-2 gap-2">
									{#each launchers.filter((l) => l.enabled) as l (l.launcher)}
										<div class="flex items-center justify-between rounded-lg border border-ash-800 bg-ash-950 px-3 py-2 text-sm">
											<span>{l.label}</span>
											<span class={l.detected ? 'text-ash-200' : 'text-ash-500'}>{l.detected ? `${l.games} games` : 'not found'}</span>
										</div>
									{/each}
								</div>
								{#if role === 'hub'}
									<p class="mt-4 text-sm text-ash-400">Next: open <b>Users</b> to add people, then pair their devices from <b>Devices &amp; hub</b>.</p>
								{/if}
							{/if}
						{/if}
					</div>
				{/key}
			{/if}
			{#if error}<p class="mt-4 text-sm text-red-400" in:fly={{ y: 4 }}>{error}</p>{/if}
		</div>

		<div class="flex justify-between border-t border-ash-800 px-6 py-4">
			<button class="btn-ghost" disabled={step === 0} onclick={() => { dir = -1; step--; }}><ArrowLeft size={16} /> Back</button>
			{#if step < steps.length - 1}
				<button class="btn-primary" disabled={busy} onclick={next}>{#if busy}<LoaderCircle size={16} class="animate-spin" />{/if} Continue <ArrowRight size={16} /></button>
			{:else}
				<button class="btn-primary" disabled={!scanned} onclick={finish}><Check size={16} /> Open my library</button>
			{/if}
		</div>
	</div>
</div>

<FolderPicker bind:open={picker} title="Backup folder" onpick={(p) => cfg && (cfg.backup.dir = p)} />
