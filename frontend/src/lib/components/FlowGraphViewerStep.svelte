<script lang="ts">
	import HighlightCode from './HighlightCode.svelte'
	import InputTransformsViewer from './InputTransformsViewer.svelte'
	import FlowModuleIcon from './flows/FlowModuleIcon.svelte'
	import type { FlowModule } from '$lib/gen'
	import { Badge } from './common'
	import { Link } from 'lucide-svelte'
	import { Highlight } from 'svelte-highlight'
	import ObjectViewer from './propertyPicker/ObjectViewer.svelte'
	import typescript from 'svelte-highlight/languages/typescript'
	import FlowPathViewer from './flows/content/FlowPathViewer.svelte'
	import SchemaViewer from './SchemaViewer.svelte'
	import { flowPathToHref, scriptPathToHref } from '$lib/scripts'
	import { cleanExpr } from '$lib/utils'
	import { hubBaseUrlStore } from '$lib/stores'

	import FlowStepCode from './flows/content/FlowStepCode.svelte'
	import { ChevronRight, ExternalLink } from 'lucide-svelte'
	import HighlightTheme from './HighlightTheme.svelte'
	import FlowGraphViewerStepHeader from './FlowGraphViewerStepHeader.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		schema?: any | undefined
		stepDetail?: FlowModule | string | undefined
		jobScriptHash?: string | undefined
		hideDefaultInputs?: boolean
		/** The app editor has its own Inputs tab for configuring values. */
		embedded?: boolean
		// The workspace the viewed flow belongs to (differs from the nav workspace in fork/session
		// editors); used to qualify resource links.
		workspace?: string
		/** Given, the step header starts with a back control that calls it. */
		onBack?: () => void
		/** For a step inside an inline-expanded subflow: path of each subflow crossed, outermost
		 * first. */
		subflowPathChain?: string[]
	}

	let {
		schema = undefined,
		stepDetail = undefined,
		jobScriptHash = undefined,
		hideDefaultInputs = false,
		embedded = false,
		workspace = undefined,
		onBack = undefined,
		subflowPathChain = undefined
	}: Props = $props()
	let ws = $derived(workspace ?? $operatingWorkspace)
	function flowHref(path: string): string {
		return path.startsWith('hub/')
			? flowPathToHref(path)
			: `/flows/get/${path}?workspace=${encodeURIComponent(ws ?? '')}`
	}
</script>

<HighlightTheme />

