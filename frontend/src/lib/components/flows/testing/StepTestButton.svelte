<!--
@component
Tests the open step alone, or continues a run from it.
-->
<script lang="ts">
	import { getContext, onDestroy, tick, untrack } from 'svelte'
	import { ChevronDown, Play } from 'lucide-svelte'
	import type { FlowModule } from '$lib/gen'
	import { Button, ButtonType } from '$lib/components/common'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import ModuleTest from '$lib/components/ModuleTest.svelte'
	import { flushAllPendingEditorChanges } from '$lib/components/pendingEditorFlush'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { apiErrorMessage, getModifierKey, type Item } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { startFlowRun } from './TestFlowButton.svelte'
	import { fromStepRows, restartIterations, type FromStepRow } from './fromStep'
	import { runLabel } from './runLabel'

	interface Props {
		/** The open step. */
		mod: FlowModule
		/** What the step is, which decides what can be tested: a loop tests one iteration, a
		 * branch has nothing to run alone. */
		kind?: 'step' | 'tool' | 'loop' | 'branch'
		/** Runs before a test of the step alone: the code editor copies its text into the step.
		 * Returning false stops the test. */
		beforeTest?: (active: () => boolean) => Promise<boolean | void> | boolean | void
		/** Too little room for the key hint. */
		compact?: boolean
		/** A loop only: opens the drawer that tests one iteration. */
		onTestIteration?: () => void
	}

	let { mod, kind = 'step', beforeTest, compact = false, onTestIteration }: Props = $props()

	const { flowStore, modulesTestStates, selectionManager } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()
	const roleCaps = useRoleCapabilities()

	const runsAlone = $derived(kind === 'step' || kind === 'tool')
	// A script step is tested as a script preview, which the server allows only to a role with
	// code and run.
	const roleCannotTest = $derived(
		(mod.value.type === 'script' || mod.value.type === 'rawscript') &&
			!($roleCaps.code && $roleCaps.run)
	)
	const menuOnly = $derived(kind === 'branch' || (runsAlone && roleCannotTest))
	const noun = $derived(kind === 'tool' ? 'tool' : 'step')

	const test = $derived(modulesTestStates.states[mod.id])
	const testing = $derived(runsAlone && (test?.loading ?? false))

	// The graph node of most steps holds the `ModuleTest` that runs their test, which lives on
	// when another step is opened. A step whose node holds none (a tool of an agent) gets one
	// here: a test it runs is lost when this panel closes. Counted, so that a new one replaces
	// it when a node's `ModuleTest` took the step's `run` over and left with it.
	let ownModuleTest = $state(
		untrack(() =>
			(kind === 'step' || kind === 'tool') && !modulesTestStates.states[mod.id]?.run ? 1 : 0
		)
	)
	let starting = false
	let canceling = $state(false)
	let mounted = true
	onDestroy(() => (mounted = false))

	async function testStep() {
		if (testing || starting || roleCannotTest || !$roleCaps.run) return
		starting = true
		const selected = selectionManager.getSelectedId()
		const step = mod.id
		const active = () =>
			mounted &&
			mod.id === step &&
			selected === selectionManager.getSelectedId() &&
			!roleCannotTest &&
			$roleCaps.run
		try {
			flushAllPendingEditorChanges()
			await tick()
			if (!active() || (await beforeTest?.(active)) === false || !active()) return
			if (!modulesTestStates.states[step]?.run) {
				ownModuleTest += 1
				await tick()
			}
			if (active()) await modulesTestStates.states[step]?.run?.(active)
		} catch (e) {
			sendUserToast(`Could not test the ${noun}`, true, undefined, apiErrorMessage(e))
		} finally {
			starting = false
		}
	}

	const restartThrough = $derived(session?.job && session.testedThrough(session.job.id))
	const fromRows = $derived.by((): FromStepRow[] => {
		if (!session || kind === 'tool') return []
		const job = session.job
		return fromStepRows({
			job,
			flow: flowStore.val,
			stepId: mod.id,
			through: restartThrough,
			isRunning: session.isRunning,
			runLabel: job ? runLabel(job) : '',
			moduleStates: session.moduleStates
		})
	})

	let restartOpen = $state(false)
	let startAt = $state<number>()
	const restart = $derived(fromRows.find((row) => row.choose))
	const validStart = $derived(
		startAt != null &&
			Number.isInteger(startAt) &&
			startAt >= 1 &&
			startAt <= (restart?.choose?.count ?? 0)
	)

	function restartSelected() {
		if (!session || !$roleCaps.run || !restart?.restartedFrom || !validStart || !startAt) return
		restartOpen = false
		startFlowRun(
			{ session, flowStore, selectionManager },
			{
				restartedFrom: { ...restart.restartedFrom, branch_or_iteration_n: startAt - 1 }
			}
		)
	}

	const flowTests = $derived.by(() => {
		if (!session || kind === 'tool' || !$roleCaps.run) return []
		const context = { session, flowStore, selectionManager }
		return fromRows.map(({ label, description, disabled, restartedFrom, choose }) => ({
			label,
			description,
			disabled,
			onClick: () => {
				if (choose) {
					startAt = (restartedFrom?.branch_or_iteration_n ?? 0) + 1
					restartOpen = true
				} else if (restartedFrom) {
					return startFlowRun(context, { restartedFrom })
				}
			}
		}))
	})

	let menuOpen = $state(false)
	const menuItems = $derived.by((): Item[] => {
		const options = flowTests.map(({ label, onClick, ...item }) => ({
			...item,
			displayName: label,
			action: onClick
		}))
		if (kind === 'branch' && options.length) return options
		return [
			{
				displayName: `Test this ${noun} alone`,
				description:
					kind === 'branch'
						? 'Test the flow to run the steps inside this branch.'
						: `Your role cannot run scripts, so it cannot test this ${noun} alone.`,
				disabled: true
			},
			...options
		]
	})

	function press() {
		if (testing || !$roleCaps.run) return
		if (kind === 'loop') onTestIteration?.()
		else if (menuOnly) menuOpen = true
		else testStep()
	}

	if (session && untrack(() => kind === 'step')) {
		const testOpenStep = (id: string) => {
			if (!mounted || mod.id !== id || selectionManager.getSelectedId() !== id) return false
			press()
			return true
		}
		session.testOpenStep = testOpenStep
		onDestroy(() => {
			if (session.testOpenStep === testOpenStep) session.testOpenStep = undefined
		})
	}

	function onShortcut(event: KeyboardEvent) {
		if (
			event.key !== 'Enter' ||
			!(event.metaKey || event.ctrlKey) ||
			event.shiftKey ||
			event.altKey ||
			!$roleCaps.run
		)
			return
		if (session) {
			if (!session.acceptsKeys(event)) return
			event.stopPropagation()
		}
		event.preventDefault()
		if (!event.repeat) press()
	}

	const keyHint = $derived(`${getModifierKey()}↵`)
	const shortCut = $derived({ key: '↵', hide: compact })
	const testTitle = $derived(
		(mod.value.type === 'flow'
			? `Run the latest deployed version of ${mod.value.path} with this step’s inputs.`
			: session
				? `Run this ${noun} alone with the values shown under its inputs.`
				: `Run this ${noun} alone`) + (compact ? ` (${keyHint})` : '')
	)
