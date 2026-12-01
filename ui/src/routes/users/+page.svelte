<script lang="ts">
	import { api, type User } from '#lib/api.ts';
	import { attempt, toasts } from '#lib/live.svelte.ts';
	import { ago, bytes, plural, when } from '#lib/format.ts';
	import Modal from '#lib/components/Modal.svelte';
	import { Copy, Crown, KeyRound, Ticket, Trash2, UserPlus, Users } from '@lucide/svelte';

	interface Invite {
		code: string;
		role: string;
		created_at: string;
		expires_at: string;
	}
	let users = $state<User[] | null>(null);
	let invites = $state<Invite[]>([]);
	let addOpen = $state(false);
	let form = $state({ username: '', display_name: '', password: '', role: 'member', quota_gb: 0 });
	let editing = $state<User | null>(null);
	let editQuota = $state(0);
	let quotaOpen = $state(false);

	async function load() {
		users = await api.get<User[]>('/users');
		invites = await api.get<Invite[]>('/invites');
	}
	$effect(() => {
		load();
	});

	async function add(e: SubmitEvent) {
		e.preventDefault();
		const r = await attempt(
			() => api.post('/users', { ...form, quota_bytes: Math.round(form.quota_gb * 1024 ** 3) }),
			`Added ${form.display_name || form.username}`
		);
		if (r) {
			addOpen = false;
			form = { username: '', display_name: '', password: '', role: 'member', quota_gb: 0 };
			load();
		}
	}

	async function invite(role: string) {
		const r = await attempt(() => api.post<Invite>('/invites', { role }));
		if (r) {
			navigator.clipboard?.writeText(r.code);
			toasts.push(`Invite ${r.code} copied — valid 7 days`, 'success');
			load();
		}
	}

	async function patchUser(u: User, body: Record<string, unknown>) {
		if (await attempt(() => api.patch(`/users/${u.id}`, body), 'Saved')) load();
	}

	async function resetPw(u: User) {
		const pw = prompt(`New password for ${u.display_name} (at least 8 characters)`);
		if (pw) await attempt(() => api.post(`/users/${u.id}/password`, { password: pw }), 'Password changed — their sessions were signed out');
	}

	async function remove(u: User) {
		if (!confirm(`Remove ${u.display_name}? Their ${u.games} games and ${bytes(u.used_bytes)} of backups on this hub are deleted too.`)) return;
		if (await attempt(() => api.del(`/users/${u.id}`), `Removed ${u.display_name}`)) load();
	}

	const avatar = (u: User) =>
		(u.display_name || u.username)
			.split(/\s+/)
			.map((w) => w[0]?.toUpperCase())
			.slice(0, 2)
			.join('');
	const hue = (s: string) => [...s].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 11);
</script>