{#snippet pathLink(href: string, module: FlowModule, path: string)}
	<a
		rel="noreferrer"
		target="_blank"
		{href}
		class="inline-flex min-w-0 items-center gap-1.5 text-xs text-accent hover:underline"
	>
		<FlowModuleIcon {module} size={14} />
		<span class="truncate">{path}</span>
		<ExternalLink size={12} class="shrink-0" />
	</a>
{/snippet}

<div class="p-2 overflow-y-auto">
	{#if stepDetail == undefined || stepDetail === 'Input'}
		{@const selected = stepDetail === 'Input'}
		{#if selected || onBack}
			<FlowGraphViewerStepHeader stepDetail={embedded ? 'Flow schema' : 'Input'} {onBack} />
		{/if}
		{#if !selected}
			<p class="text-secondary text-xs italic px-2 py-2">Click on a step to see its details</p>
		{/if}
		{#if schema && (selected || !hideDefaultInputs)}
			{#if !selected && !onBack}
				<h3 class="mb-2 font-semibold">Flow Inputs</h3>
			{/if}
			<SchemaViewer {schema} inputsLabel={embedded ? 'Fields' : 'Inputs'} />
		{:else if selected}
			<p class="font-medium text-secondary text-center pt-4 pb-8"> No input schema </p>
		{/if}
	{:else if stepDetail == 'Result'}
		<FlowGraphViewerStepHeader {stepDetail} {onBack} />
		<p class="font-medium text-secondary text-center pt-4 pb-8"> End of the flow </p>
	{:else if typeof stepDetail != 'string' && stepDetail.value}
		<!-- A direct child of the scrolling root: a sticky row can only hold within its parent's
		     box, so wrapped with the path link below it would scroll away with that wrapper. -->
		<FlowGraphViewerStepHeader {stepDetail} {onBack} />
		{#if subflowPathChain?.length}
			<div class="flex flex-wrap items-center gap-1 pb-2 text-xs text-secondary">
				<span>In</span>
				{#each subflowPathChain as path, i (i)}
					{#if i > 0}
						<ChevronRight size={12} class="shrink-0" />
					{/if}
					<a
						class="text-accent hover:underline"
						href={flowHref(path)}
						target="_blank"
						rel="noreferrer">{path}</a
					>
				{/each}
			</div>
		{/if}
		{#if stepDetail.value.type == 'identity'}
			<p class="font-medium text-secondary text-center pt-4 pb-8">
				An identity step returns its inputs as outputs
			</p>
		{:else if stepDetail.value.type === 'rawscript' || stepDetail.value.type === 'script'}
			{@const script = stepDetail.value}
			{#snippet scriptPath()}
				{#if script.type === 'script'}
					<div class="pb-2">
						{@render pathLink(
							scriptPathToHref(script.path, $hubBaseUrlStore),
							stepDetail,
							script.path
						)}
					</div>
				{/if}
			{/snippet}
			{#snippet stepInputs()}
				<div class="text-xs">
					<h3 class="mb-1 font-semibold mt-2 text-xs text-emphasis">Step inputs</h3>
					<InputTransformsViewer inputTransforms={script.input_transforms ?? {}} />
				</div>
			{/snippet}

			{@render scriptPath()}
			{#if stepDetail.id !== 'preprocessor'}
				{@render stepInputs()}
			{/if}
			<div class="mt-6">
				<FlowStepCode {script} hash={jobScriptHash} collapseLockfile={embedded}>
					{#snippet expandedHeader()}
						{@render scriptPath()}
						{@render stepInputs()}
					{/snippet}
				</FlowStepCode>
			</div>
		{:else if stepDetail.value.type == 'aiagent'}
			<div class="text-xs">
				{#if stepDetail.value.agent}
					<div class="mb-1 flex items-center gap-1.5 text-2xs text-secondary">
						<Link size={12} class="shrink-0" />
						<span class="shrink-0">Linked to</span>
						<a
							class="truncate font-medium"
							href={`/resources?path=${stepDetail.value.agent}&workspace=${ws}`}
							title={stepDetail.value.agent}>{stepDetail.value.agent}</a
						>
					</div>
				{/if}
				<h3 class="mb-1 font-semibold mt-2 text-xs text-emphasis">Step inputs</h3>
				<InputTransformsViewer inputTransforms={stepDetail?.value?.input_transforms ?? {}} />
			</div>
		{:else if stepDetail.value.type == 'aidecision'}
			<div class="text-xs">
				<h3 class="mb-1 font-semibold mt-2 text-xs text-emphasis">Step inputs</h3>
				<InputTransformsViewer inputTransforms={stepDetail.value.input_transforms ?? {}} />
			</div>
		{:else if stepDetail.value.type == 'forloopflow'}
			<div>
				<p class="font-medium text-secondary pb-2"> Iterator expression: </p>
				{#if stepDetail.value.iterator.type == 'static'}
					<ObjectViewer json={stepDetail.value.iterator.value} />
				{:else if stepDetail.value.iterator.type == 'javascript'}
					<span class="text-xs">
						<Highlight language={typescript} code={cleanExpr(stepDetail.value.iterator.expr)} />
					</span>
				{/if}
			</div>
		{:else if stepDetail.value.type == 'whileloopflow'}
			<div>
				{#if stepDetail.stop_after_if}
					<p class="font-medium text-secondary pb-2 pt-4">Stop after if expr:: </p>
					<span class="text-xs">
						<Highlight language={typescript} code={cleanExpr(stepDetail.stop_after_if?.expr)} />
					</span>
				{/if}
			</div>
			<div>
				{#if stepDetail.stop_after_all_iters_if}
					<p class="font-medium text-secondary pb-2 pt-4">Stop after all iters if expr:: </p>
					<span class="text-xs">
						<Highlight
							language={typescript}
							code={cleanExpr(stepDetail.stop_after_all_iters_if?.expr)}
						/>
					</span>
				{/if}
			</div>
		{:else if stepDetail.value.type == 'branchall'}
			<p class="font-medium text-secondary text-center pt-4 pb-8">
				All branches will run, regardless of the inputs
			</p>
		{:else if stepDetail.value.type == 'branchone'}
			<p class="font-medium text-secondary text-center pt-4 pb-8">
				Only one branch will run based on a predicate
			</p>
			<div class="flex-col flex gap-2">
				<div class="flex flex-row gap-4 text-sm p-2">
					<Badge large={true} color="blue">Default branch</Badge>
					<p class="italic text-primary"
						>If none of the predicates' expressions evaluated in-order match, this branch is chosen</p
					>
				</div>
				{#each stepDetail.value.branches as v, i}
					<div class="flex flex-col gap-4-2 items-center">
						<div class="w-full flex gap-2 px-2 pt-4 pb-2">
							<Badge large={true} color="blue">Branch {i + 1}</Badge>
							<span>{v.summary}</span>
						</div>
						<div class="w-full border p-2">
							<HighlightCode language="frontend" code={v.expr} />
						</div>
					</div>
				{/each}
			</div>
		{:else if stepDetail.value.type == 'trycatch'}
			<p class="font-medium text-secondary text-center pt-4 pb-8">
				{stepDetail.value.catch_if
					? 'If a step in Try fails and the condition below is true, the steps in Catch run'
					: 'If a step in Try fails, the steps in Catch run'}
			</p>
			{#if stepDetail.value.catch_if}
				<div class="w-full border p-2">
					<HighlightCode language="frontend" code={stepDetail.value.catch_if} />
				</div>
			{/if}
		{:else if stepDetail.value.type == 'flow'}
			<div class="pb-2">
				{@render pathLink(flowHref(stepDetail.value.path), stepDetail, stepDetail.value.path)}
			</div>
			<FlowPathViewer noSide path={stepDetail.value.path} />
		{/if}
	{:else}
		{#if onBack}
			<FlowGraphViewerStepHeader {stepDetail} {onBack} />
		{/if}
		<p class="font-medium text-secondary text-center pt-4 pb-8">
			Step {stepDetail} selected
		</p>
	{/if}
</div>