</script>

<!-- Captured in the flow editor: a code or expression editor keeps the key from a bubbling
     handler, so the step could be tested from the keyboard only with focus outside them. -->
<HostWindow
	onkeydowncapture={session ? onShortcut : undefined}
	onkeydown={!session && runsAlone && !roleCannotTest ? onShortcut : undefined}
/>

{#if ownModuleTest > 0}
	{#key ownModuleTest}
		<ModuleTest {mod} />
	{/key}
{/if}

{#if restartOpen && restart?.choose && session?.job}
	{@const choice = restart.choose}
	<Modal
		manageFocus
		bind:open={restartOpen}
		title="Restart from {choice.unit}"
		description="{mod.summary || mod.id} · Run {runLabel(session.job)}"
		class="sm:max-w-sm"
		enterConfirms={false}
	>
		<div class="flex flex-col gap-2 text-xs">
			{#if choice.unit === 'iteration' && choice.count > 200}
				<TextInput
					bind:value={startAt}
					inputProps={{
						type: 'number',
						min: 1,
						max: choice.count,
						'aria-label': 'Iteration number'
					}}
					error={!validStart}
				/>
				<span class="text-secondary">Enter an iteration from 1 to {choice.count}.</span>
			{:else}
				<Select
					items={Array.from({ length: choice.count }, (_, i) => ({
						value: i + 1,
						label: `${choice.unit === 'branch' ? 'Branch' : 'Iteration'} ${i + 1}${choice.labels?.[i] ? ` · ${choice.labels[i]}` : ''}`
					}))}
					bind:value={startAt}
					placeholder={choice.unit === 'branch' ? 'Choose a branch' : 'Choose an iteration'}
				/>
			{/if}
			{#if validStart && startAt}
				<span class="text-secondary">
					{#if choice.unit === 'iteration'}
						{restartIterations(startAt, choice.items)}
					{:else}
						Keep earlier branches and continue from branch {startAt}.
					{/if}
					Reuse the flow inputs and earlier step results from this run.
				</span>
			{/if}
		</div>
		{#snippet actions()}
			<Button variant="accent" unifiedSize="sm" disabled={!validStart} onClick={restartSelected}>
				{restartThrough ? `Restart through ${restartThrough}` : 'Restart flow'}
			</Button>
		{/snippet}
	</Modal>
{/if}

{#if testing}
	<Button
		variant="default"
		destructive
		loading
		clickableWhileLoading={!canceling}
		unifiedSize="sm"
		wrapperClasses="whitespace-nowrap"
		title="Cancel the test of this {noun}"
		onClick={async () => {
			canceling = true
			try {
				await test?.cancel?.()
			} finally {
				canceling = false
			}
		}}
	>
		{canceling ? 'Canceling…' : 'Cancel'}
	</Button>
{:else if menuOnly}
	<DropdownV2
		items={menuItems}
		disabled={!$roleCaps.run}
		triggerLabel={$roleCaps.run ? undefined : 'Test unavailable. Your role cannot run this flow.'}
		class="{ButtonType.VariantStyles.default} {ButtonType.UnifiedSizingClasses.sm} {ButtonType
			.UnifiedHeightClasses
			.sm} gap-2 whitespace-nowrap rounded-md text-xs focus-visible:ring-2 disabled:text-disabled"
		customWidth={320}
		fixedHeight={false}
		usePointerDownOutside
		enableFlyTransition
		bind:open={menuOpen}
	>
		{#snippet buttonReplacement()}
			<Play size={13} />
			Test
			<ChevronDown size={13} />
		{/snippet}
	</DropdownV2>
{:else if kind === 'loop'}
	<Button
		variant="default"
		unifiedSize="sm"
		wrapperClasses="whitespace-nowrap"
		startIcon={{ icon: Play }}
		shortCut={session ? shortCut : undefined}
		title={'Run the steps inside this loop once' + (session && compact ? ` (${keyHint})` : '')}
		onClick={() => onTestIteration?.()}
		disabled={!$roleCaps.run}
		dropdownItems={flowTests}
		dropdownLabel="Step test options"
		dropdownWidth={320}
	>
		Test an iteration
	</Button>
{:else}
	<Button
		variant="default"
		unifiedSize="sm"
		wrapperClasses="whitespace-nowrap"
		startIcon={{ icon: Play }}
		{shortCut}
		disabled={!$roleCaps.run}
		title={$roleCaps.run ? testTitle : 'Your role cannot run steps in this workspace'}
		onClick={testStep}
		dropdownItems={flowTests}
		dropdownLabel="Step test options"
		dropdownWidth={320}
	>
		{mod.value.type === 'flow' ? 'Run subflow' : `Test ${noun}`}
	</Button>
{/if}
