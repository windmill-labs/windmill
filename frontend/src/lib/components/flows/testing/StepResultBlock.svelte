<!--
@component
One step execution with its result, logs and received inputs.
-->
<script lang="ts">
	import type { Snippet } from 'svelte'
	import { ExternalLink, Loader2 } from 'lucide-svelte'
	import { resultLabel } from '$lib/components/runs/resultLabel'
	import FlowJobResult from '$lib/components/FlowJobResult.svelte'
	import { Badge, Button } from '$lib/components/common'
	import type { GraphModuleState } from '$lib/components/graph'
	import RunInputs from '$lib/components/runs/RunInputs.svelte'
	import type { InputSchema } from '$lib/components/runs/inputFields'
	import ModuleStatus from '$lib/components/ModuleStatus.svelte'
	import Section from '$lib/components/Section.svelte'
	import { formatAutoDuration } from '$lib/components/runs/durationAxis'
	import { runPageHref } from '$lib/itemPath'

	type StepStatus = Pick<
		GraphModuleState,
		| 'type'
		| 'skipped'
		| 'scheduled_for'
		| 'waiting_reason'
		| 'concurrency_key'
		| 'held_since'
		| 'approval_wait'
	>

	interface Props {
		/** Where the result comes from. */
		label: string
		tool?: boolean
		/** Folded to its head line. Without `onCollapse` the block does not fold. */
		collapsed?: boolean
		onCollapse?: (collapsed: boolean) => void
		/** After the label: what names the result, such as the run's tag or the time of a test. */
		head?: Snippet
		/** How the step ended, or where it stands. Absent for a step that has nothing to report. */
		status?: StepStatus | { type: 'Canceled' }
		/** After the status: marks on the result, such as the step having changed since. */
		marks?: Snippet
		durationMs?: number
		jobId?: string
		workspace?: string
		/** Under the head line: why there is nothing to read, or what to know before reading. */
		note?: string
		/** Everything the step received. */
		args?: unknown
		source?: Pick<GraphModuleState, 'job_kind' | 'script_hash'>
		schema?: InputSchema
		fallbackOrder?: string[]
		/** False for a result that came with no input, such as a pin the run returned. */
		showArgs?: boolean
		/** The result and the logs. Absent when the step produced neither. */
		output?: {
			result: unknown
			resultStream?: string
			logs?: string
			tag?: string
			loading: boolean
			waitingForExecutor?: boolean
		}
		actions?: Snippet
		children?: Snippet
		/** An offer to fix the step, for a result that is an error. */
		copilotFix?: Snippet<[{ jobId: string | undefined; result: unknown }]>
	}

	let {
		label,
		tool = false,
		collapsed = false,
		onCollapse = undefined,
		head,
		status,
		marks,
		durationMs,
		jobId,
		workspace,
		note,
		args,
		source,
		schema,
		fallbackOrder,
		showArgs = true,
		output,
		actions,
		children,
		copilotFix
	}: Props = $props()

	let failed = $derived(status?.type === 'Failure')
</script>

{#snippet fix()}
	{@render copilotFix?.({ jobId, result: output?.result })}
{/snippet}

<Section
	small
	compact
	collapsable={onCollapse !== undefined}
	{label}
	headerClass="min-w-0 flex-1 flex-wrap gap-1 font-normal text-primary [overflow-wrap:anywhere]"
	bind:collapsed={() => collapsed && onCollapse !== undefined, (v) => onCollapse?.(v)}
>
	{#snippet header()}
		{@render head?.()}
		{#if status?.type === 'InProgress'}
			<span class="flex items-center gap-1 text-xs font-normal text-primary">
				<Loader2 size={12} class="motion-safe:animate-spin" />
				Running
			</span>
		{:else if status?.type === 'Canceled'}
			<Badge small color="gray">Canceled</Badge>
		{:else if status}
			<span class="font-normal">
				<ModuleStatus
					type={status.type}
					scheduled_for={status.scheduled_for}
					waiting_reason={status.waiting_reason}
					concurrency_key={status.concurrency_key}
					held_since={status.held_since}
					approval_wait={status.approval_wait}
					skipped={status.skipped}
				/>
			</span>
		{/if}
		{@render marks?.()}
		{@const href = jobId && workspace && runPageHref(jobId, workspace)}
		{#if href}
			<Button
				unifiedSize="2xs"
				variant="subtle"
				btnClasses="min-h-6 gap-1 px-1"
				endIcon={{ icon: ExternalLink }}
				rel="noreferrer"
				target="_blank"
				{href}
				title="Open job {jobId} in a new tab"
			>
				{#if durationMs != undefined}{formatAutoDuration(durationMs)}{/if}
				<span class="sr-only">Open job {jobId} in a new tab</span>
			</Button>
		{:else if durationMs != undefined}
			<span class="font-normal text-secondary">{formatAutoDuration(durationMs)}</span>
		{/if}
	{/snippet}
	{#snippet action()}
		<div class="flex shrink-0 items-center gap-1">
			{@render actions?.()}
		</div>
	{/snippet}
	<div class="flex flex-col gap-3 pt-2">
		{#if note}
			<p class="text-xs text-secondary">{note}</p>
		{/if}
		{@render children?.()}
		{#if output}
			<div>
				<FlowJobResult
					label={resultLabel(tool ? 'Tool' : 'Step', status?.type)}
					workspaceId={workspace}
					{jobId}
					runKey={jobId}
					result={output.result}
					result_stream={output.resultStream}
					logs={output.logs}
					tag={output.tag}
					loading={output.loading}
					waitingForExecutor={output.waitingForExecutor ?? false}
					col
					ownHeight
					copilot_fix={failed && copilotFix ? fix : undefined}
				/>
			</div>
			{#if showArgs}
				<RunInputs
					scope={tool ? 'Tool' : 'Step'}
					id={jobId}
					{workspace}
					{args}
					{source}
					{schema}
					{fallbackOrder}
					compact
				/>
			{/if}
		{/if}
	</div>
</Section>
