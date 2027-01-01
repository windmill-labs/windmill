<script lang="ts">
	import { Badge } from '$lib/components/common'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { CircleAlert } from 'lucide-svelte'
	import { gitModelPushes, gitModelState, unsavedPushOf } from './gitModel.svelte'

	interface Props {
		workspace: string | undefined
		path: string | undefined
	}

	let { workspace, path }: Props = $props()

	const inFork = $derived(!!gitModelState(workspace)?.fork)
	const unsaved = $derived(inFork ? unsavedPushOf(gitModelPushes(workspace), path) : undefined)
</script>

{#if unsaved}
	<Tooltip class="inline-flex items-center">
		<span data-testid="git-save-mark">
			<Badge color="red" small icon={{ icon: CircleAlert, position: 'left' }}>
				Not saved to Git
			</Badge>
		</span>
		{#snippet text()}
			{unsaved?.error ?? 'This deploy could not be saved to Git.'} The last deploy is kept in this fork;
			retry from the bar at the top.
		{/snippet}
	</Tooltip>
{/if}
