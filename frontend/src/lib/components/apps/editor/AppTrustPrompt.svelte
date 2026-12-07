<script lang="ts">
	import { Button } from '$lib/components/common'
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
			<ShieldAlert size={20} class="text-primary" />
			<div class="text-lg font-semibold">Open this app with your Windmill access?</div>
		</div>
		<p class="text-sm text-secondary">
			This app's code runs in your browser with your session, so it can do anything you can do in
			this workspace. Its current version was deployed by <span class="font-medium text-primary"
				>{deployedBy}</span
			>. Continue if you trust them.
		</p>
		<p class="text-xs text-tertiary">
			Opened isolated, the app cannot act as you, and features that need your session may not work.
			You will be asked again next time.
		</p>
		{#if editHref}
			<p class="text-xs text-tertiary">
				You can edit this app. Turn on Sandbox isolation in its <a href={editHref} class="underline"
					>settings</a
				> and it opens isolated for everyone, without this prompt.
			</p>
		{/if}
		<div class="flex items-center justify-end gap-2 pt-2">
			<Button variant="default" onclick={onIsolate}>Open isolated</Button>
			<Button variant="accent" onclick={onContinue}>Continue</Button>
		</div>
	</div>
</div>
