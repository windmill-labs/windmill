<script lang="ts">
	import { Loader2 } from 'lucide-svelte'
	import type { OpenFlow } from '$lib/gen'
	import { untrack } from 'svelte'
	import YAML from 'yaml'
	import { Alert } from './common'
	import { computeFlowGraphDiff } from './flows/flowDiff'
	import { removeEmptyStepMetadata } from './flows/flowDeploymentDiff'
	import Tabs from './common/tabs/Tabs.svelte'
	import Tab from './common/tabs/Tab.svelte'

	interface Props {
		beforeYaml: string
		afterYaml: string
		preferChangedView?: boolean
		/** Side-by-side vs unified. Leave undefined to let
		 * FlowGraphDiffViewer show its own user-facing toggle (matches the
		 * pre-fork-diff-drawer behavior). */
		inlineDiff?: boolean
		/** Forward Monaco's auto-inline opt-out to the YAML-mode DiffEditor. */
		disableAutoInline?: boolean
		/** Forwarded to FlowGraphDiffViewer — render an empty surface
		 * placeholder for the "before" / "after" pane when the item is
		 * added / removed. */
		beforeMissing?: boolean
		afterMissing?: boolean
	}

	let {
		beforeYaml,
		afterYaml,
		preferChangedView = false,
		inlineDiff = undefined,
		disableAutoInline = false,
		beforeMissing = false,
		afterMissing = false
	}: Props = $props()

	const emptyFlow: OpenFlow = { summary: '', value: { modules: [] } }

	function parseFlow(yaml: string, side: 'before' | 'after', missing: boolean) {
		if (missing) return { flow: emptyFlow }
		try {
			const flow = YAML.parse(yaml) as OpenFlow | null
			if (Array.isArray(flow?.value?.modules)) {
				removeEmptyStepMetadata(flow.value)
				return { flow }
			}
			return { error: `Missing steps in the ${side} flow` }
		} catch (error) {
			return {
				error: `Error parsing ${side} flow: ${error instanceof Error ? error.message : error}`
			}
		}
	}

	const before = $derived(parseFlow(beforeYaml, 'before', beforeMissing))
	const after = $derived(parseFlow(afterYaml, 'after', afterMissing))
	const graphDiff = $derived(
		before.flow && after.flow ? computeFlowGraphDiff(before.flow, after.flow) : undefined
	)
	let diffMode = $state(
		untrack(() => (preferChangedView && !graphDiff?.hasChanges ? 'yaml' : 'graph'))
	)
</script>

<div class="flex flex-col h-full min-h-[500px]">
	<Tabs bind:selected={diffMode}>
		<Tab value="graph" label="Graph" />
		<Tab value="yaml" label="YAML" />
	</Tabs>

	<div class="flex-1 min-h-0">
		{#if diffMode === 'yaml'}
			{#await import('$lib/components/DiffEditor.svelte')}
				<Loader2 class="animate-spin" />
			{:then Module}
				<Module.default
					open={true}
					automaticLayout
					className="h-full min-h-[400px]"
					defaultLang="yaml"
					defaultOriginal={beforeYaml}
					defaultModified={afterYaml}
					{inlineDiff}
					{disableAutoInline}
					readOnly
				/>
			{/await}
		{:else if before.flow && after.flow && graphDiff}
			{#await import('$lib/components/FlowGraphDiffViewer.svelte')}
				<Loader2 class="animate-spin" />
			{:then Module}
				<Module.default
					beforeFlow={before.flow}
					afterFlow={after.flow}
					beforeActions={graphDiff.beforeActions}
					{beforeMissing}
					{afterMissing}
					{inlineDiff}
				/>
			{/await}
		{:else}
			<Alert type="error" title="Parse Error">{before.error ?? after.error}</Alert>
		{/if}
	</div>
</div>
