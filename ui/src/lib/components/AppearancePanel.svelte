<!-- Theme, accent, animated background and motion — previewed live, saved per user. -->
<script lang="ts">
	import { accents, backdrops, prefs, themes } from '#lib/prefs.svelte.ts';
	import Toggle from './Toggle.svelte';
	import { Check, Pipette } from '@lucide/svelte';

	const p = $derived(prefs.value);
</script>

<div class="space-y-6">
	<div>
		<p class="label">Theme</p>
		<div class="grid grid-cols-2 gap-2 sm:grid-cols-4 lg:grid-cols-7">
			{#each themes as t (t.id)}
				<button
					class="group rounded-xl border p-2 text-left transition-all hover:-translate-y-0.5 {p.theme === t.id ? 'border-ember-500 ring-2 ring-ember-500/30' : 'border-ash-700 hover:border-ash-500'}"
					onclick={() => prefs.set({ theme: t.id })}
				>
					<div class="relative mb-2 h-14 overflow-hidden rounded-lg" style="background: {t.swatch[0]}">
						<div class="absolute top-2 left-2 h-2 w-10 rounded" style="background: {t.swatch[1]}"></div>
						<div class="absolute top-6 left-2 h-2 w-6 rounded" style="background: {t.swatch[1]}"></div>
						<div class="absolute right-2 bottom-2 size-4 rounded-full" style="background: {p.accent}"></div>
						{#if p.theme === t.id}<Check size={14} class="absolute top-1.5 right-1.5 text-white drop-shadow" />{/if}
					</div>
					<p class="text-xs font-medium">{t.label}</p>
				</button>
			{/each}
		</div>
	</div>

	<div>
		<p class="label">Accent</p>
		<div class="flex flex-wrap items-center gap-2">
			{#each accents as a (a.value)}
				<button
					class="size-8 rounded-full border-2 transition-transform hover:scale-110 {p.accent === a.value ? 'scale-110 border-white' : 'border-transparent'}"
					style="background: {a.value}; box-shadow: 0 0 14px -2px {a.value}"
					title={a.label}
					aria-label={a.label}
					onclick={() => prefs.set({ accent: a.value })}
				></button>
			{/each}
			<label class="flex size-8 cursor-pointer items-center justify-center rounded-full border border-dashed border-ash-500 text-ash-400 hover:text-ash-100" title="Any colour">
				<Pipette size={14} />
				<input type="color" class="sr-only" value={p.accent} oninput={(e) => prefs.set({ accent: e.currentTarget.value })} />
			</label>
		</div>
	</div>

	<div>
		<p class="label">Background</p>
		<div class="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-6">
			{#each backdrops as b (b.id)}
				<button
					class="rounded-xl border px-3 py-2.5 text-left transition-all {p.backdrop === b.id ? 'border-ember-500 bg-ember-600/10' : 'border-ash-700 hover:border-ash-500'}"
					onclick={() => prefs.set({ backdrop: b.id })}
				>
					<p class="text-sm font-medium">{b.label}</p>
					<p class="text-[11px] text-ash-500">{b.hint}</p>
				</button>
			{/each}
		</div>
		<div class="mt-3 flex max-w-md items-center gap-3">
			<span class="text-xs text-ash-400">Intensity</span>
			<input type="range" min="0" max="100" class="flex-1 accent-[var(--accent)]" value={p.intensity} oninput={(e) => prefs.set({ intensity: Number(e.currentTarget.value) })} />
			<span class="w-8 text-right text-xs text-ash-400 tabular-nums">{p.intensity}</span>
		</div>
	</div>

	<div class="grid gap-4 md:grid-cols-3">
		<div>
			<label class="label" for="motion">Motion</label>
			<select id="motion" class="input" value={p.motion} onchange={(e) => prefs.set({ motion: e.currentTarget.value as typeof p.motion })}>
				<option value="auto">Follow the system</option>
				<option value="full">Full animations</option>
				<option value="reduce">Reduced</option>
			</select>
		</div>
		<div>
			<label class="label" for="density">Density</label>
			<select id="density" class="input" value={p.density} onchange={(e) => prefs.set({ density: e.currentTarget.value as typeof p.density })}>
				<option value="compact">Compact</option>
				<option value="normal">Normal</option>
				<option value="cozy">Cozy</option>
			</select>
		</div>
		<div class="pt-4">
			<Toggle checked={p.glass} label="Glass panels" hint="Frosted cards over the background" onchange={(v) => prefs.set({ glass: v })} />
		</div>
	</div>
	<button class="btn-ghost btn-sm" onclick={() => prefs.reset()}>Reset to defaults</button>
</div>
