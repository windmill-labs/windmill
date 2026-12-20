<script lang="ts">
	import { getContext, type Snippet } from 'svelte'
	import FlowResultPreview from '$lib/components/graph/FlowResultPreview.svelte'
	import type { ResultPreview } from '$lib/components/graph/flowEndpointLabel'
	import { Eye } from 'lucide-svelte'
	import type { FlowModule } from '$lib/gen'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { overlayPortalTarget } from '$lib/components/common/overlayHost.svelte'
	import type { FlowEditorContext } from '../types'
	import { checkIfParentLoop } from '../utils.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { stepRunPhase } from './stepInputValues.svelte'
	import StepResultPanel from './StepResultPanel.svelte'

	let {
		mod,
		preview,
		join,
		joinLabel
	}: {
		mod: FlowModule
		preview?: ResultPreview
		join?: Snippet
		joinLabel?: string
	} = $props()

	const { modulesTestStates, flowStore, opWorkspace } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const operatingWorkspace = useOperatingWorkspace()
	const workspace = $derived(opWorkspace?.() ?? $operatingWorkspace)
	const session = getFlowTestSession()
	const portalTarget = overlayPortalTarget('#flow-editor')

	const test = $derived(modulesTestStates?.states[mod.id])
	const testJob = $derived(test?.testJob)
	const testShown = $derived(Boolean(test && (test.loading || testJob)))

	const ran = $derived(session?.moduleStates[mod.id])
	const phase = $derived(stepRunPhase(session, mod.id, ran))
	const runHasOutput = $derived(
		ran != undefined && (phase === 'ran' || phase === 'too-large' || phase === 'returned-pin')
	)

	const name = $derived(mod.summary || mod.id)
</script>

{#if testShown || runHasOutput}
	{#key testShown ? testJob?.id : ran?.job_id}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<span
			class={preview ? 'relative flex min-w-0 pr-2 pb-1 pl-1' : 'inline-flex'}
			onpointerdown={(e) => e.stopPropagation()}
			onclick={(e) => e.stopPropagation()}
			onkeydown={(e) => {
				if (e.key === 'Enter' || e.key === ' ') e.stopPropagation()
			}}
		>
			<Popover
				portal={portalTarget()}
				usePointerDownOutside
				placement="bottom-end"
				class={join
					? 'nokey group relative flex size-6 items-center justify-center rounded-full focus-visible:ring-2 focus-visible:ring-blue-300'
					: preview
						? 'nokey -mt-1 flex min-h-6 w-full min-w-0 items-center rounded-sm px-1 hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-blue-300'
						: 'nokey inline-flex h-5 items-center justify-center rounded-md bg-surface-tertiary px-1 text-secondary transition-[background-color,opacity] duration-150 hover:bg-surface-hover focus-visible:bg-surface-hover focus-visible:ring-2 focus-visible:ring-blue-300 active:opacity-80'}
				triggerAttrs={{
					'aria-label': joinLabel ?? (preview ? undefined : 'Inspect step'),
					title: joinLabel ?? (preview ? 'Inspect step result' : 'Inspect step')
				}}
				contentClasses="bg-surface w-[min(26rem,calc(100vw-2rem))] max-h-[min(28rem,calc(100vh-6rem))] overflow-auto p-3"
			>
				{#snippet trigger()}
					{#if join}
						{@render join()}
					{:else if preview}
						<FlowResultPreview {preview} />
					{:else}
						<Eye size={14} />
					{/if}
				{/snippet}
				{#snippet content()}
					<p class="mb-2 truncate text-xs font-semibold text-emphasis" title={name}>{name}</p>
					<StepResultPanel
						{mod}
						{ran}
						{workspace}
						inspection
						loopId={checkIfParentLoop(flowStore.val, mod.id)?.id}
					/>
				{/snippet}
			</Popover>
		</span>
	{/key}
{/if}
