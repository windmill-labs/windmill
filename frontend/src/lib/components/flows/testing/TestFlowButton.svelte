<!--
@component
The one entry for a run of the whole flow: Test flow, and Cancel run in its place while a run
started from this editor is in flight.
-->
<script lang="ts" module>
	import { tick } from 'svelte'
	import type { OpenFlow } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import type { StateStore } from '$lib/utils'
	import { emitUiIntent } from '$lib/components/copilot/chat/flow/uiIntents'
	import {
		FLOW_OVERVIEW_ID,
		type SelectionManager
	} from '$lib/components/graph/selectionUtils.svelte'
	import type { FlowTestSession, TestFlowScope } from './flowTestSession.svelte'
	import {
		anyEditorUnparseable,
		flushAllPendingEditorChanges
	} from '$lib/components/pendingEditorFlush'
	import { inputProblemMessage, type InputProblem } from './flowTestInputs'
	import { focusInputField } from '../../schema/inputField'

	export type TestFlowContext = {
		session: FlowTestSession
		selectionManager: SelectionManager
		flowStore: StateStore<OpenFlow>
	}

	/** What the Input panel answers a `uiIntent` under. No step can take it: a step id holds no dash. */
	export const FLOW_INPUT_PANEL_INTENT = 'flow-input-panel'

	// A start in flight has no run yet for `session.isRunning` to show, and a held key repeats.
	const starting = new WeakSet<FlowTestSession>()

	export const KEY_TESTS_FLOW_ON = [FLOW_OVERVIEW_ID, 'Input', 'Result']

	/** `showRun`: open the run's panel once it starts, unless another panel was opened meanwhile. */
	export async function startFlowRun(
		context: TestFlowContext,
		scope: TestFlowScope = {},
		{ showRun = true }: { showRun?: boolean } = {}
	): Promise<string | undefined> {
		const { session, selectionManager } = context
		if (session.pendingInputEdit?.() || session.waitsForRun || starting.has(session)) return
		const selectedId = selectionManager.getSelectedId()
		starting.add(session)
		let runId: string | undefined
		try {
			flushAllPendingEditorChanges()
			await tick()
			if (!session.checkPendingEdits()) return
			if (!scope.restartedFrom) {
				const action = testAction(context)
				if (action === 'loading') return
				if (action === 'rerun') {
					let applied: Awaited<ReturnType<FlowTestSession['useRunInputs']>>
					try {
						applied = await session.useRunInputs(
							'rerun',
							() => selectionManager.getSelectedId() === selectedId
						)
					} catch {
						sendUserToast('Could not load the inputs for this run', true)
						return
					}
					if (applied !== 'rerun') {
						if (applied) {
							session.testThrough = scope.through
							openForm(context)
							await focusInput(session)
						}
						return
					}
				}
			}
			// A restart has its own check against the inputs of the run being continued.
			const problem = !scope.restartedFrom && (await checkInputs(session))
			if (problem) {
				session.testThrough = scope.through
				await showInputError(context, problem)
				return
			}
			if (!scope.restartedFrom) session.showInputErrors = false
			runId = await session.testFlow(scope)
			// A test up to a step is a one-off: Test flow runs the whole flow again afterwards.
			if (runId) session.testThrough = undefined
		} finally {
			starting.delete(session)
		}
		if (runId && showRun && selectionManager.getSelectedId() === selectedId) {
			selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })
		}
		return runId
	}

	/** Runs the flow from the start through a step, for the results of the steps before it. The
	 * step's panel stays open, on the result the run gives it. */
	export async function testUpToStep(context: TestFlowContext, stepId: string): Promise<void> {
		const runId = await startFlowRun(context, { through: stepId }, { showRun: false })
		if (runId && context.selectionManager.getSelectedId() === stepId) context.session.tab = 'result'
	}

	/** Copies the inputs of the run on screen into the form, to check or change before a run. */
	export async function loadRunInputs(context: TestFlowContext): Promise<void> {
		const { session, selectionManager } = context
		const selectedId = selectionManager.getSelectedId()
		try {
			if (
				await session.useRunInputs('review', () => selectionManager.getSelectedId() === selectedId)
			) {
				openForm(context)
				await focusInput(session)
			}
		} catch {
			sendUserToast('Could not load the inputs for this run', true)
		}
	}

	export function testAction({ session, selectionManager, flowStore }: TestFlowContext) {
		if (flowStore.val.value?.chat_input_enabled) return 'chat'
		const panel = selectionManager.getSelectedId()
		if (session.runId && !session.job) return 'loading'
		if (session.offersRerun && panel !== 'Input') return 'rerun'
		if (session.testThrough) return 'through'
		if (session.canRepeat && panel !== 'Input') return 'repeat'
		return 'run'
	}

	function openForm({ session, selectionManager }: TestFlowContext) {
		// Flow details carries the same form; it stays on screen there.
		if (session.inputForm?.().element?.isConnected) return
		selectionManager.selectId('Input', { openPanel: true })
	}

	async function checkInputs(session: FlowTestSession): Promise<InputProblem | undefined> {
		// An editor with invalid JSON still has the last successfully parsed value in the draft.
		const form = session.inputForm?.()
		if (form?.element) {
			const invalid = form.element.querySelector<HTMLElement>('[data-input-error]')
			if (invalid) {
				return { name: invalid.dataset.inputName, message: invalid.dataset.inputError! }
			}
			if (anyEditorUnparseable(form.element))
				return { message: 'Fix the invalid JSON in the flow inputs.' }
			if (!form.valid) return { message: 'Fix the highlighted flow inputs.' }
		}
		return session.prepareInputs()
	}

	async function showInputError(context: TestFlowContext, problem: InputProblem) {
		context.session.showInputErrors = true
		openForm(context)
		const field = await focusInput(context.session, problem.name)
		if (field?.dataset.inputError === problem.message) return
		sendUserToast(inputProblemMessage(context.flowStore.val.schema, problem), true)
	}

	async function focusInput(session: FlowTestSession, name?: string) {
		await tick()
		return focusInputField(session.inputForm?.().element, name)
	}

	export async function pressTestFlow(context: TestFlowContext): Promise<void> {
		const { session } = context
		if (session.pendingInputEdit?.() || session.waitsForRun || starting.has(session)) return
		const action = testAction(context)
		if (action === 'loading') return
		if (action === 'chat') {
			if (!session.checkPendingEdits()) return
			openForm(context)
			emitUiIntent({ kind: 'open_module_tab', componentId: FLOW_INPUT_PANEL_INTENT, tab: 'chat' })
			return
		}
		const through = session.testThrough
		await startFlowRun(context, through ? { through } : {})
	}
