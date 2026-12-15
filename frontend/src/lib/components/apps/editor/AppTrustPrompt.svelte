<script lang="ts">
	import { Alert, Button } from '$lib/components/common'
	import { ExternalLink, ShieldAlert } from 'lucide-svelte'
	import { SANDBOX_ISSUE_URL } from '../appTrust'

	let {
		deployedBy,
		deployedByViewer = false,
		onEdit,
		onContinue,
		onIsolate
	}: {
		/** Username that deployed the live version. */
		deployedBy: string
		/** The version is attributed to the viewer: the answer holds for this version only. */
		deployedByViewer?: boolean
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
				{#if deployedByViewer}
					This app isn't isolated, so it can act as you. Its current version was deployed under your
					name. Continue if you deployed it: you'll be asked again after its next deploy.
				{:else}
					This app isn't isolated, so it can act as you. Its current version was deployed by <span
						class="font-medium text-primary">{deployedBy}</span
					>. Continue if you trust them: you won't be asked again about what they deploy here.
				{/if}
			</p>
			{#if onIsolate}
				<p class="text-xs text-tertiary">
					Isolated, it can't act as you, but some parts may not work.
				</p>
			{/if}
		</div>
		<Alert
			type="info"
			size="xs"
			title={onEdit
				? 'Turn on Sandbox isolation to stop this prompt'
				: "Ask the app's author to turn on Sandbox isolation"}
			actions={onEdit
				? [{ label: 'Edit app', onClick: onEdit, startIcon: { icon: ExternalLink } }]
				: []}
		>
			With Sandbox isolation on in the app's settings, everyone opens it isolated and nobody is
			asked this again. If something in the app stops working once sandboxed,
			<a href={SANDBOX_ISSUE_URL} target="_blank" rel="noopener noreferrer" class="underline"
				>report it as a GitHub issue</a
			>.
		</Alert>
		<div class="flex items-center justify-end gap-2 pt-2">
			{#if onIsolate}
				<Button variant="default" onclick={onIsolate}>Open isolated</Button>
			{/if}
			<Button variant="accent" onclick={onContinue}>Continue</Button>
		</div>
	</div>
</div>
