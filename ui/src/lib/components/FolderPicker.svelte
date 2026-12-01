<script lang="ts">
	import { api } from '#lib/api.ts';
	import Modal from './Modal.svelte';
	import { ChevronRight, Folder, CornerLeftUp } from '@lucide/svelte';

	let {
		open = $bindable(false),
		title = 'Choose a folder',
		start = '',
		onpick
	}: { open?: boolean; title?: string; start?: string; onpick: (path: string) => void } = $props();

	interface Listing {
		path: string;
		parent: string | null;
		dirs: { name: string; path: string }[];
		shortcuts: { name: string; path: string }[];
	}
	let listing = $state<Listing | null>(null);
	let typed = $state('');
	let error = $state('');
	let hidden = $state(false);

	async function go(path: string) {
		error = '';
		try {
			listing = await api.get<Listing>(`/fs/browse?path=${encodeURIComponent(path)}&hidden=${hidden}`);
			typed = listing.path;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	}
	$effect(() => {
		if (open) go(start);
	});
</script>

<Modal bind:open {title} wide>
	<div class="mb-3 flex gap-2">
		<input class="input font-mono text-xs" bind:value={typed} onkeydown={(e) => e.key === 'Enter' && go(typed)} />
		<button class="btn-secondary" onclick={() => go(typed)}>Go</button>
	</div>
	{#if listing}
		<div class="mb-3 flex flex-wrap gap-1.5">
			{#each listing.shortcuts as s (s.path)}
				<button class="btn-secondary btn-sm" onclick={() => go(s.path)}>{s.name}</button>
			{/each}
			<label class="ml-auto flex items-center gap-1.5 text-xs text-ash-400">
				<input type="checkbox" bind:checked={hidden} onchange={() => go(listing!.path)} /> hidden folders
			</label>
		</div>
		<div class="h-80 overflow-y-auto rounded-lg border border-ash-800 bg-ash-950">
			{#if listing.parent}
				<button class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-ash-400 hover:bg-ash-850" onclick={() => go(listing!.parent!)}>
					<CornerLeftUp size={15} /> ..
				</button>
			{/if}
			{#each listing.dirs as d (d.path)}
				<button class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-ash-850" ondblclick={() => go(d.path)} onclick={() => (typed = d.path)}>
					<Folder size={15} class="text-ember-400" />
					<span class="flex-1 truncate">{d.name}</span>
					<ChevronRight size={14} class="text-ash-600" />
				</button>
			{:else}
				<p class="px-3 py-6 text-center text-sm text-ash-500">No sub-folders</p>
			{/each}
		</div>
	{/if}
	{#if error}<p class="mt-2 text-sm text-red-400">{error}</p>{/if}
	{#snippet footer()}
		<button class="btn-ghost" onclick={() => (open = false)}>Cancel</button>
		<button
			class="btn-primary"
			onclick={() => {
				onpick(typed);
				open = false;
			}}>Use this folder</button
		>
	{/snippet}
</Modal>
