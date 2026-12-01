<!-- SteamDB-style facts: store data from Steam's local appinfo, Steam Cloud coverage,
     ProtonDB, play time, where the save rules came from, and save size history. -->
<script lang="ts">
	import type { Game, GameInfo } from '#lib/api.ts';
	import { ago, bytes, deckLabel, duration, fromUnix, tierInfo, when } from '#lib/format.ts';
	import SizeChart from './SizeChart.svelte';
	import { Cloud, CloudOff, Copy, ExternalLink, Gamepad2, ShieldCheck } from '@lucide/svelte';
	import { toasts } from '#lib/live.svelte.ts';

	let { info, game }: { info: GameInfo | null; game: Game } = $props();
	const s = $derived(info?.steam);

	const linkNames: Record<string, string> = { steamdb: 'SteamDB', store: 'Steam Store', protondb: 'ProtonDB', pcgamingwiki: 'PCGamingWiki' };

	function copy(v: string) {
		navigator.clipboard?.writeText(v);
		toasts.push(`Copied ${v}`, 'success');
	}
</script>

{#if !info}
	<div class="grid gap-4 md:grid-cols-3">{#each [1, 2, 3] as _}<div class="skeleton h-32"></div>{/each}</div>
{:else}
	<div class="stagger grid gap-4 lg:grid-cols-3">
		<!-- Cloud coverage: the reason Bonfire exists. -->
		<section class="card p-5 lg:col-span-1">
			<p class="label">Steam Cloud</p>
			{#if info.steam_cloud === 'no'}
				<div class="flex items-start gap-3">
					<CloudOff size={28} class="shrink-0 text-red-300" />
					<div>
						<p class="font-semibold text-red-200">Not synced by Steam</p>
						<p class="text-sm text-ash-400">This game has no Steam Cloud saves. Lose this PC and the saves are gone — Bonfire's backups are their only copy.</p>
					</div>
				</div>
			{:else if info.steam_cloud === 'yes'}
				<div class="flex items-start gap-3">
					<Cloud size={28} class="shrink-0 text-sky-300" />
					<div>
						<p class="font-semibold">Synced by Steam</p>
						<p class="text-sm text-ash-400">
							{#if s?.cloud_quota}Quota {bytes(s.cloud_quota)}{#if s.cloud_max_files}, up to {s.cloud_max_files} files{/if}. {/if}Bonfire still keeps versions — Steam only keeps the latest.
						</p>
					</div>
				</div>
			{:else}
				<p class="text-sm text-ash-400">{game.launcher === 'steam' ? 'Steam has no data about this game here.' : 'Not a Steam game — no cloud saves from a store.'}</p>
			{/if}
			<div class="mt-4 flex items-center gap-2 border-t border-ash-800 pt-3 text-sm">
				<ShieldCheck size={16} class="text-emerald-300" />
				<span>{game.backup_count} Bonfire backups · {bytes(game.backups_bytes)}</span>
			</div>
		</section>

		<section class="card p-5 lg:col-span-2">
			<p class="label">Store</p>
			{#if s}
				<dl class="grid grid-cols-2 gap-x-6 gap-y-3 text-sm md:grid-cols-3">
					<div>
						<dt class="text-xs text-ash-500">App ID</dt>
						<dd class="flex items-center gap-1.5 font-mono">{s.app_id}<button class="text-ash-500 hover:text-ash-200" onclick={() => copy(String(s!.app_id))} aria-label="Copy"><Copy size={12} /></button></dd>
					</div>
					<div><dt class="text-xs text-ash-500">Type</dt><dd class="capitalize">{s.kind || '—'}</dd></div>
					<div><dt class="text-xs text-ash-500">Released</dt><dd>{s.release_date ? new Date(s.release_date * 1000).toLocaleDateString() : '—'}</dd></div>
					<div><dt class="text-xs text-ash-500">Developer</dt><dd>{s.developer || '—'}</dd></div>
					<div><dt class="text-xs text-ash-500">Publisher</dt><dd>{s.publisher || '—'}</dd></div>
					<div><dt class="text-xs text-ash-500">Platforms</dt><dd class="capitalize">{s.oslist ? s.oslist.split(',').join(', ') : '—'}</dd></div>
					<div>
						<dt class="text-xs text-ash-500">Steam Deck</dt>
						<dd class={deckLabel[s.deck_compatibility ?? 0]?.cls}>{deckLabel[s.deck_compatibility ?? 0]?.label ?? '—'}</dd>
					</div>
					<div><dt class="text-xs text-ash-500">Controller</dt><dd class="capitalize">{s.controller_support || '—'}</dd></div>
					<div>
						<dt class="text-xs text-ash-500">Reviews</dt>
						<dd>{s.review_percentage ? `${s.review_percentage}% positive` : '—'}{#if s.metacritic_score}{' '}· Metacritic {s.metacritic_score}{/if}</dd>
					</div>
				</dl>
				{#if s.genres.length}
					<div class="mt-4 flex flex-wrap gap-1.5">{#each s.genres as g (g)}<span class="chip border-ash-700 text-ash-300">{g}</span>{/each}</div>
				{/if}
			{:else}
				<p class="text-sm text-ash-400">Store details come from Steam's local app database, so they show for Steam games on a machine with Steam installed.</p>
			{/if}
		</section>

		<section class="card p-5">
			<p class="label">Play time</p>
			<div class="flex items-end gap-6">
				{#if info.playtime_minutes}
					<div>
						<p class="text-2xl font-semibold">{duration(info.playtime_minutes * 60)}</p>
						<p class="text-xs text-ash-500">on Steam{#if info.steam_last_played}, last {ago(fromUnix(info.steam_last_played))}{/if}</p>
					</div>
				{/if}
				<div>
					<p class="text-2xl font-semibold">{duration(info.bonfire_played_seconds)}</p>
					<p class="text-xs text-ash-500">seen by Bonfire</p>
				</div>
			</div>
			{#if info.sessions.length}
				<ul class="mt-4 space-y-1 text-sm">
					{#each info.sessions.slice(0, 6) as ses (ses.id)}
						<li class="flex justify-between gap-2 text-ash-300">
							<span class="flex items-center gap-1.5"><Gamepad2 size={13} class="text-ash-500" />{when(ses.started_at)}</span>
							<span class="text-ash-500">{ses.ended_at ? duration(ses.seconds) : 'playing'}</span>
						</li>
					{/each}
				</ul>
			{/if}
		</section>

		<section class="card p-5">
			<p class="label">Runs on Linux</p>
			{#if info.protondb?.tier}
				<span class="chip px-3 py-1 text-sm capitalize {tierInfo[info.protondb.tier] ?? tierInfo.pending}">{info.protondb.tier}</span>
				<p class="mt-2 text-sm text-ash-400">
					ProtonDB, {info.protondb.total ?? 0} reports{#if info.protondb.trending_tier && info.protondb.trending_tier !== info.protondb.tier}; trending {info.protondb.trending_tier}{/if}.
				</p>
			{:else}
				<p class="text-sm text-ash-400">{game.steam_app_id ? 'No ProtonDB rating (or offline).' : 'Not a Steam game.'}</p>
			{/if}
		</section>

		<section class="card p-5">
			<p class="label">Where save rules came from</p>
			<ul class="space-y-1 text-sm">
				{#each info.save_sources as src (src)}<li class="text-ash-200">• {src}</li>{:else}<li class="text-ash-400">No known save rules.</li>{/each}
			</ul>
			{#if info.manifest}
				<p class="mt-3 text-xs text-ash-500">Ludusavi entry “{info.manifest.name}” · {info.manifest.rules} rules{#if info.manifest.cloud.length}{' '}· cloud: {info.manifest.cloud.join(', ')}{/if}</p>
			{/if}
		</section>

		<section class="card p-5 lg:col-span-3">
			<div class="mb-2 flex items-center justify-between">
				<p class="label mb-0">Save size over time</p>
				{#if info.links}
					<div class="flex flex-wrap gap-2">
						{#each Object.entries(info.links) as [k, url] (k)}
							<a href={url} target="_blank" rel="noreferrer noopener" class="btn-ghost btn-sm"><ExternalLink size={12} /> {linkNames[k] ?? k}</a>
						{/each}
					</div>
				{/if}
			</div>
			<SizeChart points={info.size_history} />
		</section>
	</div>
{/if}
