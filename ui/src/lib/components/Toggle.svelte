<script lang="ts">
	let {
		checked = $bindable(false),
		label = '',
		hint = '',
		disabled = false,
		onchange
	}: { checked?: boolean; label?: string; hint?: string; disabled?: boolean; onchange?: (v: boolean) => void } = $props();
</script>

<label class="flex cursor-pointer items-start justify-between gap-4 py-1.5 {disabled ? 'opacity-50' : ''}">
	{#if label}
		<span class="min-w-0">
			<span class="block text-sm text-ash-100">{label}</span>
			{#if hint}<span class="block text-xs text-ash-400">{hint}</span>{/if}
		</span>
	{/if}
	<button
		type="button"
		role="switch"
		aria-checked={checked}
		aria-label={label}
		{disabled}
		class="relative mt-0.5 h-5 w-9 shrink-0 rounded-full transition-colors {checked ? 'bg-ember-600' : 'bg-ash-700'}"
		onclick={() => {
			checked = !checked;
			onchange?.(checked);
		}}
	>
		<span class="absolute top-0.5 left-0.5 size-4 rounded-full bg-white shadow transition-transform {checked ? 'translate-x-4' : ''}"></span>
	</button>
</label>
