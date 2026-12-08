<script lang="ts">
	import { goto } from '$app/navigation'
	import { Alert, Button } from '$lib/components/common'
	import { ShieldAlert } from 'lucide-svelte'

	let {
		deployedBy,
		editHref,
		onContinue,
		onIsolate
	}: {
		/** Username that deployed the live version. */
		deployedBy: string
		/** Set when the viewer can edit the app, to point them at the sandbox setting. */
		editHref?: string
		onContinue: () => void
		onIsolate: () => void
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
				This app isn't isolated, so its code runs with your Windmill session and can do anything you
				can do in this workspace. Its current version was deployed by <span
					class="font-medium text-primary">{deployedBy}</span
				>. Continue if you trust them.
			</p>
			<p class="text-xs text-tertiary">
				Isolated, it can't act as you, but parts that need your access may not work.
			</p>
		</div>
		{#if editHref}
			<Alert
				type="info"
				size="xs"
				title="Turn on Sandbox isolation"
				actions={[{ label: 'Edit app', onClick: () => goto(editHref) }]}
			>
				You can edit this app. With Sandbox isolation on in its settings, everyone opens it
				isolated, without this prompt.
			</Alert>
		{/if}
		<div class="flex items-center justify-end gap-2 pt-2">
			<Button variant="default" onclick={onIsolate}>Open isolated</Button>
			<Button variant="accent" onclick={onContinue}>Continue</Button>
		</div>
	</div>
</div>
