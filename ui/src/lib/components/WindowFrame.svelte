<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { getCurrentWindow, type Window as TauriWindow } from '@tauri-apps/api/window';
	import { Minus, Square, Copy, X } from '@lucide/svelte';
	import { live } from '#lib/live.svelte.ts';
	import Logo from './Logo.svelte';

	let frame = $state.raw<TauriWindow>();
	let maximized = $state(false);
	const panel = $derived(page.url.searchParams.get('panel') === '1');
	const connection = $derived(!live.connected ? 'Connecting' : live.status.paused ? 'Paused' :
		live.status.backing_up.length ? 'Backing up' : live.status.scanning ? 'Scanning' :
		live.status.running_games.length ? 'In game' : 'Connected');

	onMount(() => {
		if (!('__TAURI_INTERNALS__' in window)) return;
		const win = getCurrentWindow();
		let active = true;
		async function measure() { maximized = await win.isMaximized(); }
		async function attach() {
			await measure();
			await win.setDecorations(false);
			if (!active) return;
			frame = win;
			document.documentElement.dataset.frame = 'custom';
			window.addEventListener('resize', measure);
		}
		// Older services and native-frame launches keep the operating system's controls.
		attach().catch(() => {});
		return () => {
			active = false;
			window.removeEventListener('resize', measure);
			delete document.documentElement.dataset.frame;
		};
	});

	function drag(e: MouseEvent) {
		if (e.button !== 0 || !frame) return;
		if (e.detail === 2) frame.toggleMaximize();
		else frame.startDragging();
	}
</script>

{#if frame}
	<header class="titlebar relative z-[100] flex h-9 items-stretch border-b border-ash-700/80 bg-ash-950 text-ash-300 select-none">
		<div role="presentation" onmousedown={drag} class="flex min-w-0 flex-1 items-center gap-2 px-3">
			<Logo size={21} animated={connection === 'Backing up'} />
			<span class="text-[11px] font-bold tracking-[.16em] text-ash-100">BONFIRE</span>
			{#if panel}<span class="truncate text-xs text-ash-400">Notifications</span>{/if}
			<span class="ml-auto flex shrink-0 items-center gap-2 text-[11px]">
				<span class="size-1.5 rounded-full {live.status.paused || !live.connected ? 'bg-amber-400' : 'bg-emerald-400'}"></span>{connection}
			</span>
		</div>
		<button aria-label="Minimize" onclick={() => frame?.minimize()}><Minus size={14}/></button>
		<button aria-label={maximized ? 'Restore window' : 'Maximize'} onclick={() => frame?.toggleMaximize()}>
			{#if maximized}<Copy size={12}/>{:else}<Square size={12}/>{/if}
		</button>
		<button aria-label={panel ? 'Close' : 'Hide in tray'} title={panel ? 'Close' : 'Hide in tray'} onclick={() => frame?.close()}><X size={15}/></button>
	</header>
{/if}

<style>
	.titlebar { background-image: linear-gradient(105deg, color-mix(in oklab, var(--accent) 14%, transparent), transparent 48%); }
	button { display: grid; width: 44px; place-items: center; }
	button:hover { background: var(--color-ash-700); color: var(--color-ash-50); }
	button:last-child:hover { background: #bd3540; color: white; }
	:global(html[data-frame] .h-screen) { height: calc(100dvh - 36px); }
	:global(html[data-frame] .min-h-screen) { min-height: calc(100dvh - 36px); }
	:global(html[data-frame] .fixed.inset-0.z-50) { top: 36px; }
</style>
