<script lang="ts">
	import { Alert, Button } from '$lib/components/common'
	import { ExternalLink, ShieldAlert } from 'lucide-svelte'

	let {
		deployedBy,
		onEdit,
		onContinue,
		onIsolate
	}: {
		/** Username that deployed the live version. */
		deployedBy: string
		/** Set when the viewer can edit the app, to point them at the sandbox setting. Opens the
		 * editor beside the app (a new browser tab, or a new tab of an AI session). */
		onEdit?: () => void
		onContinue: () => void
		/** Absent where the app has no isolated render (its editors). */
		onIsolate?: () => void
	} = $props()
</script>

<div class="px-4 mt-20 max-w-xl mx-auto">
	<div class="border rounded-md p-6 bg-surface shadow-sm flex flex-col gap-4">
		<div class="flex items-center gap-2">
			<ShieldAlert size={20} class="text-yellow-500" />
			<div class="text-lg font-semibold">Open this app with your Windmill access?</div>
		</div>
		<div class="flex flex-col gap-2">
			<p class="text-sm text-secondary">
				This app isn't isolated, so it can act as you. Its current version was deployed by <span
					class="font-medium text-primary">{deployedBy}</span
				>. Continue if you trust them: you won't be asked again about what they deploy here.
			</p>
			{#if onIsolate}
				<p class="text-xs text-tertiary">
					Isolated, it can't act as you, but some parts may not work.
				</p>
			{/if}
		</div>
		{#if onEdit}
			<Alert
				type="info"
				size="xs"
				title="Turn on Sandbox isolation"
				actions={[{ label: 'Edit app', onClick: onEdit, startIcon: { icon: ExternalLink } }]}
			>
				You can edit this app. With Sandbox isolation on in its settings, everyone opens it
				isolated, without this prompt.
			</Alert>
		{/if}
		<div class="flex items-center justify-end gap-2 pt-2">
			{#if onIsolate}
				<Button variant="default" onclick={onIsolate}>Open isolated</Button>
			{/if}
			<Button variant="accent" onclick={onContinue}>Continue</Button>
		</div>
	</div>
</div>
