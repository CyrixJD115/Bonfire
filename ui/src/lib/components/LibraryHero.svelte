<script lang="ts">
	import type { Game } from '#lib/api.ts';
	import { live, backUp } from '#lib/live.svelte.ts';
	import { ago, launcherLabel } from '#lib/format.ts';
	import GameArt from './GameArt.svelte';
	import ArtPicker from './ArtPicker.svelte';
	import { ChevronLeft, ChevronRight, Image, ShieldCheck } from '@lucide/svelte';

	let { games }: { games: Game[] } = $props();
	let selected = $state<number>();
	let editing = $state(false);
	const featured = $derived(games.find((g) => g.id === selected)
		?? games.find((g) => live.status.running_games.includes(g.id))
		?? games.find((g) => g.artwork?.includes('hero'))
		?? games[0]);
	const index = $derived(games.indexOf(featured));
	function move(delta: number) {
		selected = games[(index + delta + games.length) % games.length].id;
	}
</script>

{#if featured}
	{@const g = featured}
	<section aria-label="Featured game" class="relative isolate flex min-h-64 items-center overflow-hidden rounded-xl border border-ash-700/60 bg-ash-900 text-white shadow-lg">
		{#key g.id}
			{#if g.artwork?.includes('hero')}
				<GameArt id={g.id} title={g.title} kind="hero" has class="absolute inset-0 -z-20 size-full object-[60%_40%]" />
			{:else}
				<GameArt id={g.id} title={g.title} has={g.has_art} class="absolute inset-0 -z-20 size-full scale-125 blur-2xl" />
			{/if}
			<div class="absolute inset-0 -z-10 bg-[linear-gradient(90deg,#081321f5,rgba(8,19,33,.65)_36%,transparent_83%),linear-gradient(0deg,#081321bb,transparent_50%)]"></div>
			<div class="flex w-full items-center gap-6 p-6">
				<a href="/library/{g.id}" class="hidden shrink-0 lg:block" aria-label="Open {g.title}">
					<GameArt id={g.id} title={g.title} has={g.has_art} class="h-48 w-32 rounded-md border border-white/15 shadow-2xl" />
				</a>
				<div class="min-w-0 flex-1 space-y-3">
					<div class="flex items-center gap-2 text-[11px] font-semibold tracking-widest text-sky-200 uppercase">
						<GameArt id={g.id} title={g.title} kind="icon" has={g.artwork?.includes('icon')} class="size-6 rounded" />
						{launcherLabel[g.launcher] ?? g.launcher}
						{#if live.status.running_games.includes(g.id)}<span class="text-emerald-300"> · Playing</span>{/if}
					</div>
					{#if g.artwork?.includes('logo')}
						<GameArt id={g.id} title={g.title} kind="logo" has class="h-[74px] w-72 max-w-full object-left drop-shadow-[0_1px_6px_black]" />
					{/if}
					<div class="drop-shadow-[0_1px_3px_black]">
						<a href="/library/{g.id}" class="block max-w-[85%] truncate font-semibold hover:underline {g.artwork?.includes('logo') ? 'text-base' : 'text-3xl'}">{g.title}</a>
						<p class="text-xs text-slate-300">{g.last_backup_at ? `Last backup ${ago(g.last_backup_at)}` : 'No backup yet'} · {g.save_files} save {g.save_files === 1 ? 'file' : 'files'}</p>
					</div>
					<div class="flex flex-wrap gap-2 pr-16">
						{#if g.save_count}
							<button class="btn-primary btn-sm" disabled={live.status.backing_up.includes(g.id)} onclick={() => backUp(g.id)}><ShieldCheck size={14} /> Back up now</button>
						{:else}
							<a class="btn-primary btn-sm" href="/library/{g.id}">Save locations</a>
						{/if}
						<button class="btn-sm btn border border-white/25 bg-black/40 text-white hover:bg-black/70" onclick={() => { selected = g.id; editing = true; }}><Image size={14} /> Edit artwork</button>
					</div>
				</div>
			</div>
		{/key}
		{#if games.length > 1}
			<div class="absolute right-3 bottom-4 flex items-center gap-1">
				<button class="rounded-md bg-black/60 p-1.5 hover:bg-black/90" aria-label="Previous game" onclick={() => move(-1)}><ChevronLeft size={17}/></button>
				<button class="rounded-md bg-black/60 p-1.5 hover:bg-black/90" aria-label="Next game" onclick={() => move(1)}><ChevronRight size={17}/></button>
			</div>
		{/if}
	</section>
	<ArtPicker bind:open={editing} gameId={g.id} title={g.title} artwork={g.artwork} />
{/if}
