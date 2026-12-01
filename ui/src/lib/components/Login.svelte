
<script lang="ts">
	import { api, type AuthStatus } from '#lib/api.ts';
	import Logo from './Logo.svelte';

	let { auth, ondone }: { auth: AuthStatus; ondone: () => void } = $props();
	let username = $state('admin');
	let password = $state('');
	let code = $state('');
	let error = $state('');
	let busy = $state(false);
	let joining = $state(false);
	let invite = $state('');
	let displayName = $state('');
	const creating = $derived(!auth.has_admin);

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			if (joining) await api.post('/auth/join', { username, password, invite, display_name: displayName });
			else if (creating) await api.post('/auth/setup', { username, password, setup_code: code });
			else await api.post('/auth/login', { username, password });
			ondone();
		} catch (err) {
			error = err instanceof Error ? err.message : String(err);
		} finally {
			busy = false;
		}
	}
</script>

<div class="flex min-h-screen items-center justify-center p-6">
	<form class="card w-full max-w-sm space-y-4 bg-ash-900/80 p-7" onsubmit={submit}>
		<div class="flex flex-col items-center gap-2 pb-2 text-center">
			<Logo size={52} animated />
			<h1 class="text-xl font-semibold">{joining ? 'Join with an invite' : creating ? 'Create the admin account' : 'Sign in to Bonfire'}</h1>
			<p class="text-sm text-ash-400">
				{joining
					? `Create your own account on ${auth.device_name}.`
					: creating
						? 'This Bonfire is reachable from the network. Enter the setup code from its log to claim it.'
						: auth.device_name}
			</p>
		</div>
		{#if joining}
			<div>
				<label class="label" for="inv">Invite code</label>
				<input id="inv" class="input font-mono uppercase" bind:value={invite} placeholder="BF-…" required />
			</div>
			<div>
				<label class="label" for="dname">Your name</label>
				<input id="dname" class="input" bind:value={displayName} placeholder="Shown to others on this hub" />
			</div>
		{:else if creating}
			<div>
				<label class="label" for="code">Setup code</label>
				<input id="code" class="input font-mono uppercase" bind:value={code} autocomplete="one-time-code" required />
			</div>
		{/if}
		<div>
			<label class="label" for="user">Username</label>
			<input id="user" class="input" bind:value={username} autocomplete="username" required />
		</div>
		<div>
			<label class="label" for="pw">Password</label>
			<input id="pw" class="input" type="password" bind:value={password} autocomplete={creating || joining ? 'new-password' : 'current-password'} minlength={creating || joining ? 8 : undefined} required />
		</div>
		{#if error}<p class="text-sm text-red-400">{error}</p>{/if}
		<button class="btn-primary w-full" disabled={busy}>{joining ? 'Create my account' : creating ? 'Create account' : 'Sign in'}</button>
		{#if !creating}
			<button type="button" class="w-full text-center text-xs text-ash-400 hover:text-ash-200" onclick={() => { joining = !joining; error = ''; username = joining ? '' : 'admin'; }}>
				{joining ? 'I already have an account' : 'I have an invite code'}
			</button>
		{/if}
	</form>
</div>
