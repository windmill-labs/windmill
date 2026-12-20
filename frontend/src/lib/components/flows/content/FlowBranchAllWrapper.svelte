<script lang="ts">
	import Toggle from '$lib/components/Toggle.svelte'
	import type { FlowModule } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'

	interface Props {
		noEditor: boolean
		branch: {
			summary?: string
			skip_failure?: boolean
			modules: Array<FlowModule>
		}
	}

	let { noEditor, branch }: Props = $props()
</script>

<div class="h-full flex flex-col">
	<FlowCard {noEditor} editableTitle title="Branch name" bind:summary={branch.summary}>
		<div class="p-4">
			<div class="mb-2 text-xs font-semibold text-emphasis">Skip failures</div>
			<Toggle
				bind:checked={
					() => branch.skip_failure ?? false, (checked) => (branch.skip_failure = checked)
				}
			/>
		</div>
	</FlowCard>
</div>
