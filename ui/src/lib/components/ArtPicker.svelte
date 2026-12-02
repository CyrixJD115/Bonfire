<script lang="ts">
	// Choose a game's artwork: Steam's own, SteamGridDB's candidates (any game you search
	// for when the automatic match was wrong), or your own image.
	import { api, type ArtCandidate } from '#lib/api.ts';
	import { attempt, toasts } from '#lib/live.svelte.ts';
	import Modal from './Modal.svelte';
	import { Check, ImageUp, LoaderCircle, Search } from '@lucide/svelte';

	let { open = $bindable(false), gameId, title }: { open?: boolean; gameId: number; title: string } = $props();
	type Kind = 'grid' | 'hero' | 'logo' | 'icon';
	const kinds: { id: Kind; label: string }[] = [
		{ id: 'grid', label: 'Cover' },
		{ id: 'hero', label: 'Banner' },
		{ id: 'logo', label: 'Logo' },
		{ id: 'icon', label: 'Icon' }
	];
	let kind = $state<Kind>('grid');
	let items = $state<ArtCandidate[] | null>(null);
	let error = $state('');
	let query = $state('');
	let games = $state<{ id: number; name: string; release_date: number | null }[]>([]);
	let sgdbId = $state<number | null>(null);
	let chosen = $state('');
	let busy = $state(false);

	async function load() {
		items = null;
		error = '';
		try {
			items = await api.get<ArtCandidate[]>(`/games/${gameId}/art-candidates?kind=${kind}${sgdbId ? `&sgdb_id=${sgdbId}` : ''}`);
		} catch (e) {
			items = [];
			error = e instanceof Error ? e.message : String(e);
		}
	}
	$effect(() => {
		if (open) {
			kind;
			sgdbId;
			load();
		}
	});
	$effect(() => {
		if (open && !query) query = title;
	});

	async function search() {
		games = (await attempt(() => api.get(`/art/search?q=${encodeURIComponent(query)}`))) ?? [];
	}
	async function choose(c: ArtCandidate) {
		busy = true;
		chosen = c.url;
		if (await attempt(() => api.post(`/games/${gameId}/art/${kind}`, { url: c.url }), 'Artwork updated')) {
			// Bust the browser cache of the art URL.
			window.dispatchEvent(new CustomEvent('bonfire:art', { detail: gameId }));
		}
		busy = false;
	}
	async function upload(e: Event) {
		const f = (e.currentTarget as HTMLInputElement).files?.[0];
		if (!f) return;
		busy = true;
		const res = await fetch(`/api/v1/games/${gameId}/art/${kind}`, { method: 'PUT', headers: { 'x-bonfire': '1' }, body: f });
		busy = false;
		if (res.ok) {
			toasts.push('Artwork updated', 'success');
			window.dispatchEvent(new CustomEvent('bonfire:art', { detail: gameId }));
		} else {
			toasts.push((await res.json().catch(() => null))?.error ?? 'Upload failed', 'error');
		}
	}
</script>

<Modal bind:open title="Artwork for {title}" wide>
	<div class="mb-4 flex flex-wrap items-center gap-2">
		{#each kinds as k (k.id)}
			<button class="chip px-3 py-1 text-xs {kind === k.id ? 'border-ember-600 bg-ember-600/15 text-ember-200' : 'border-ash-700 text-ash-300'}" onclick={() => (kind = k.id)}>{k.label}</button>
		{/each}
		<span class="flex-1"></span>
		<label class="btn-secondary btn-sm cursor-pointer"><ImageUp size={13} /> Your own image<input type="file" accept="image/png,image/jpeg,image/webp" class="hidden" onchange={upload} /></label>
	</div>
	<form class="mb-3 flex gap-2" onsubmit={(e) => { e.preventDefault(); search(); }}>
		<input class="input" placeholder="Wrong game? Search SteamGridDB" bind:value={query} />
		<button class="btn-secondary"><Search size={14} /></button>
	</form>
	{#if games.length}
		<div class="mb-4 flex flex-wrap gap-1.5">
			{#each games.slice(0, 8) as gm (gm.id)}
				<button class="chip px-2.5 py-1 text-xs {sgdbId === gm.id ? 'border-ember-600 bg-ember-600/15' : 'border-ash-700'}" onclick={() => (sgdbId = gm.id)}>
					{gm.name}{gm.release_date ? ` (${new Date(gm.release_date * 1000).getFullYear()})` : ''}
				</button>
			{/each}
		</div>
	{/if}
	{#if error}<p class="mb-3 rounded-lg border border-amber-900/60 bg-amber-950/30 px-3 py-2 text-sm text-amber-200">{error}</p>{/if}
	{#if items === null}
		<div class="grid grid-cols-3 gap-3 md:grid-cols-4">{#each Array(8) as _}<div class="skeleton {kind === 'grid' ? 'aspect-[2/3]' : 'aspect-video'}"></div>{/each}</div>
	{:else if items.length === 0}
		<p class="py-8 text-center text-sm text-ash-400">No images found{sgdbId ? ' for that game' : ''}. Search for the game above, or use your own image.</p>
	{:else}
		<div class="grid max-h-[55vh] grid-cols-3 gap-3 overflow-y-auto pr-1 md:grid-cols-4">
			{#each items as c (c.url)}
				<button class="group relative overflow-hidden rounded-lg border bg-ash-950 transition hover:scale-[1.02] {chosen === c.url ? 'border-ember-500 ring-2 ring-ember-500/40' : 'border-ash-800'}" disabled={busy} onclick={() => choose(c)}>
					<img src={c.thumb} alt="" loading="lazy" class="w-full {kind === 'grid' ? 'aspect-[2/3]' : kind === 'hero' ? 'aspect-[96/31]' : 'aspect-video'} {kind === 'logo' || kind === 'icon' ? 'object-contain p-2' : 'object-cover'}" />
					<span class="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/80 px-2 py-1 text-left text-[10px] text-ash-200 opacity-0 transition group-hover:opacity-100">
						{c.source === 'steam' ? 'Steam' : c.author || 'SteamGridDB'}{c.style ? ` · ${c.style}` : ''}{c.width ? ` · ${c.width}×${c.height}` : ''}
					</span>
					{#if chosen === c.url}
						<span class="absolute top-1.5 right-1.5 rounded-full bg-ember-500 p-1 text-ash-950">{#if busy}<LoaderCircle size={12} class="animate-spin" />{:else}<Check size={12} />{/if}</span>
					{/if}
				</button>
			{/each}
		</div>
	{/if}
</Modal>
