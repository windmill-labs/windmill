<script lang="ts">
	import { onMount } from 'svelte'
	import { useFocusTrap } from '@melt-ui/svelte/internal/actions'
	import { ChevronLeft, Plus } from 'lucide-svelte'
	import { Button, Drawer, DrawerContent, Skeleton } from '$lib/components/common'
	import type { LoadedRunnableSchema } from '../apps/editor/settingsPanel/mainInput/runnableSelectorUtils'
	import FlowGraphViewer, { type FlowStepSelection } from '$lib/components/FlowGraphViewer.svelte'
	import { loadHubFlowPreview } from '$lib/hub'
	import { usePromise } from '$lib/svelte5Utils.svelte'

	let {
		id,
		summary,
		back,
		onAdd
	}: {
		id: number
		summary: string
		back: () => void
		onAdd: (flow: LoadedRunnableSchema & { path: string }) => void
	} = $props()

	const preview = usePromise(() => loadHubFlowPreview(id))
	let backButton = $state<Button>()
	let expanded = $state(false)
	let selection = $state<FlowStepSelection>({})

	onMount(() => backButton?.focus())
</script>

<div data-flow-expanded={expanded || undefined} class="flex shrink-0 items-center gap-2 pr-1">
	<Button
		bind:this={backButton}
		variant="subtle"
		unifiedSize="sm"
		iconOnly
		startIcon={{ icon: ChevronLeft }}
		aria-label="Back to results"
		title="Back to results"
		onClick={back}
	/>
	<span class="line-clamp-3 text-sm text-primary" title={summary}>{summary}</span>
</div>
{#if preview.status === 'loading'}
	<div class="grow center-center" role="status">
		<span class="sr-only">Loading flow preview</span>
		<Skeleton layout={[[40]]} />
	</div>
{:else if preview.value}
	{@const flow = preview.value}
	<div class="min-h-0 flex-1 overflow-hidden rounded-md">
		<FlowGraphViewer
			{flow}
			noSide
			noBorder
			minHeight={0}
			fillAvailableHeight
			capToAvailableHeight
			provideTriggerContext
			onExpand={(step) => {
				selection = step
				expanded = true
			}}
		/>
	</div>
	<div class="flex justify-end pt-1">
		<Button variant="accent" unifiedSize="sm" startIcon={{ icon: Plus }} onClick={() => onAdd(flow)}
			>Add to backend</Button
		>
	</div>
	<Drawer name="hub-flow-preview" bind:open={expanded} size="1200px">
		<div class="h-full" use:useFocusTrap={{ returnFocusOnDeactivate: true }}>
			<DrawerContent
				title={summary}
				noPadding
				overflow_y={false}
				on:close={() => (expanded = false)}
			>
				<FlowGraphViewer
					{flow}
					{...selection}
					closableDetails
					noBorder
					minHeight={0}
					fillAvailableHeight
					capToAvailableHeight
					provideTriggerContext
				/>
			</DrawerContent>
		</div>
	</Drawer>
{:else}
	<div class="flex flex-col grow items-center justify-center gap-2">
		<span class="text-sm text-secondary" role="status">Couldn’t load this flow.</span>
		<Button variant="default" unifiedSize="sm" onClick={preview.refresh}>Try again</Button>
	</div>
{/if}
