<script lang="ts">
	import { run } from 'svelte/legacy'

	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import FlowGraphViewer, { type FlowStepSelection } from '$lib/components/FlowGraphViewer.svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import { Triggers } from '$lib/components/triggers/triggers.svelte'
	import { FlowService, type Flow, type TriggersCount } from '$lib/gen'
	import { getContext, setContext, type Snippet } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import { writable } from 'svelte/store'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props extends FlowStepSelection {
		path: string
		triggerNode?: boolean | Snippet
		noSide?: boolean
		closableDetails?: boolean
		noBorder?: boolean
		onExpand?: (selection: FlowStepSelection) => void
		fillAvailableHeight?: boolean
		capToAvailableHeight?: boolean
		minHeight?: number
		/** Explicit workspace override; takes precedence over the flow-editor
		 * `opWorkspace` context and the operating workspace. */
		workspace?: string
	}

	let { path, workspace, triggerNode = true, ...graphProps }: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(workspace ?? flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	let flow: Flow | undefined = $state(undefined)

	const triggersCount = writable<TriggersCount | undefined>(undefined)
	setContext<TriggerContext>('TriggerContext', {
		triggersCount: triggersCount,
		simplifiedPoll: writable(false),
		showCaptureHint: writable(undefined),
		triggersState: new Triggers()
	})

	async function loadFlow(path: string) {
		flow = await FlowService.getFlowByPath({ workspace: opWs!, path })
		if (triggerNode === true) {
			triggersCount.set(await FlowService.getTriggersCountOfFlow({ workspace: opWs!, path }))
		}
	}

	run(() => {
		path && loadFlow(path)
	})
</script>

<div class="flex flex-col flex-1 h-full overflow-auto">
	{#if flow}
		<FlowGraphViewer {triggerNode} {flow} {...graphProps} workspace={opWs} />
	{:else}
		<Skeleton layout={[[40]]} />
	{/if}
</div>
