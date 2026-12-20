<script lang="ts">
	// Choose a game's artwork: Steam's own, SteamGridDB's candidates (any game you search
	// for when the automatic match was wrong), or your own image.
	import { api, type ArtCandidate } from '#lib/api.ts';
	import GameArt from './GameArt.svelte';
	import { attempt, live, toasts } from '#lib/live.svelte.ts';
	import Modal from './Modal.svelte';
	import { Check, ImageUp, LoaderCircle, Search } from '@lucide/svelte';

	let { open = $bindable(false), gameId, title, artwork = [] }: { open?: boolean; gameId: number; title: string; artwork?: string[] } = $props();
	type Kind = 'grid' | 'hero' | 'logo' | 'icon';
	const kinds: { id: Kind; label: string }[] = [
		{ id: 'grid', label: 'Poster' },
		{ id: 'hero', label: 'Banner' },
		{ id: 'logo', label: 'Title art' },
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

	let uploadInput: HTMLInputElement;
	let matchesRequest = 0;
	let candidatesRequest = 0;

	// Initialise once per opening. Edits, including an empty string, belong to the user.
	$effect(() => {
		if (open) {
			gameId;
			query = title;
			resetSearch();
			kind = 'grid';
		}
	});
	function resetSearch() {
		matchesRequest++;
		games = [];
		sgdbId = null;
		chosen = '';
	}
	$effect(() => {
		if (!open) return;
		const sequence = ++candidatesRequest;
		const path = `/games/${gameId}/art-candidates?kind=${kind}${sgdbId ? `&sgdb_id=${sgdbId}` : ''}`;
		items = null;
		chosen = '';
		error = '';
		api.get<ArtCandidate[]>(path).then((data) => {
			if (sequence === candidatesRequest) items = data;
		}).catch((e) => {
			if (sequence !== candidatesRequest) return;
			items = [];
			error = e instanceof Error ? e.message : String(e);
		});
		return () => { candidatesRequest++; };
	});

	async function search() {
		const text = query.trim();
		if (!text) return;
		const sequence = ++matchesRequest;
		const result = await attempt(() => api.get<typeof games>(`/art/search?q=${encodeURIComponent(text)}`));
		if (sequence === matchesRequest) games = result ?? [];
	}

	async function apply(url: string, file?: File) {
		const id = gameId;
		const path = `/games/${id}/art/${kind}`;
		busy = true;
		chosen = url;
		try {
			if (file) {
				const res = await fetch(`/api/v1${path}`, { method: 'PUT', headers: { 'x-bonfire': '1' }, body: file });
				if (!res.ok) throw new Error((await res.json().catch(() => null))?.error ?? 'Upload failed');
			} else await api.post(path, { url });
			if (!live.connected) live.artChanged(id);
			toasts.push('Artwork updated', 'success');
		} catch (e) {
			chosen = '';
			toasts.push(e instanceof Error ? e.message : String(e), 'error');
		} finally { busy = false; }
	}
	function upload(e: Event) {
		const input = e.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		if (file) apply('', file);
	}
</script>

<Modal bind:open title="Artwork for {title}" wide>
	<div class="mb-4 grid grid-cols-4 gap-2">
		{#each kinds as k (k.id)}
			<button disabled={busy} aria-pressed={kind === k.id} class="flex flex-col items-center gap-2 rounded-lg border p-2 text-xs {kind === k.id ? 'border-ember-500 bg-ember-600/15 text-ember-200' : 'border-ash-700 bg-ash-950/50 text-ash-300 hover:border-ash-400'}" onclick={() => (kind = k.id)}>
				<span class="flex h-16 w-full items-center justify-center overflow-hidden">
					{#if artwork.includes(k.id)}
						<GameArt id={gameId} {title} has kind={k.id} class="{k.id === 'grid' ? 'h-16 w-11' : k.id === 'icon' ? 'size-11' : 'size-full'} rounded" />
					{:else}
						<ImageUp aria-hidden="true" size={19} class="text-ash-500" />
					{/if}
				</span>
				{k.label}
			</button>
		{/each}
	</div>
	<form class="mb-3 flex gap-2" onsubmit={(e) => { e.preventDefault(); search(); }}>
		<input class="input" aria-label="Search SteamGridDB" type="search" placeholder="Search SteamGridDB" bind:value={query} oninput={resetSearch} />
		<button class="btn-secondary" disabled={!query.trim() || busy} aria-label="Search artwork"><Search size={14} /></button>
		<button type="button" class="btn-secondary shrink-0" disabled={busy} onclick={() => uploadInput.click()}><ImageUp size={14}/> Upload</button>
		<input type="file" bind:this={uploadInput} accept="image/png,image/jpeg,image/webp" class="hidden" onchange={upload} />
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
				<button class="group relative overflow-hidden rounded-lg border bg-ash-950 transition hover:scale-[1.02] {chosen === c.url ? 'border-ember-500 ring-2 ring-ember-500/40' : 'border-ash-800'}" disabled={busy} aria-label="Use {c.source} {kind} by {c.author || c.source}" onclick={() => apply(c.url)}>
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
