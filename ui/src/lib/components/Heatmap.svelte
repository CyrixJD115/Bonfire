<!-- Backups per day for the last 26 weeks, GitHub-style. -->
<script lang="ts">
	import type { Activity } from '#lib/api.ts';
	import { bytes } from '#lib/format.ts';

	let { days }: { days: Activity['days'] } = $props();
	const WEEKS = 26;
	const map = $derived(new Map(days.map((d) => [d.day, d])));
	const max = $derived(Math.max(1, ...days.map((d) => d.count)));
	const cells = $derived.by(() => {
		const today = new Date();
		today.setUTCHours(0, 0, 0, 0);
		const start = new Date(today);
		start.setUTCDate(start.getUTCDate() - (WEEKS * 7 - 1) - today.getUTCDay());
		const out: { day: string; count: number; bytes: number; week: number; dow: number }[] = [];
		for (let i = 0; ; i++) {
			const d = new Date(start);
			d.setUTCDate(start.getUTCDate() + i);
			if (d > today) break;
			const key = d.toISOString().slice(0, 10);
			const v = map.get(key);
			out.push({ day: key, count: v?.count ?? 0, bytes: v?.bytes ?? 0, week: Math.floor(i / 7), dow: d.getUTCDay() });
		}
		return out;
	});
	const total = $derived(days.reduce((a, d) => a + d.count, 0));
	const level = (n: number) => (n === 0 ? 0 : Math.min(4, Math.ceil((n / max) * 4)));
	const shade = ['var(--color-ash-850)', 'color-mix(in oklab, var(--accent) 30%, var(--color-ash-850))', 'color-mix(in oklab, var(--accent) 55%, var(--color-ash-850))', 'color-mix(in oklab, var(--accent) 80%, var(--color-ash-850))', 'var(--accent)'];
</script>

<div>
	<svg viewBox="0 0 {WEEKS * 13 + 13} {7 * 13}" class="w-full" role="img" aria-label="{total} backups in the last six months">
		{#each cells as c (c.day)}
			<rect x={c.week * 13} y={c.dow * 13} width="10.5" height="10.5" rx="2.5" fill={shade[level(c.count)]} style="transition: fill .4s">
				<title>{c.day}: {c.count} backup{c.count === 1 ? '' : 's'}{c.count ? ` (${bytes(c.bytes)})` : ''}</title>
			</rect>
		{/each}
	</svg>
	<div class="mt-2 flex items-center justify-between text-[11px] text-ash-500">
		<span>{total} backups in 6 months</span>
		<span class="flex items-center gap-1">Less {#each shade as s}<span class="size-2.5 rounded-sm" style="background: {s}"></span>{/each} More</span>
	</div>
</div>
