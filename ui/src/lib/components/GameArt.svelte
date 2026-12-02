<script lang="ts">
	import { artUrl } from '#lib/api.ts';
	let {
		id,
		title,
		has = false,
		kind = 'grid',
		class: cls = ''
	}: { id: number; title: string; has?: boolean; kind?: 'grid' | 'hero' | 'logo' | 'icon'; class?: string } = $props();
	let failed = $state(false);
	// New artwork chosen in the picker: reload it.
	let version = $state(0);
	$effect(() => {
		const on = (e: Event) => {
			if ((e as CustomEvent).detail === id) {
				version++;
				failed = false;
			}
		};
		window.addEventListener('bonfire:art', on);
		return () => window.removeEventListener('bonfire:art', on);
	});
	// A stable warm gradient per title when there is no artwork.
	const hue = $derived([...title].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 7));
	const initials = $derived(
		title
			.replace(/[^\p{L}\p{N} ]/gu, '')
			.split(/\s+/)
			.filter(Boolean)
			.slice(0, 2)
			.map((w) => w[0]?.toUpperCase())
			.join('')
	);
</script>

{#if (has || version > 0) && !failed}
	<img src="{artUrl(id, kind)}{version ? `?v=${version}` : ''}" alt="" loading="lazy" class="object-cover {cls}" onerror={() => (failed = true)} />
{:else}
	<div
		class="flex items-center justify-center overflow-hidden [container-type:size] {cls}"
		style="background: linear-gradient(150deg, hsl({hue} 35% 22%), hsl({(hue + 40) % 360} 30% 10%))"
	>
		<span class="font-bold tracking-tight text-white/70" style="font-size: min(34cqw, 28cqh)">{initials || '?'}</span>
	</div>
{/if}
