<!-- A file-by-file diff of two save manifests: added, modified, removed, with size deltas. -->
<script lang="ts">
	import type { Diff } from '#lib/api.ts';
	import { bytes } from '#lib/format.ts';
	import { FileMinus, FilePen, FilePlus, CircleCheck } from '@lucide/svelte';

	let { diff, empty = 'No differences.' }: { diff: Diff; empty?: string } = $props();
	let showAll = $state(false);

	const style = {
		added: { icon: FilePlus, cls: 'text-emerald-300', bar: 'bg-emerald-500', sign: '+' },
		modified: { icon: FilePen, cls: 'text-amber-300', bar: 'bg-amber-500', sign: '~' },
		removed: { icon: FileMinus, cls: 'text-red-300', bar: 'bg-red-500', sign: '−' }
	};

	// Long absolute paths: show the part after the common folder.
	const prefix = $derived.by(() => {
		const paths = diff.changes.map((c) => c.path);
		if (paths.length < 2) return paths[0]?.slice(0, paths[0].lastIndexOf('/') + 1) ?? '';
		let p = paths[0];
		for (const x of paths) while (!x.startsWith(p)) p = p.slice(0, -1);
		return p.slice(0, p.lastIndexOf('/') + 1);
	});
	const rows = $derived(showAll ? diff.changes : diff.changes.slice(0, 40));
	const delta = $derived(diff.new_bytes - diff.old_bytes);
	const total = $derived(Math.max(1, diff.added + diff.modified + diff.removed + diff.unchanged));

	function sizeDelta(a: number | null, b: number | null): string {
		const d = (b ?? 0) - (a ?? 0);
		if (!d) return '';
		return `${d > 0 ? '+' : '−'}${bytes(Math.abs(d))}`;
	}
	function mtime(t: number | null): string {
		return t ? new Date(t * 1000).toLocaleString() : '';
	}
</script>

<div>
	<div class="flex flex-wrap items-center gap-x-5 gap-y-2 px-5 py-3 text-sm">
		<span class="text-emerald-300">+{diff.added} added</span>
		<span class="text-amber-300">~{diff.modified} modified</span>
		<span class="text-red-300">−{diff.removed} removed</span>
		<span class="text-ash-400">{diff.unchanged} unchanged{#if diff.touched}{' '}({diff.touched} rewritten with identical bytes){/if}</span>
		<span class="ml-auto font-mono text-xs {delta > 0 ? 'text-emerald-300' : delta < 0 ? 'text-red-300' : 'text-ash-500'}">
			{bytes(diff.old_bytes)} → {bytes(diff.new_bytes)}
		</span>
	</div>
	<div class="mx-5 mb-3 flex h-1.5 overflow-hidden rounded-full bg-ash-800">
		<span class="bg-emerald-500 transition-all duration-700" style="width: {(diff.added / total) * 100}%"></span>
		<span class="bg-amber-500 transition-all duration-700" style="width: {(diff.modified / total) * 100}%"></span>
		<span class="bg-red-500 transition-all duration-700" style="width: {(diff.removed / total) * 100}%"></span>
	</div>
	{#if !diff.changes.length}
		<p class="flex items-center justify-center gap-2 px-5 pb-6 pt-2 text-sm text-ash-400"><CircleCheck size={16} class="text-emerald-400" /> {empty}</p>
	{:else}
		{#if prefix}<p class="truncate px-5 pb-1 font-mono text-[11px] text-ash-500" title={prefix}>{prefix}</p>{/if}
		<ul class="stagger max-h-[28rem] overflow-y-auto border-t border-ash-800/70 font-mono text-xs">
			{#each rows as c (c.path)}
				{@const s = style[c.change]}
				{@const Icon = s.icon}
				<li class="diff-flash flex items-center gap-3 border-b border-ash-800/40 px-5 py-1.5 last:border-0" title={`${c.path}\n${mtime(c.old_mtime)} → ${mtime(c.new_mtime)}`}>
					<span class="h-4 w-0.5 rounded-full {s.bar}"></span>
					<Icon size={13} class={s.cls} />
					<span class="min-w-0 flex-1 truncate {c.change === 'removed' ? 'text-ash-500 line-through' : 'text-ash-200'}">{c.path.slice(prefix.length)}</span>
					<span class="shrink-0 text-ash-500">
						{#if c.change === 'modified'}{bytes(c.old_size)} → {bytes(c.new_size)}{:else}{bytes(c.new_size ?? c.old_size)}{/if}
					</span>
					<span class="w-16 shrink-0 text-right {(c.new_size ?? 0) >= (c.old_size ?? 0) ? 'text-emerald-400/80' : 'text-red-400/80'}">{sizeDelta(c.old_size, c.new_size)}</span>
				</li>
			{/each}
		</ul>
		{#if diff.changes.length > 40 && !showAll}
			<button class="w-full border-t border-ash-800 py-2 text-xs text-ash-400 hover:text-ash-200" onclick={() => (showAll = true)}>Show all {diff.changes.length} changes</button>
		{/if}
	{/if}
</div>
