<script lang="ts">
	let { size = 28, animated = false }: { size?: number; animated?: boolean } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 64 64" aria-hidden="true" class={animated ? 'animate-flicker origin-bottom' : ''}>
	<defs>
		<linearGradient id="bf-flame" x1="0" y1="1" x2="0" y2="0">
			<stop offset="0" stop-color="var(--color-ember-600)" />
			<stop offset=".6" stop-color="var(--color-ember-500)" />
			<stop offset="1" stop-color="var(--color-ember-200)" />
		</linearGradient>
	</defs>
	<path fill="url(#bf-flame)" d="M32 4c3 9-6 13-6 22 0 4 2 7 5 8-1-5 3-9 6-12 1 6 7 9 7 17a14 14 0 0 1-28 0c0-12 13-17 16-35z" />
	<path fill="var(--color-ash-600)" d="M14 48l36 6-2 3-36-6zM50 48 14 54l2 3 36-6z" />
</svg>
