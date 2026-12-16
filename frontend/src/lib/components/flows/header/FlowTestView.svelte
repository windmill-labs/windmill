<script lang="ts">
	import FlowPreviewContent from '$lib/components/FlowPreviewContent.svelte'
	import { createEventDispatcher, getContext, tick } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import type { GraphModuleState } from '$lib/components/graph'
	import type { StateStore } from '$lib/utils'
	import type { Job, OpenFlow } from '$lib/gen'

	interface Props {
		/** Test mode is on screen, in place of the editor. */
		open: boolean
		loading?: boolean
		onRunPreview?: (jobId?: string) => void
		onJobDone?: () => void
		localModuleStates: Record<string, GraphModuleState>
		suspendStatus: StateStore<Record<string, { job: Job; nb: number }>>
		onEditStep?: (id: string) => void
		/** Shows what the flow changed since a run of it. */
		onShowChanges?: (ran: OpenFlow, current: OpenFlow) => void
		/** Test mode is about to cover the editor. */
		onShow?: () => void
	}

	let {
		open = $bindable(),
		loading = false,
		onRunPreview,
		onJobDone,
		localModuleStates = $bindable(),
		suspendStatus,
		onEditStep,
		onShowChanges,
		onShow
	}: Props = $props()

	const { selectionManager } = getContext<FlowEditorContext>('FlowEditorContext')

	let flowPreviewContent: FlowPreviewContent | undefined = $state(undefined)
	let preventEscape = $state(false)
	let selectedJobStep: string | undefined = $state(undefined)
	let selectedJobStepIsTopLevel: boolean | undefined = $state(undefined)
	let selectedJobStepType: 'single' | 'forloop' | 'branchall' | 'parallel' = $state('single')
	let branchOrIterationN: number = $state(0)
	let scrollTop: number = $state(0)
	let previewMode: 'upTo' | 'whole' = $state('whole')
	let upToId: string | undefined = $state(undefined)
	let rightColumnSelect: 'timeline' | 'node_status' | 'node_definition' | 'user_states' =
		$state('timeline')
	// The content outlives Test mode once mounted: it follows the run, which the editor's
	// graph and step outputs read from while Test mode is off screen.
	let mounted = $state(false)

	const dispatch = createEventDispatcher()

	async function mount() {
		if (mounted) return
		mounted = true
		await tick()
	}

	async function show() {
		await mount()
		if (!open) {
			// A focused field or node of the editor would keep taking keys under Test mode. The
			// mode toggle sits outside the editor, and keeps the focus a keyboard user gave it.
			const focused = document.activeElement
			if (focused instanceof HTMLElement && focused.closest('#flow-editor')) focused.blur()
			onShow?.()
			open = true
			await tick()
			flowPreviewContent?.refresh()
		}
	}

	export function close() {
		open = false
		flowPreviewContent?.setRecordingMode(false)
	}

	/** Shows Test mode: on the last run if there is one, on the inputs form otherwise. */
	export async function openPreview(test: boolean = false) {
		await show()
		if (test) {
			previewMode = 'whole'
			await flowPreviewContent?.test()
		} else if (flowPreviewContent?.isComposing()) {
			await flowPreviewContent.focusInputs()
		}
	}

	export async function openRecordingPreview() {
		await show()
		previewMode = 'whole'
		flowPreviewContent?.setRecordingMode(true)
		await flowPreviewContent?.newRun()
	}

	/** A run asked for from the editor: shows Test mode, and runs unless a required input is empty. */
	export async function testFromEditor(): Promise<string | undefined> {
		await show()
		previewMode = 'whole'
		return await flowPreviewContent?.runOrCompose()
	}

	/** Runs without leaving the editor, for a caller that reports the run itself. */
	export async function runPreview(conversationId?: string): Promise<string | undefined> {
		await mount()
		previewMode = 'whole'
		flowPreviewContent?.refresh()
		return await flowPreviewContent?.test(conversationId)
	}

	export function cancelTest() {
		flowPreviewContent?.cancelTest()
	}

	let upToDisabled = $derived.by(() => {
		const upToSelected = upToId ?? selectionManager.getSelectedId()
		return (
			upToSelected == undefined ||
			[
				'settings',
				'settings-metadata',
				'settings-schedule',
				'settings-retries',
				'settings-same-worker',
				'settings-graph',
				'settings-worker-group',
				'settings-cache',
				'settings-concurrency',
				'settings-early-stop',
				'settings-early-return',
				'inputs',
				'schedules',
				'failure',
				'preprocessor',
				'constants',
				'Result',
				'Input',
				'Trigger'
			].includes(upToSelected) ||
			upToSelected?.includes('branch')
		)
	})

	export async function testUpTo(id: string | undefined) {
		upToId = id
		if (upToDisabled) return
		await show()
		previewMode = 'upTo'
		await flowPreviewContent?.runOrCompose()
	}

	export function getPreviewMode() {
		return previewMode
	}

	export function getPreviewOpen() {
		return open
	}

	export function getFlowPreviewContent() {
		return flowPreviewContent
	}

	/** What the mode toggle shows about the last run. */
	export function getRunState(): 'running' | 'success' | 'failure' | undefined {
		return flowPreviewContent?.getRunState()
	}
</script>

{#if !loading && mounted}
	<FlowPreviewContent
		bind:this={flowPreviewContent}
		layout="page"
		{open}
		render={open}
		bind:scrollTop
		bind:previewMode
		bind:selectedJobStep
		bind:selectedJobStepIsTopLevel
		bind:selectedJobStepType
		bind:branchOrIterationN
		bind:rightColumnSelect
		bind:localModuleStates
		bind:preventEscape
		on:openTriggers={(e) => {
			close()
			dispatch('openTriggers', e.detail)
		}}
		{onRunPreview}
		{onJobDone}
		{upToId}
		{suspendStatus}
		onEdit={close}
		{onEditStep}
		{onShowChanges}
		onRunUpTo={(id) => testUpTo(id)}
	/>
{/if}
