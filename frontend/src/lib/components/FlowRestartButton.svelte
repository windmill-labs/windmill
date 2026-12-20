<script lang="ts">
	import { Badge, Button, ButtonType } from './common'
	import { twMerge } from 'tailwind-merge'
	import Popover from './meltComponents/Popover.svelte'
	import { ChevronDown, Play } from 'lucide-svelte'
	import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
	import Toggle from './Toggle.svelte'
	import { FlowService, JobService, type FlowVersion } from '$lib/gen'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	import { emptyString, sendUserToast } from '$lib/utils'

	interface Props {
		jobId: string
		selectedJobStep: string
		selectedJobStepType: 'single' | 'forloop' | 'branchall' | 'parallel'
		/**
		 * For a parallel step: how many of its iterations (branches) failed in the
		 * run, when known. Rerunning only those is offered unless it is zero.
		 */
		parallelFailedCount?: number
		/** What a parallel step reruns: its loop's iterations or its branches. */
		parallelUnit?: 'iterations' | 'branches'
		restartBranchNames?: [number, string][]
		flowPath?: string
		/** The flow version ID used in this run (from job.script_hash) */
		flowVersionId?: number
		disabled?: boolean
		enterpriseOnly?: boolean
		variant?: 'default' | 'accent'
		unifiedSize?: 'xs' | 'sm' | 'md' | 'lg'
		/** `link` renders the trigger as inline text, for use inside a sentence. */
		triggerStyle?: 'button' | 'link' | 'compact'
		stepSummary?: string
		/**
		 * For nested-step restarts: path of ancestor containers from the top-level
		 * step down to the leaf. When provided, the LAST entry's step_id is the
		 * actual restart point and `selectedJobStep` (the leaf shown in the UI) is
		 * informational only — the request is built from `nestedTopStepId`,
		 * `nestedTopBranchOrIterationN` and `nestedPath`.
		 */
		nestedPath?: Array<{ step_id: string; branch_or_iteration_n?: number }>
		/** Top-level container step id (only used when nestedPath is set) */
		nestedTopStepId?: string
		/** Top-level container branch_or_iteration_n (only used when nestedPath is set) */
		nestedTopBranchOrIterationN?: number
		/**
		 * For top-level ForLoop restart: iteration index the user is currently
		 * viewing in the graph (read from `selectedForloopIndex` upstream). When
		 * provided, the popup pre-fills the iteration selector with this value.
		 */
		presetIterationN?: number
		/**
		 * Map from ForLoop step id to the number of iterations that ran in the
		 * original execution (i.e. `flow_jobs.length`). When provided for a step,
		 * the popup renders a `<select>` of `0..count-1` instead of a free-form
		 * number input — same surface as the graph's iteration tabs. Used for the
		 * SELECTED step's iteration picker when it is itself a top-level ForLoop.
		 */
		iterationCounts?: Record<string, number>
		/**
		 * Iteration counts for nested-path entries, keyed by the popup's field-key
		 * (`'top'` for the outer container, `'inner-N'` for nested ancestors).
		 * Populated by the composable so each entry uses the *correct* graph-state
		 * key (prefixed for in-subflow ancestors), avoiding collisions when the
		 * same step id appears at multiple nesting levels.
		 */
		nestedPathIterationCounts?: Record<string, number>
		/** Called when flow is restarted. If not provided, will navigate to the new run using goto (requires SvelteKit) */
		onRestart?: (
			stepId: string,
			branchOrIterationN: number,
			flowVersion?: number,
			failedOnly?: boolean,
			fromFailedStep?: boolean
		) => void
		/** Called when flow restart completes with the new job ID. Used for navigation in non-SvelteKit contexts */
		onRestartComplete?: (newJobId: string) => void
	}

	let {
		jobId,
		selectedJobStep,
		selectedJobStepType,
		parallelFailedCount = undefined,
		parallelUnit = 'iterations',
		restartBranchNames = [],
		flowPath = undefined,
		flowVersionId = undefined,
		disabled = false,
		enterpriseOnly = false,
		variant = 'default',
		unifiedSize = 'md',
		triggerStyle = 'button',
		stepSummary,
		nestedPath = undefined,
		nestedTopStepId = undefined,
		nestedTopBranchOrIterationN = undefined,
		presetIterationN = undefined,
		iterationCounts = undefined,
		nestedPathIterationCounts = undefined,
		onRestart,
		onRestartComplete
	}: Props = $props()

	const isNested = $derived((nestedPath?.length ?? 0) > 0)
	// Inline-expanded subflow steps come in as `subflow:A:B:leaf` — show only `leaf`.
	const displayStepId = $derived(
		isNested && nestedPath && nestedPath.length > 0
			? nestedPath[nestedPath.length - 1].step_id
			: selectedJobStep
	)

	const restartPoint = $derived(stepSummary || `step ${displayStepId}`)
	const restartTitle = $derived(
		`Run ${restartPoint} and the steps after it again.${enterpriseOnly ? ' Requires Enterprise Edition.' : ''}`
	)
	const triggerClass = $derived(
		twMerge(
			'inline-flex items-center gap-1 whitespace-nowrap rounded-md text-xs focus-visible:ring-2 disabled:text-disabled',
			ButtonType.VariantStyles[variant],
			ButtonType.UnifiedSizingClasses[triggerStyle === 'compact' ? 'xs' : unifiedSize],
			ButtonType.UnifiedHeightClasses[unifiedSize],
			ButtonType.UnifiedFontSizes[unifiedSize]
		)
	)

	// Sentinel value meaning "use the same version as the original run" (backend receives undefined)
	const RUN_VERSION_SENTINEL = -1

	let branchOrIterationN = $state(0)
	let rerun: 'failed' | 'all' = $state('failed')
	let fromFailedStep = $state(false)

	// Iteration inputs for nested-step restart inside one or more ForLoop ancestors.
	// Each editable position keeps a local copy that the popup can mutate; on
	// submit we rebuild the request from these. We snapshot from props every time
	// the popup opens (see `resetEditsFromProps`), not on every prop change — that
	// way the user's manual edits stick while the popup is open, and re-opening
	// after picking a different iteration in the graph picks up the new value.
	type IterField = { key: 'top' | `inner-${number}`; label: string; value: number }
	let iterationEdits: Record<string, number> = $state({})

	// The count describes the outer iterations the graph shows, so it is unknown once the
	// popup restarts another one.
	const failedCount = $derived(
		Object.entries(iterationEdits).some(([key, value]) =>
			key === 'top'
				? value !== nestedTopBranchOrIterationN
				: value !== nestedPath?.[Number(key.slice('inner-'.length))]?.branch_or_iteration_n
		)
			? undefined
			: parallelFailedCount
	)
	const failedOnly = $derived(
		selectedJobStepType === 'parallel' && rerun === 'failed' && failedCount !== 0
	)

	function resetEditsFromProps() {
		const next: Record<string, number> = {}
		if (isNested && nestedTopBranchOrIterationN !== undefined) {
			next['top'] = nestedTopBranchOrIterationN
		}
		if (isNested) {
			nestedPath?.forEach((entry, i) => {
				if (entry.branch_or_iteration_n !== undefined) {
					next[`inner-${i}`] = entry.branch_or_iteration_n
				}
			})
		}
		iterationEdits = next
		rerun = parallelFailedCount === 0 ? 'all' : 'failed'
		fromFailedStep = false
		// The button outlives the selection, so a previous step's iteration must not carry over.
		branchOrIterationN =
			selectedJobStepType === 'forloop' && presetIterationN !== undefined ? presetIterationN : 0
	}
	const iterationFields = $derived.by((): IterField[] => {
		if (!isNested) return []
		const out: IterField[] = []
		if (nestedTopBranchOrIterationN !== undefined && nestedTopStepId) {
			out.push({
				key: 'top',
				label: nestedTopStepId,
				value: iterationEdits['top'] ?? nestedTopBranchOrIterationN
			})
		}
		nestedPath?.forEach((entry, i) => {
			if (entry.branch_or_iteration_n !== undefined) {
				const k = `inner-${i}` as const
				out.push({
					key: k,
					label: entry.step_id,
					value: iterationEdits[k] ?? entry.branch_or_iteration_n
				})
			}
		})
		return out
	})
	// Only the standalone button can restart directly.
	const needsPopup = $derived(
		triggerStyle !== 'button' ||
			!!flowPath ||
			iterationFields.length > 0 ||
			selectedJobStepType !== 'single'
	)
	let selectedFlowVersion: number = $state(RUN_VERSION_SENTINEL)
	let flowVersions: Array<FlowVersion> = $state([])
	let loadingVersions: boolean = $state(false)
	let restarting = $state(false)
	let restartHeading: HTMLParagraphElement | undefined = $state()
	let versionsLoaded: boolean = $state(false)
	let runVersionInList: boolean = $state(false)

	async function restartFlow(stepId: string, branchOrIterationN: number, flowVersion?: number) {
		const requestBody = isNested
			? {
					step_id: nestedTopStepId!,
					branch_or_iteration_n: iterationEdits['top'] ?? nestedTopBranchOrIterationN,
					flow_version: flowVersion,
					nested_path: nestedPath?.map((entry, i) => ({
						step_id: entry.step_id,
						branch_or_iteration_n: iterationEdits[`inner-${i}`] ?? entry.branch_or_iteration_n
					})),
					failed_only: failedOnly || undefined,
					from_failed_step: (failedOnly && fromFailedStep) || undefined
				}
			: {
					step_id: stepId,
					branch_or_iteration_n: branchOrIterationN,
					flow_version: flowVersion,
					failed_only: failedOnly || undefined,
					from_failed_step: (failedOnly && fromFailedStep) || undefined
				}
		let run = await JobService.restartFlowAtStep({
			workspace: $operatingWorkspace!,
			id: jobId,
			requestBody
		})
		onRestartComplete?.(run)
	}

	async function loadFlowVersions() {
		if (!flowPath || loadingVersions || versionsLoaded) return
		loadingVersions = true
		try {
			flowVersions = await FlowService.getFlowHistory({
				workspace: $operatingWorkspace!,
				path: flowPath
			})
			if (flowVersions.length > 0) {
				const match = flowVersionId ? flowVersions.find((v) => v.id === flowVersionId) : undefined
				runVersionInList = match !== undefined
				selectedFlowVersion =
					match?.id ?? (flowVersionId ? RUN_VERSION_SENTINEL : flowVersions[0].id)
			}
			versionsLoaded = true
		} catch (e) {
			sendUserToast('Failed to load flow versions', true)
		} finally {
			loadingVersions = false
		}
	}

	function getFlowVersionForRestart(): number | undefined {
		return selectedFlowVersion === RUN_VERSION_SENTINEL ? undefined : selectedFlowVersion
	}

	function formatVersionLabel(version: FlowVersion): string {
		const name = emptyString(version.deployment_msg) ? `v${version.id}` : version.deployment_msg!
		return `${name} - ${new Date(version.created_at).toLocaleString()}`
	}

	async function handleRestart() {
		if (disabled || loadingVersions || restarting) return
		if (onRestart) {
			onRestart(
				selectedJobStep,
				branchOrIterationN,
				getFlowVersionForRestart(),
				failedOnly,
				failedOnly && fromFailedStep
			)
			return
		}
		restarting = true
		try {
			await restartFlow(selectedJobStep, branchOrIterationN, getFlowVersionForRestart())
		} catch (error) {
			sendUserToast('Failed to restart flow', true)
		} finally {
			restarting = false
		}
	}
