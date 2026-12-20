<script lang="ts">
	import '../app.css';
	import WindowFrame from '#lib/components/WindowFrame.svelte';
	import { page } from '$app/state';
	import { inbox } from '#lib/inbox.svelte.ts';
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { api, type AuthStatus, type Game } from '#lib/api.ts';
	import { attempt, live } from '#lib/live.svelte.ts';
	import { prefs } from '#lib/prefs.svelte.ts';
	import { ago } from '#lib/format.ts';
	import Logo from '#lib/components/Logo.svelte';
	import Toasts from '#lib/components/Toasts.svelte';
	import Login from '#lib/components/Login.svelte';
	import SetupWizard from '#lib/components/SetupWizard.svelte';
	import Backdrop from '#lib/components/Backdrop.svelte';
	import CommandPalette from '#lib/components/CommandPalette.svelte';
	import {
		Activity,
		Bell,
		Archive,
		Gamepad2,
		House,
		Library,
		LoaderCircle,
		LogOut,
		MonitorSmartphone,
		Pause,
		Play,
		RefreshCw,
		Search,
		Settings,
		ShieldCheck,
		Layers,
		Users,
		Hourglass
	} from '@lucide/svelte';

	let { children } = $props();
	let auth = $state<AuthStatus | null>(null);
	let palette = $state(false);
	let running = $state<Game[]>([]);

	$effect(() => {
		prefs.apply();
	});

	async function loadAuth() {
		const next = await api.get<AuthStatus>('/auth/status');
		if (auth?.user?.id !== next.user?.id || !next.authenticated) {
			live.disconnect();
			inbox.reset();
		}
		auth = next;
		inbox.auth = next;
		if (auth.authenticated) {
			live.connect();
			prefs.sync();
		}
	}
	$effect(() => {
		loadAuth();
		const h = () => loadAuth();
		window.addEventListener('bonfire:unauthorized', h);
		return () => window.removeEventListener('bonfire:unauthorized', h);
	});

	// Names of running games for the "now playing" pill.
	$effect(() => {
		const ids = live.status.running_games;
		if (!ids.length) {
			running = [];
			return;
		}
		Promise.all(ids.map((id) => api.get<{ game: Game }>(`/games/${id}`).then((d) => d.game).catch(() => null))).then(
			(gs) => (running = gs.filter((g): g is Game => !!g))
		);
	});

	$effect(() => {
		if (!auth?.authenticated || !live.connected) return;
		return inbox.listen();
	});

	const admin = $derived(!!auth?.admin);
	const nav = $derived([
		{ href: '/', label: 'Overview', icon: House },
		{ href: '/library', label: 'Library', icon: Library },
		{ href: '/backups', label: 'Backups', icon: Archive },
		{ href: '/activity', label: 'Activity', icon: Activity },
		...(admin ? [{ href: '/sources', label: 'Sources', icon: Layers }] : []),
		{ href: '/devices', label: 'Devices & hub', icon: MonitorSmartphone },
		...(admin ? [{ href: '/users', label: 'Users', icon: Users }] : []),
		{ href: '/settings', label: 'Settings', icon: Settings }
	]);
	const active = (href: string) => (href === '/' ? page.url.pathname === '/' : page.url.pathname.startsWith(href));

	const busyText = $derived(
		live.status.scanning
			? 'Scanning…'
			: live.status.restoring.length
				? 'Restoring…'
				: live.status.backing_up.length
					? `Backing up ${live.status.backing_up.length}…`
					: ''
	);
	const mode = $derived(
		auth?.hub_enabled ? { label: 'Hub', hint: 'Other devices back up here' } : { label: 'Personal', hint: 'Backs up this PC' }
	);
	const initials = $derived(
		(auth?.user?.display_name || auth?.user?.username || 'You')
			.split(/\s+/)
			.map((w) => w[0]?.toUpperCase())
			.slice(0, 2)
			.join('')
	);

	function onkey(e: KeyboardEvent) {
		const t = e.target as HTMLElement;
		if (e.key === '/' && !['INPUT', 'TEXTAREA', 'SELECT'].includes(t.tagName)) {
			e.preventDefault();
			palette = true;
		}
	}
</script>

<svelte:window onkeydown={onkey} />
<Backdrop />
<WindowFrame />

