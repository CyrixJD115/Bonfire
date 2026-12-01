<script lang="ts">
	import { toasts } from '#lib/live.svelte.ts';
	import { CircleCheck, CircleX, Info, TriangleAlert, X } from '@lucide/svelte';
	const icon = { success: CircleCheck, error: CircleX, warning: TriangleAlert, info: Info };
	const color = { success: 'text-emerald-400', error: 'text-red-400', warning: 'text-amber-400', info: 'text-sky-400' };
</script>

<div class="pointer-events-none fixed right-4 bottom-4 z-[60] flex w-96 max-w-[calc(100vw-2rem)] flex-col gap-2">
	{#each toasts.items as t (t.id)}
		{@const Icon = icon[t.kind]}
		<div class="card pointer-events-auto flex items-start gap-3 bg-ash-850 px-4 py-3 text-sm shadow-xl">
			<Icon size={18} class="mt-0.5 shrink-0 {color[t.kind]}" />
			<p class="min-w-0 flex-1 break-words">{t.text}</p>
			<button class="text-ash-500 hover:text-ash-200" onclick={() => toasts.dismiss(t.id)} aria-label="Dismiss"><X size={14} /></button>
		</div>
	{/each}
</div>