</script>

{#snippet flowVersionSelector()}
	<label>
		<div class="pb-1 text-xs font-semibold text-emphasis">Flow version</div>
		{#if loadingVersions}
			<div class="text-xs text-secondary">Loading versions...</div>
		{:else if flowVersions.length > 0}
			<select bind:value={selectedFlowVersion} class="w-full truncate pr-7 text-xs">
				{#if flowVersionId && !runVersionInList}
					<option value={RUN_VERSION_SENTINEL}>Same as run (v{flowVersionId})</option>
				{/if}
				{#each flowVersions as version, i (version.id)}
					{@const isLatest = i === 0}
					{@const isSameAsRun = flowVersionId !== undefined && version.id === flowVersionId}
					<option value={version.id}>
						{isSameAsRun ? 'Same as run · ' : isLatest ? 'Latest · ' : ''}{formatVersionLabel(version)}
					</option>
				{/each}
			</select>
		{:else}
			<div class="text-xs text-tertiary">No versions available</div>
		{/if}
	</label>
{/snippet}

{#if !needsPopup}
	<Button
		title={restartTitle}
		{variant}
		{unifiedSize}
		disabled={disabled || restarting}
		startIcon={{ icon: Play }}
		onClick={handleRestart}
	>
		Restart from
		<Badge baseClass="ml-1" color="indigo">
			{displayStepId}
		</Badge>
		{#if enterpriseOnly && disabled}
			(EE)
		{/if}
	</Button>
{:else}
	<Popover
		floatingConfig={{ strategy: 'absolute', placement: 'bottom-start' }}
		{disabled}
		openFocus={() => restartHeading ?? null}
		class={triggerStyle === 'link' ? 'underline hover:no-underline' : triggerClass}
		triggerAttrs={{ 'aria-label': `Restart from ${restartPoint}`, title: restartTitle }}
		on:openChange={(e) => {
			if (e.detail) {
				loadFlowVersions()
				resetEditsFromProps()
			}
		}}
	>
		{#snippet trigger()}
			{#if triggerStyle === 'link'}
				Restart from this step
			{:else}
				{triggerStyle === 'compact' ? 'Restart' : 'Restart from'}
				{#if enterpriseOnly && disabled}(EE){/if}
				<ChevronDown size={ButtonType.UnifiedIconSizes[unifiedSize]} />
			{/if}
		{/snippet}
		{#snippet content()}
			<div class="flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-4 p-4 text-primary">
				<div class="flex flex-col gap-1">
					<p class="text-sm font-semibold text-emphasis break-words" tabindex="-1" bind:this={restartHeading}>Restart from {restartPoint}</p>
					<p class="text-xs text-secondary">This can repeat actions that already ran.</p>
				</div>
				{#if selectedJobStepType === 'forloop'}
					{@const topCount = iterationCounts?.[selectedJobStep] ?? 0}
					<label>
						<div class="pb-1 text-xs font-semibold text-emphasis">From iteration #</div>
						<div class="flex w-full gap-2">
							{#if topCount > 0}
								<select bind:value={branchOrIterationN} class="!w-32 grow">
									{#each Array.from({ length: topCount }, (_, i) => i) as i (i)}
										<option value={i}>{i + 1}</option>
									{/each}
								</select>
							{:else}
								<input type="number" min="0" bind:value={branchOrIterationN} class="!w-32 grow" />
							{/if}
						</div>
					</label>
				{:else if selectedJobStepType === 'parallel'}
					<div>
						<div class="pb-1 text-xs font-semibold text-emphasis">
							Rerun {parallelUnit} of <code class="text-xs">{displayStepId}</code>
						</div>
						<ToggleButtonGroup bind:selected={rerun}>
							{#snippet children({ item })}
								<ToggleButton
									value="failed"
									label="Failed only{failedCount ? ` (${failedCount})` : ''}"
									tooltip="Keep the results that succeeded and rerun the failed ones {fromFailedStep
										? 'from the step where each failed'
										: 'from their first step'}, each in its original position"
									showTooltipIcon
									disabled={failedCount === 0}
									{item}
								/>
								<ToggleButton value="all" label="All" {item} />
							{/snippet}
						</ToggleButtonGroup>
						{#if failedOnly}
							<Toggle
								bind:checked={fromFailedStep}
								size="xs"
								class="pt-2"
								options={{
									right: 'From the failed step',
									rightTooltip:
										'Resume each failed one at the step where it failed, keeping the results of the steps before it'
								}}
							/>
						{/if}
					</div>
				{:else if selectedJobStepType === 'branchall'}
					<label>
						<div class="pb-1 text-xs font-semibold text-emphasis">From branch</div>
						<div class="flex w-full gap-2">
							<select bind:value={branchOrIterationN} class="!w-32 grow">
								{#each restartBranchNames as [branchIdx, branchName] (branchIdx)}
									<option value={branchIdx}>{branchName}</option>
								{/each}
							</select>
						</div>
					</label>
				{/if}

				{#each iterationFields as field (field.key)}
					{@const count = nestedPathIterationCounts?.[field.key] ?? 0}
					<label>
						<div class="pb-1 text-xs font-semibold text-emphasis">
							From iteration # of <code class="text-xs">{field.label}</code>
						</div>
						<div class="flex w-full gap-2">
							{#if count > 0}
								<select
									value={field.value}
									onchange={(e) => {
										const v = parseInt((e.target as HTMLSelectElement).value, 10)
										if (!Number.isNaN(v)) {
											iterationEdits = { ...iterationEdits, [field.key]: v }
										}
									}}
									class="!w-32 grow"
								>
									{#each Array.from({ length: count }, (_, i) => i) as i (i)}
										<option value={i}>{i + 1}</option>
									{/each}
								</select>
							{:else}
								<input
									type="number"
									min="0"
									value={field.value}
									oninput={(e) => {
										const v = parseInt((e.target as HTMLInputElement).value, 10)
										if (!Number.isNaN(v)) {
											iterationEdits = { ...iterationEdits, [field.key]: v }
										}
									}}
									class="!w-32 grow"
								/>
							{/if}
						</div>
					</label>
				{/each}

				{#if flowPath}
					{@render flowVersionSelector()}
				{/if}
				<Button variant="accent" unifiedSize="md" loading={restarting} disabled={loadingVersions || restarting} onClick={handleRestart}>Restart</Button>
			</div>
		{/snippet}
	</Popover>
{/if}