{#if !auth}
	<div class="flex min-h-screen items-center justify-center"><Logo size={56} animated /></div>
{:else if !auth.authenticated}
	<Login {auth} ondone={loadAuth} />
{:else if auth.setup_required && auth.admin}
	<SetupWizard {auth} ondone={loadAuth} />
{:else if page.url.pathname === '/notifications' && page.url.searchParams.get('panel') === '1'}
	<main class="h-screen overflow-y-auto">{@render children()}</main>
{:else}
	<div class="flex h-screen overflow-hidden">
		<aside class="shell hidden md:flex w-60 shrink-0 flex-col border-r border-ash-800/70 bg-ash-900/60">
			<a href="/" class="group flex items-center gap-2.5 px-5 pt-5 pb-6">
				<span class="transition-transform group-hover:scale-110"><Logo size={30} animated={live.status.backing_up.length > 0} /></span>
				<span class="text-lg font-semibold tracking-tight">Bonfire</span>
				<span class="ml-auto rounded-full border border-ash-700 px-1.5 py-px text-[10px] text-ash-400" title={mode.hint}>{mode.label}</span>
			</a>
			<nav class="flex flex-1 flex-col gap-0.5 px-3">
				{#each nav as item (item.href)}
					{@const Icon = item.icon}
					<a
						href={item.href}
						class="group relative flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200 {active(item.href)
							? 'bg-ember-600/15 text-ember-300'
							: 'text-ash-300 hover:translate-x-0.5 hover:bg-ash-800/70 hover:text-ash-100'}"
					>
						{#if active(item.href)}
							<span class="absolute top-1.5 bottom-1.5 left-0 w-0.5 rounded-full bg-ember-500 shadow-[0_0_10px_var(--glow)]" in:fly={{ x: -6, duration: 200 }}></span>
						{/if}
						<Icon size={17} class="transition-transform group-hover:scale-110" />
						{item.label}
					</a>
				{/each}
			</nav>
			<div class="space-y-3 border-t border-ash-800/70 px-4 py-4 text-xs text-ash-400">
				<div class="flex items-center gap-2">
					<span class="relative flex size-2">
						{#if live.connected && !live.status.paused}<span class="absolute inline-flex size-full animate-ping rounded-full bg-emerald-400 opacity-60"></span>{/if}
						<span class="relative inline-flex size-2 rounded-full {live.connected ? (live.status.paused ? 'bg-amber-400' : 'bg-emerald-400') : 'bg-red-500'}"></span>
					</span>
					{#if !live.connected}Reconnecting…{:else if live.status.paused}Automatic backups paused{:else}Watching {live.status.watching} locations{/if}
				</div>
				<div>Last scan {ago(live.status.last_scan_at)}</div>
				<div class="flex items-center gap-2.5 rounded-lg border border-ash-800 bg-ash-900/60 p-2">
					<span class="flex size-8 items-center justify-center rounded-full bg-gradient-to-br from-ember-500 to-ember-800 text-xs font-semibold text-white">{initials}</span>
					<div class="min-w-0 flex-1">
						<p class="truncate text-sm text-ash-100">{auth.user?.display_name || auth.user?.username}</p>
						<p class="truncate">{auth.admin ? 'Admin' : 'Member'} · {auth.device_name}</p>
					</div>
					{#if auth.via === 'session'}
						<button class="rounded p-1 hover:bg-ash-800 hover:text-ash-200" title="Sign out" onclick={async () => { await api.post('/auth/logout'); loadAuth(); }}><LogOut size={14} /></button>
					{/if}
				</div>
				<p class="text-center text-[10px] text-ash-600">v{auth.version}</p>
			</div>
		</aside>

		<div class="flex min-w-0 flex-1 flex-col">
			<header class="shell flex items-center gap-2 border-b border-ash-800/70 px-3 py-3 lg:gap-3 lg:px-6">
				<a class="md:hidden" href="/" aria-label="Overview"><Logo /></a>
				<button class="input flex max-w-md flex-1 items-center gap-2 text-left text-ash-500 hover:border-ash-600" onclick={() => (palette = true)}>
					<Search size={16} />
					<span class="hidden flex-1 truncate lg:block">Search Bonfire</span>
					<kbd class="hidden lg:block rounded border border-ash-700 px-1.5 text-[10px]">Ctrl K</kbd>
				</button>
				<div class="flex-1"></div>
				{#each running as g (g.id)}
					<a href="/library/{g.id}" class="glow-pulse flex items-center gap-2 rounded-full border border-emerald-700/60 bg-emerald-950/50 px-3 py-1 text-xs text-emerald-300" transition:fly={{ y: -8, duration: 200 }} title="Automatic backups wait until you quit">
						<Gamepad2 size={13} /> {g.title}
						{#if live.status.pending_games.includes(g.id)}<Hourglass size={12} class="text-amber-300" />{/if}
					</a>
				{/each}
				{#if busyText}
					<span class="flex items-center gap-2 text-sm text-ember-300" transition:fly={{ y: -8, duration: 200 }}><LoaderCircle size={15} class="animate-spin" />{busyText}</span>
				{/if}
				<a class="btn-ghost relative" class:text-ember-300={active('/notifications')} aria-label="Notifications, {inbox.unread} unread" title="Notifications" href="/notifications">
					<Bell size={18} />
					{#if inbox.unread}
						<span class="absolute -top-1 right-0 rounded-full bg-ember-400 px-1.5 text-[10px] font-bold text-ash-950">{inbox.unread > 99 ? '99+' : inbox.unread}</span>
					{/if}
				</a>
				{#if admin}
					<button
						class="btn-ghost"
						title={live.status.paused ? 'Resume automatic backups' : 'Pause automatic backups'}
						onclick={() => attempt(() => api.put('/watch', { paused: !live.status.paused }))}
					>
						{#if live.status.paused}<Play size={16} />{:else}<Pause size={16} />{/if}
					</button>
					<button class="btn-secondary" disabled={live.status.scanning} onclick={() => attempt(() => api.post('/scan'), 'Scan started')}>
						<RefreshCw size={15} class={live.status.scanning ? 'animate-spin' : ''} /> Scan
					</button>
					<button class="btn-primary" onclick={() => attempt(() => api.post('/backup-all'), 'Backing up every changed game')}>
						<ShieldCheck size={15} /> Back up all
					</button>
				{/if}
			</header>
			<main class="min-h-0 flex-1 overflow-y-auto">
				{#key page.url.pathname}
					<div in:fly={{ y: 10, duration: prefs.animate ? 260 : 0, easing: cubicOut }}>
						{@render children()}
					</div>
				{/key}
			</main>
		</div>
	</div>
	<CommandPalette bind:open={palette} {admin} />
{/if}
<Toasts />