<div class="mx-auto max-w-5xl space-y-6 p-6">
	<div class="flex flex-wrap items-end gap-4">
		<div class="flex-1">
			<h1 class="flex items-center gap-2 text-2xl font-semibold"><Users size={22} class="text-ember-400" /> Users</h1>
			<p class="mt-1 max-w-2xl text-sm text-ash-400">
				One Bonfire can keep saves for a whole household. Each person gets their own library, devices and backups,
				and can't see anyone else's. Give them an account (or an invite code), then they pair their PC or Steam Deck
				from <b>Devices &amp; hub</b> on their machine.
			</p>
		</div>
		<button class="btn-secondary" onclick={() => invite('member')}><Ticket size={15} /> Invite code</button>
		<button class="btn-primary" onclick={() => (addOpen = true)}><UserPlus size={15} /> Add user</button>
	</div>

	{#if !users}
		<div class="space-y-3">{#each [1, 2, 3] as _}<div class="skeleton h-20"></div>{/each}</div>
	{:else}
		<div class="stagger grid gap-4 md:grid-cols-2">
			{#each users as u (u.id)}
				<div class="card lift p-5 {u.disabled ? 'opacity-60' : ''}">
					<div class="flex items-start gap-3">
						<span class="flex size-11 shrink-0 items-center justify-center rounded-full text-sm font-semibold text-white" style="background: linear-gradient(135deg, hsl({hue(u.username)} 55% 45%), hsl({(hue(u.username) + 50) % 360} 50% 25%))">{avatar(u)}</span>
						<div class="min-w-0 flex-1">
							<p class="flex items-center gap-2 font-semibold">
								{u.display_name || u.username}
								{#if u.role === 'admin'}<span class="chip border-ember-700 bg-ember-600/10 text-ember-300"><Crown size={10} /> admin</span>{/if}
								{#if u.disabled}<span class="chip border-ash-700 text-ash-400">disabled</span>{/if}
							</p>
							<p class="text-xs text-ash-500">@{u.username} · joined {ago(u.created_at)}{#if !u.has_password}{' '}· no password (this machine only){/if}</p>
						</div>
					</div>
					<div class="mt-4 grid grid-cols-3 gap-2 text-center">
						<div class="rounded-lg bg-ash-950/50 py-2"><p class="font-semibold">{u.games}</p><p class="text-[11px] text-ash-500">games</p></div>
						<div class="rounded-lg bg-ash-950/50 py-2"><p class="font-semibold">{u.devices}</p><p class="text-[11px] text-ash-500">devices</p></div>
						<div class="rounded-lg bg-ash-950/50 py-2"><p class="font-semibold">{bytes(u.used_bytes)}</p><p class="text-[11px] text-ash-500">stored</p></div>
					</div>
					{#if u.quota_bytes > 0}
						{@const pct = Math.min(100, (u.used_bytes / u.quota_bytes) * 100)}
						<div class="mt-3">
							<div class="mb-1 flex justify-between text-[11px] text-ash-500"><span>Quota</span><span>{Math.round(pct)}% of {bytes(u.quota_bytes)}</span></div>
							<div class="h-1.5 overflow-hidden rounded-full bg-ash-800"><div class="h-full rounded-full transition-all duration-700 {pct > 90 ? 'bg-red-500' : 'bg-ember-500'}" style="width: {pct}%"></div></div>
						</div>
					{/if}
					<div class="mt-4 flex flex-wrap gap-1.5">
						<button class="btn-ghost btn-sm" onclick={() => { editing = u; editQuota = u.quota_bytes / 1024 ** 3; quotaOpen = true; }}>Quota</button>
						<button class="btn-ghost btn-sm" onclick={() => patchUser(u, { role: u.role === 'admin' ? 'member' : 'admin' })}>{u.role === 'admin' ? 'Make member' : 'Make admin'}</button>
						<button class="btn-ghost btn-sm" onclick={() => patchUser(u, { disabled: !u.disabled })}>{u.disabled ? 'Enable' : 'Disable'}</button>
						<button class="btn-ghost btn-sm" onclick={() => resetPw(u)}><KeyRound size={13} /> Password</button>
						<button class="btn-ghost btn-sm ml-auto hover:text-red-300" onclick={() => remove(u)} aria-label="Remove"><Trash2 size={13} /></button>
					</div>
				</div>
			{/each}
		</div>

		{#if invites.length}
			<section class="card">
				<div class="border-b border-ash-800 px-5 py-3.5">
					<h2 class="font-semibold">Open invites</h2>
					<p class="text-xs text-ash-400">On the sign-in page, “I have an invite” lets someone create their own account with a code.</p>
				</div>
				{#each invites as i (i.code)}
					<div class="flex items-center gap-3 border-b border-ash-800/60 px-5 py-2.5 text-sm last:border-0">
						<code class="font-mono text-ember-300">{i.code}</code>
						<button class="text-ash-500 hover:text-ash-200" onclick={() => { navigator.clipboard?.writeText(i.code); toasts.push('Copied', 'success'); }} aria-label="Copy"><Copy size={13} /></button>
						<span class="text-xs text-ash-400">{i.role} · expires {when(i.expires_at)}</span>
						<button class="btn-ghost btn-sm ml-auto" onclick={() => attempt(() => api.del(`/invites/${i.code}`)).then(load)}>Revoke</button>
					</div>
				{/each}
			</section>
		{/if}
		<p class="text-center text-xs text-ash-500">{plural(users.length, 'account')} on this Bonfire.</p>
	{/if}
</div>

<Modal bind:open={addOpen} title="Add a user">
	<form id="add-user" class="grid gap-3" onsubmit={add}>
		<div class="grid grid-cols-2 gap-3">
			<div><label class="label" for="un">Username</label><input id="un" class="input" bind:value={form.username} required autocomplete="off" /></div>
			<div><label class="label" for="dn">Shown as</label><input id="dn" class="input" bind:value={form.display_name} placeholder="Mom" /></div>
		</div>
		<div><label class="label" for="pw">Password</label><input id="pw" class="input" type="password" minlength="8" bind:value={form.password} required autocomplete="new-password" /></div>
		<div class="grid grid-cols-2 gap-3">
			<div>
				<label class="label" for="role">Role</label>
				<select id="role" class="input" bind:value={form.role}>
					<option value="member">Member — their own saves</option>
					<option value="admin">Admin — also settings and users</option>
				</select>
			</div>
			<div><label class="label" for="q">Quota (GB, 0 = none)</label><input id="q" class="input" type="number" min="0" step="0.5" bind:value={form.quota_gb} /></div>
		</div>
	</form>
	{#snippet footer()}
		<button class="btn-ghost" onclick={() => (addOpen = false)}>Cancel</button>
		<button class="btn-primary" form="add-user"><UserPlus size={15} /> Add</button>
	{/snippet}
</Modal>

<Modal bind:open={quotaOpen} title="Storage quota for {editing?.display_name ?? ''}">
	<label class="label" for="eq">Quota in GB (0 = unlimited)</label>
	<input id="eq" class="input" type="number" min="0" step="0.5" bind:value={editQuota} />
	<p class="mt-2 text-xs text-ash-500">When a user is over quota, their devices' uploads are refused until old backups are removed.</p>
	{#snippet footer()}
		<button class="btn-ghost" onclick={() => (quotaOpen = false)}>Cancel</button>
		<button class="btn-primary" onclick={async () => { await patchUser(editing!, { quota_bytes: Math.round(editQuota * 1024 ** 3) }); quotaOpen = false; }}>Save</button>
	{/snippet}
</Modal>