</script>

<script lang="ts">
	import { getContext } from 'svelte'
	import { innerWidth } from 'svelte/reactivity/window'
	import { Play, Pencil, TextCursorInput, MessageSquare } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import type { ButtonType } from '$lib/components/common/button/model'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import type { TriggerContext } from '$lib/components/triggers'
	import CaptureIcon from '$lib/components/triggers/CaptureIcon.svelte'
	import { listenForEvent } from './flowTriggers'

	interface Props {
		unifiedSize?: ButtonType.UnifiedSize
		barWidth?: number
		/** The flow is still loading. */
		disabled?: boolean
	}

	let { unifiedSize = 'md', disabled = false, barWidth }: Props = $props()

	// From context wherever the button is drawn: the page header forwards the editor's contexts.
	const session = getFlowTestSession()
	const roleCaps = useRoleCapabilities()
	const { selectionManager, flowStore, customUi } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const triggers = getContext<TriggerContext | undefined>('TriggerContext')

	const context = session ? { session, selectionManager, flowStore } : undefined
	const action = $derived(context && testAction(context))
	const through = $derived(session?.testThrough)
	const pendingEdit = $derived(session?.pendingInputEdit?.())
	const availableWidth = $derived(barWidth || innerWidth.current || 0)
	const narrow = $derived(availableWidth < 420)
	const needsShift = $derived(!KEY_TESTS_FLOW_ON.includes(selectionManager.getSelectedId()))
	const options = $derived.by(() => {
		if (!context || action === 'chat' || disabled || pendingEdit || !$roleCaps.run) return []
		const full =
			action === 'through'
				? [
						{
							label: 'Test full flow',
							icon: Play,
							description: 'Run all steps with the flow inputs',
							onClick: () => startFlowRun(context)
						}
					]
				: []
		// The other way to test: a real event from a trigger instead of values typed by hand.
		const listen =
			triggers && customUi?.triggers !== false
				? [
						{
							label: 'Listen for an event…',
							icon: CaptureIcon,
							description: 'Use a real event from a trigger as test inputs',
							onClick: () => listenForEvent(selectionManager, triggers)
						}
					]
				: []
		if (action === 'rerun' && context.session.hasInputs && !context.session.formMatchesRun) {
			return [
				{
					label: 'Load run inputs',
					description: 'Copy this run’s inputs into the form without running',
					icon: TextCursorInput,
					onClick: () => loadRunInputs(context)
				},
				{
					label: 'Resume draft inputs',
					description: 'Keep the values in your form',
					icon: Pencil,
					onClick: () => {
						context.session.selectRun(undefined)
						openForm(context)
					}
				},
				...listen
			]
		}
		return [...full, ...listen]
	})
