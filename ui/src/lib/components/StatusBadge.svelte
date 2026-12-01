<script lang="ts">
	import { statusInfo } from '#lib/format.ts';
	let { status, compact = false }: { status: string; compact?: boolean } = $props();
	const info = $derived(statusInfo[status] ?? statusInfo.no_saves);
</script>

<span class="chip {info.cls}" title={info.label}>
	<span class="size-1.5 rounded-full {info.dot}"></span>
	{#if !compact}{info.label}{/if}
</span>
