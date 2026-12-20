<script lang="ts">
	import { api } from '#lib/api.ts';
	import Modal from './Modal.svelte';
	import { ChevronRight, Folder, File, CornerLeftUp } from '@lucide/svelte';

	let {
		open = $bindable(false),
		title = 'Choose a folder',
		start = '',
		allowFiles = false,
		onpick
	}: { open?: boolean; title?: string; start?: string; allowFiles?: boolean; onpick: (path: string) => void } = $props();

	interface Listing {
		path: string;
		parent: string | null;
		dirs: { name: string; path: string }[];
		files?: { name: string; path: string }[];
		shortcuts: { name: string; path: string }[];
	}
	let listing = $state<Listing | null>(null);
	let typed = $state('');
	let error = $state('');
	let hidden = $state(false);

	let revision = 0;
	async function go(path: string, showHidden: boolean) {
		const request = ++revision;
		error = '';
		try {
			const result = await api.get<Listing>(`/fs/browse?path=${encodeURIComponent(path)}&hidden=${showHidden}&files=${allowFiles}`);
			if (request !== revision) return;
			listing = result;
			typed = result.path;
		} catch (e) {
			if (request !== revision) return;
			error = e instanceof Error ? e.message : String(e);
		}
	}
	$effect(() => {
		if (open) {
			listing = null;
			typed = start;
			go(start, false);
			hidden = false;
		}
		return () => { revision++; };
	});
</script>

<Modal bind:open {title} wide>
	<div class="mb-3 flex gap-2">
		<input class="input font-mono text-xs" aria-label="Path" bind:value={typed} onkeydown={(e) => e.key === 'Enter' && go(typed, hidden)} />
		<button class="btn-secondary" onclick={() => go(typed, hidden)}>Go</button>
	</div>
	{#if listing}
		<div class="mb-3 flex flex-wrap gap-1.5">
			{#each listing.shortcuts as s (s.path)}
				<button class="btn-secondary btn-sm" onclick={() => go(s.path, hidden)}>{s.name}</button>
			{/each}
			<label class="ml-auto flex items-center gap-1.5 text-xs text-ash-400">
				<input type="checkbox" bind:checked={hidden} onchange={() => go(listing!.path, hidden)} /> Show hidden
			</label>
		</div>
		<div class="h-80 overflow-y-auto rounded-lg border border-ash-800 bg-ash-950">
			{#if listing.parent}
				<button class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-ash-400 hover:bg-ash-850" onclick={() => go(listing!.parent!, hidden)}>
					<CornerLeftUp size={15} /> ..
				</button>
			{/if}
			{#each listing.dirs as d (d.path)}
				<button class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-ash-850" onclick={() => go(d.path, hidden)}>
					<Folder size={15} class="text-ember-400" />
					<span class="flex-1 truncate">{d.name}</span>
					<ChevronRight size={14} class="text-ash-600" />
				</button>
			{/each}
			{#each listing.files ?? [] as f (f.path)}
				<button class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-ash-850 aria-pressed:bg-ember-600/15"
					aria-pressed={typed === f.path} onclick={() => (typed = f.path)}>
					<File size={15} class="text-ash-400" />
					<span class="flex-1 truncate">{f.name}</span>
				</button>
			{/each}
			{#if !listing.dirs.length && !listing.files?.length}
				<p class="px-3 py-6 text-center text-sm text-ash-500">{allowFiles ? 'No files or folders' : 'No subfolders'}</p>
			{/if}
		</div>
	{/if}
	{#if error}<p class="mt-2 text-sm text-red-400">{error}</p>{/if}
	{#snippet footer()}
		<button class="btn-ghost" onclick={() => (open = false)}>Cancel</button>
		<button
			class="btn-primary"
			disabled={!typed.trim()}
			onclick={() => {
				onpick(typed);
				open = false;
			}}>{allowFiles ? "Use this path" : "Use this folder"}</button
		>
	{/snippet}
</Modal>