</script>

{#if session?.startedRunOffScreen}
	{@const activeId = session.startedRunOffScreen}
	<Button
		variant="default"
		loading
		clickableWhileLoading
		{unifiedSize}
		wrapperClasses="whitespace-nowrap"
		onClick={() => {
			session.selectRun(activeId)
			selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })
		}}
	>
		View running test
	</Button>
{:else if session?.isRunning}
	<Button
		variant="default"
		destructive
		loading
		clickableWhileLoading={!session.cancelling}
		disabled={session.cancelling}
		{unifiedSize}
		wrapperClasses="whitespace-nowrap"
		title="Cancel the run started from this editor"
		onClick={() => session.cancel()}
	>
		{session.cancelling ? 'Cancelling…' : 'Cancel run'}
	</Button>
{:else if context}
	<Button
		id="flow-editor-test-flow"
		aria-keyshortcuts={needsShift
			? 'Control+Shift+Enter Meta+Shift+Enter'
			: 'Control+Enter Meta+Enter'}
		variant={action === 'repeat' ? 'default' : 'accent'}
		{unifiedSize}
		wrapperClasses="whitespace-nowrap"
		btnClasses={narrow ? 'px-2' : undefined}
		startIcon={narrow ? undefined : { icon: action === 'chat' ? MessageSquare : Play }}
		shortCut={{
			key: needsShift ? '⇧↵' : '↵',
			hide: availableWidth < 535
		}}
		disabled={disabled || !!pendingEdit || action === 'loading' || !$roleCaps.run}
		dropdownItems={options}
		dropdownLabel="Flow test options"
		title={!$roleCaps.run
			? 'Your role cannot run flows in this workspace'
			: pendingEdit
				? pendingEdit === 'field'
					? 'Save or cancel the field first'
					: 'Apply or discard the inputs first'
				: action === 'chat'
					? 'Open chat. Sending a message starts a run.'
					: action === 'rerun'
						? 'Test this draft with the inputs of the run on screen. Steps can change real data.'
						: action === 'through'
							? `Run from the start through step ${through} with the flow inputs`
							: action === 'repeat'
								? 'Run the whole draft again with the same inputs. Steps can change real data.'
								: 'Run this draft with the test inputs. Steps can change real data.'}
		onClick={() => pressTestFlow(context)}
	>
		{action === 'chat'
			? 'Test in chat'
			: action === 'rerun' || action === 'repeat'
				? narrow
					? 'Test flow'
					: 'Test flow again'
				: action === 'through'
					? `Test up to ${through}`
					: 'Test flow'}
	</Button>
{/if}
