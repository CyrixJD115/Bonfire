<!-- Save size over time (original and stored), as a small area chart. -->
<script lang="ts">
	import { bytes } from '#lib/format.ts';

	let { points }: { points: { at: string; original: number; stored: number }[] } = $props();
	const W = 640;
	const H = 150;
	const P = 6;
	let hover = $state<number | null>(null);

	const xs = $derived(points.map((p) => new Date(p.at).getTime()));
	const max = $derived(Math.max(1, ...points.map((p) => p.original)));
	const x = (i: number) => {
		const [a, b] = [Math.min(...xs), Math.max(...xs)];
		return b === a ? W / 2 : P + ((xs[i] - a) / (b - a)) * (W - 2 * P);
	};
	const y = (v: number) => H - P - (v / max) * (H - 2 * P);
	const line = (key: 'original' | 'stored') => points.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(p[key]).toFixed(1)}`).join(' ');
	const area = (key: 'original' | 'stored') => `${line(key)} L${x(points.length - 1)},${H - P} L${x(0)},${H - P} Z`;

	function move(e: PointerEvent) {
		const r = (e.currentTarget as SVGElement).getBoundingClientRect();
		const px = ((e.clientX - r.left) / r.width) * W;
		let best = 0;
		points.forEach((_, i) => {
			if (Math.abs(x(i) - px) < Math.abs(x(best) - px)) best = i;
		});
		hover = best;
	}
</script>

{#if points.length < 2}
	<p class="py-6 text-center text-sm text-ash-500">The chart appears after a couple of backups.</p>
{:else}
	<div class="relative">
		<svg viewBox="0 0 {W} {H}" class="h-40 w-full" role="img" aria-label="Save size over time" onpointermove={move} onpointerleave={() => (hover = null)}>
			<defs>
				<linearGradient id="sz-o" x1="0" x2="0" y1="0" y2="1">
					<stop offset="0" stop-color="var(--color-ember-500)" stop-opacity="0.35" />
					<stop offset="1" stop-color="var(--color-ember-500)" stop-opacity="0" />
				</linearGradient>
			</defs>
			{#each [0.25, 0.5, 0.75] as f}
				<line x1={P} x2={W - P} y1={y(max * f)} y2={y(max * f)} stroke="var(--color-ash-800)" stroke-dasharray="3 4" />
			{/each}
			<path d={area('original')} fill="url(#sz-o)" />
			<path d={line('original')} fill="none" stroke="var(--color-ember-500)" stroke-width="2" stroke-linejoin="round" />
			<path d={line('stored')} fill="none" stroke="var(--color-ash-400)" stroke-width="1.5" stroke-dasharray="4 3" />
			{#if hover !== null}
				<line x1={x(hover)} x2={x(hover)} y1={P} y2={H - P} stroke="var(--color-ash-600)" />
				<circle cx={x(hover)} cy={y(points[hover].original)} r="4" fill="var(--color-ember-500)" />
			{/if}
		</svg>
		{#if hover !== null}
			<div class="pointer-events-none absolute top-0 rounded-md border border-ash-700 bg-ash-900 px-2 py-1 text-xs shadow-lg" style="left: min(calc({(x(hover) / W) * 100}% + 8px), calc(100% - 11rem))">
				<p class="text-ash-400">{new Date(points[hover].at).toLocaleString()}</p>
				<p>{bytes(points[hover].original)} saves · {bytes(points[hover].stored)} stored</p>
			</div>
		{/if}
		<div class="mt-1 flex gap-4 text-[11px] text-ash-500">
			<span class="flex items-center gap-1.5"><span class="h-0.5 w-4 bg-ember-500"></span>Save size</span>
			<span class="flex items-center gap-1.5"><span class="h-0.5 w-4 border-t border-dashed border-ash-400"></span>Stored (compressed)</span>
		</div>
	</div>
{/if}
