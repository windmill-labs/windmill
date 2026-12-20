<script lang="ts">
	import type { FlowModule } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'

	import BranchPredicateEditor from './BranchPredicateEditor.svelte'

	interface Props {
		branch: {
			summary?: string
			expr: string
			modules: Array<FlowModule>
		}
		parentModule: FlowModule
		previousModule: FlowModule | undefined
		noEditor: boolean
		enableAi?: boolean
	}

	let { branch, parentModule, previousModule, noEditor, enableAi = false }: Props = $props()
</script>

<div class="h-full flex flex-col">
	<FlowCard {noEditor} editableTitle title="Branch name" bind:summary={branch.summary}>
		<div
			class="flex h-full min-h-0 flex-col gap-2 overflow-auto p-4"
			style="scrollbar-gutter: stable"
		>
			<BranchPredicateEditor {branch} {parentModule} {previousModule} {enableAi} />
			<p class="text-xs text-secondary"
				>Only the first matching branch runs. If none match, the flow takes “Otherwise”.</p
			>
		</div>
	</FlowCard>
</div>
