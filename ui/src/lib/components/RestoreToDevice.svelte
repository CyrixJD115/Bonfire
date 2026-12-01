<script lang="ts">
	// "Restore to my device": the device picks the request up within a minute (when online),
	// takes a safety backup of its current saves and restores this one.
	import { api, type Backup, type Device } from '#lib/api.ts';
	import { attempt } from '#lib/live.svelte.ts';
	import { ago, when } from '#lib/format.ts';
	import Modal from './Modal.svelte';
	import { MonitorSmartphone, Send } from '@lucide/svelte';

	let { open = $bindable(false), backup }: { open?: boolean; backup: Backup | null } = $props();
	let devices = $state<Device[]>([]);
	let pick = $state('');
	$effect(() => {
		if (open) api.get<Device[]>('/devices').then((d) => (devices = d));
	});
	async function send() {
		if (!backup || !pick) return;
		const local = devices.find((d) => d.id === pick)?.is_local;
		if (await attempt(() => api.post(`/backups/${backup!.id}/push-restore`, { device_id: pick }), local ? 'Restored on this device' : 'Sent — the device restores it within a minute when it is online')) {
			open = false;
		}
	}
</script>

<Modal bind:open title="Restore on a device">
	{#if backup}
		<p class="mb-4 text-sm text-ash-300">{backup.game_title} · backup from {when(backup.created_at)} ({backup.device_name})</p>
		<div class="space-y-2">
			{#each devices as d (d.id)}
				<label class="flex cursor-pointer items-center gap-3 rounded-lg border px-3 py-2.5 text-sm {pick === d.id ? 'border-ember-600 bg-ember-600/10' : 'border-ash-800'}">
					<input type="radio" name="dev" value={d.id} bind:group={pick} class="accent-[var(--accent)]" />
					<MonitorSmartphone size={16} class="text-ash-400" />
					<span class="flex-1">{d.name}{d.is_local ? ' (this device)' : ''} <span class="text-xs text-ash-500">{d.platform}</span></span>
					<span class="text-xs text-ash-500">{d.is_local ? 'now' : `seen ${ago(d.last_seen_at)}`}</span>
				</label>
			{:else}
				<p class="text-sm text-ash-400">No devices yet — pair one under Devices &amp; hub.</p>
			{/each}
		</div>
		<p class="mt-3 text-xs text-ash-500">The device backs up its current saves first, so this can be undone there. Games must be closed.</p>
	{/if}
	{#snippet footer()}
		<button class="btn-ghost" onclick={() => (open = false)}>Cancel</button>
		<button class="btn-primary" disabled={!pick} onclick={send}><Send size={14} /> Restore there</button>
	{/snippet}
</Modal>
