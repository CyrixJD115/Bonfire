<script lang="ts">
	import type { Snippet } from 'svelte';
	import { X } from '@lucide/svelte';
	import { fade, scale } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	let {
		open = $bindable(false),
		title,
		wide = false,
		children,
		footer
	}: { open?: boolean; title: string; wide?: boolean; children: Snippet; footer?: Snippet } = $props();
	function onkey(e: KeyboardEvent) {
		if (e.key === 'Escape') open = false;
	}
</script>

<svelte:window onkeydown={open ? onkey : undefined} />

{#if open}
	<div transition:fade={{ duration: 150 }} class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm" role="presentation" onclick={(e) => e.target === e.currentTarget && (open = false)}>
		<div transition:scale={{ start: 0.96, duration: 180, easing: cubicOut }} class="card flex max-h-[90vh] w-full flex-col {wide ? 'max-w-3xl' : 'max-w-lg'} bg-ash-900" role="dialog" aria-modal="true" aria-label={title}>
			<div class="flex items-center justify-between border-b border-ash-800 px-5 py-3.5">
				<h2 class="font-semibold">{title}</h2>
				<button class="btn-ghost btn-sm" onclick={() => (open = false)} aria-label="Close"><X size={16} /></button>
			</div>
			<div class="overflow-y-auto px-5 py-4">{@render children()}</div>
			{#if footer}
				<div class="flex justify-end gap-2 border-t border-ash-800 px-5 py-3">{@render footer()}</div>
			{/if}
		</div>
	</div>
{/if}
