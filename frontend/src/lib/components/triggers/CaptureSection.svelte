<script module lang="ts">
	export type CaptureInfo = {
		active: boolean
		hasPreprocessor: boolean
		canHavePreprocessor: boolean
		isFlow: boolean
		path: string
		connectionInfo: ConnectionInfo | undefined
	}
</script>

<script lang="ts">
	import AnimatedButton from '../common/button/AnimatedButton.svelte'
	import PulseButton from '../common/button/PulseButton.svelte'
	import Button from '../common/button/Button.svelte'
	import { ChevronDown, CircleStop, TextCursorInput, History, Import, Loader2 } from 'lucide-svelte'
	import ConnectionIndicator, {
		type ConnectionInfo
	} from '../common/alert/ConnectionIndicator.svelte'
	import CaptureTable from './CaptureTable.svelte'
	import { createEventDispatcher, onDestroy, getContext, onMount, tick, untrack } from 'svelte'
	import type { CaptureTriggerKind, Capture } from '$lib/gen'
	import CaptureIcon from './CaptureIcon.svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import { Popover } from '$lib/components/meltComponents'
	import { CaptureService } from '$lib/gen'
	import { formatDateShort, isObject, sendUserToast } from '$lib/utils'
	import Section from '$lib/components/Section.svelte'
	import DisplayResult from '$lib/components/DisplayResult.svelte'
	import DisplayResultControlBar from '$lib/components/DisplayResultControlBar.svelte'
	import Description from '$lib/components/Description.svelte'
	import Alert from '../common/alert/Alert.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities, useTriggerLock } from '$lib/operatorWriteRights'

	const operatingWorkspace = useOperatingWorkspace()
	// Saving a capture config is a trigger write the server refuses to a withdrawn operator, so
	// every capture kind locks here rather than each editor passing it down.
	const triggerLock = useTriggerLock()
	const roleCaps = useRoleCapabilities()

	interface Props {
		disabled?: boolean | undefined
		captureType: CaptureTriggerKind
		captureInfo: CaptureInfo
		captureLoading?: boolean
		description?: import('svelte').Snippet
		children?: import('svelte').Snippet
		displayAlert?: boolean
	}

	let {
		disabled = undefined,
		captureType,
		captureInfo,
		captureLoading = false,
		description,
		children,
		displayAlert = false
	}: Props = $props()

	// The button inserts an inline script, which the server refuses in a compose-only role's flow.
	const canAddInlinePreprocessor = $derived(!captureInfo.isFlow || $roleCaps.flows !== 'compose')

	const testKind = $derived(captureInfo.hasPreprocessor ? 'preprocessor' : 'main')
	let collapsed = $state(true)
	let historyOpen = $state(false)
	let section: HTMLDivElement | undefined = $state()
	let payloadBox: HTMLDivElement | undefined = $state()

	const dispatch = createEventDispatcher<{
		captureToggle: { disableOnly?: boolean }
		updateSchema: { payloadData: Record<string, any>; action: 'fill' | 'import' }
		addPreprocessor: { args: Record<string, any> } | null
		applyArgs: { kind: 'main' | 'preprocessor'; args: Record<string, any> }
	}>()

	const { showCaptureHint } = getContext<TriggerContext>('TriggerContext')

	onDestroy(() => {
		if (captureInfo.active) {
			dispatch('captureToggle', {
				// this on destroy can be called after capturing has already been stopped (aka after on destroy of the wrapper), make sure we do not start it again
				disableOnly: true
			})
		}
		stopCaptureListening()
	})

	let pulseButton: PulseButton | undefined
	// The hint comes from "Listen for an event" in a flow test, so it starts listening too.
	function updateShowCaptureHint(show: boolean | undefined) {
		if (show) {
			$showCaptureHint = false
			collapsed = false
			setTimeout(() => {
				// The section sits below the trigger's settings, out of view in a short panel.
				section?.scrollIntoView({ block: 'start', behavior: 'smooth' })
				if (!captureInfo.active && !disabled && !$triggerLock) {
					dispatch('captureToggle', {})
				} else {
					pulseButton?.triggerPulse(1)
				}
			}, 300)
		}
	}
	$effect(() => {
		updateShowCaptureHint($showCaptureHint)
	})

	let selectedCapture: Capture | undefined = $state(undefined)
	function handleSelectCapture(e: CustomEvent<Capture | undefined>) {
		historyOpen = false
		if (e.detail) {
			selectCapture(e.detail)
		} else if (lastCapture) {
			selectCapture(lastCapture)
		}
	}

	// New code for capture fetching and management
	let lastCapture: Capture | undefined = $state(undefined)
	let newCaptureReceived = $state(false)
	let isLoadingBigPayload = $state(false)
	let capturePollingInterval: ReturnType<typeof setInterval> | undefined = undefined
	let lastCaptureId: number | undefined = undefined
	let displayResult: DisplayResult | undefined = $state(undefined)
	let toolbarLocation: 'self' | 'external' | undefined = $state(undefined)
	let showRawPayload = $state(false)

	function selectCapture(capture: Capture) {
		selectedCapture = capture
		if (
			capture.main_args === 'WINDMILL_TOO_BIG' ||
			capture.preprocessor_args === 'WINDMILL_TOO_BIG'
		) {
			loadBigPayload(capture)
		}
	}

	// Function to fetch the last capture when component mounts
	async function fetchLastCapture() {
		try {
			if (!captureInfo.path) return

			const captures = await CaptureService.listCaptures({
				workspace: $operatingWorkspace!,
				runnableKind: captureInfo.isFlow ? 'flow' : 'script',
				path: captureInfo.path,
				triggerKind: captureType,
				page: 1,
				perPage: 1
			})

			if (captures.length > 0) {
				lastCapture = captures[0]
				lastCaptureId = lastCapture.id

				selectCapture(lastCapture)
			}
		} catch (error) {
			console.error('Failed to fetch last capture:', error)
		}
	}

	// Function to listen for new captures (polls every 100ms)
	function listenForCaptures() {
		if (capturePollingInterval) return

		capturePollingInterval = setInterval(async () => {
			if (!captureInfo.active) return

			try {
				const captures = await CaptureService.listCaptures({
					workspace: $operatingWorkspace!,
					runnableKind: captureInfo.isFlow ? 'flow' : 'script',
					path: captureInfo.path,
					triggerKind: captureType,
					page: 1,
					perPage: 1
				})

				if (captures.length > 0 && lastCaptureId !== captures[0].id) {
					lastCapture = captures[0]
					lastCaptureId = lastCapture.id

					// Trigger animation for new capture
					showNewCaptureAnimation()

					selectCapture(lastCapture)
				}
			} catch (error) {
				console.error('Error polling for new captures:', error)
			}
		}, 100)
	}

	// Stop listening for captures
	function stopCaptureListening() {
		if (capturePollingInterval) {
			clearInterval(capturePollingInterval)
			capturePollingInterval = undefined
		}
	}

	// Show animation when new capture arrives
	function showNewCaptureAnimation() {
		newCaptureReceived = true
		collapsed = false
		tick().then(() => payloadBox?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }))
		setTimeout(() => {
			newCaptureReceived = false
		}, 2000) // Animation duration
	}

	// Load big payload when requested
	async function loadBigPayload(capture: Capture | undefined) {
		if (!capture) return

		try {
			isLoadingBigPayload = true
			const fullCapture = await CaptureService.getCapture({
				workspace: $operatingWorkspace!,
				id: capture.id
			})

			capture.main_args = fullCapture.main_args
			capture.preprocessor_args = fullCapture.preprocessor_args
			isLoadingBigPayload = false
		} catch (error) {
			sendUserToast('Failed to load large payload', true)
			isLoadingBigPayload = false
		}
	}

	function getCapturePayload(capture: Capture | undefined, showRawPayload: boolean) {
		if (!capture) return {}
		let payloadData: any = {}
		const preprocessor_args = isObject(capture.preprocessor_args) ? capture.preprocessor_args : {}
		if ('wm_trigger' in preprocessor_args) {
			// v1
			payloadData =
				testKind === 'preprocessor' || showRawPayload
					? {
							...(typeof capture.main_args === 'object' ? capture.main_args : {}),
							...preprocessor_args
						}
					: capture.main_args
		} else {
			// v2
			payloadData =
				testKind === 'preprocessor' || showRawPayload
					? capture.preprocessor_args
					: capture.main_args
		}
		return payloadData
	}

	function applyArgs() {
		if (!selectedCapture) return
		const extra = isObject(selectedCapture.preprocessor_args)
			? selectedCapture.preprocessor_args
			: {}
		dispatch('applyArgs', {
			kind: testKind,
			args: { ...structuredClone($state.snapshot(selectedCapture.main_args ?? {})), ...extra }
		})
	}

	const payloadData = $derived(getCapturePayload(selectedCapture, showRawPayload))

	// Start or stop capture listening based on active state
	$effect(() => {
		if (captureInfo.active) {
			untrack(() => listenForCaptures())
		} else {
			untrack(() => stopCaptureListening())
		}
	})

	// Fetch last capture when component mounts
	onMount(() => {
		fetchLastCapture()
	})
</script>

{#snippet listenButton()}
	<div class="flex items-center gap-2">
		{#if captureInfo.active}
			<ConnectionIndicator connectionInfo={captureInfo.connectionInfo} />
		{/if}
		<PulseButton bind:this={pulseButton}>
			<AnimatedButton animate={captureInfo.active} baseRadius="6px">
				<Button
					unifiedSize="sm"
					onClick={() => {
						if (!captureInfo.active) collapsed = false
						dispatch('captureToggle', {})
					}}
					disabled={disabled || !!$triggerLock}
					title={$triggerLock || (disabled ? 'Complete the settings above first' : undefined)}
					variant="default"
					selected={captureInfo.active}
					startIcon={captureInfo.active ? { icon: CircleStop } : { icon: CaptureIcon }}
					loading={captureLoading}
				>
					{captureInfo.active ? 'Stop listening' : 'Listen for an event'}
				</Button>
			</AnimatedButton>
		</PulseButton>
	</div>
{/snippet}

<div bind:this={section}>
	<!-- Collapsed, it is one row whose button still starts listening in one click. -->
	<Section label="Test trigger" collapsable small bind:collapsed>
		{#snippet badge()}
			{@render listenButton()}
		{/snippet}
		{#snippet action()}
			{@render listenButton()}
		{/snippet}
		<div class="flex flex-col gap-4">
			<Description class="text-secondary">
				See what this trigger receives without running the {captureInfo.isFlow ? 'flow' : 'script'}.
				You can use an event as test inputs.
			</Description>
			{#if displayAlert}
				<Alert type="warning" title="Trigger deployed" size="xs">
					The deployed trigger may miss events while you listen.
				</Alert>
			{/if}
			{#if $triggerLock}
				<Description>{$triggerLock}.</Description>
			{:else if disabled}
				<Description>Complete the settings above to listen for events.</Description>
			{:else}
				{#if description}
					<Description>{@render description()}</Description>
				{/if}
				{@render children?.()}
			{/if}
			{@render capturedEvent()}
		</div>
	</Section>
</div>

{#snippet capturedEvent()}
	{#if selectedCapture}
		<div class="flex shrink-0 flex-wrap items-center justify-between gap-2">
			<Popover
				bind:isOpen={historyOpen}
				placement="bottom-start"
				contentClasses="h-56 w-72 overflow-auto"
				triggerAttrs={{ 'aria-label': 'Received events', title: 'Received events' }}
				usePointerDownOutside
			>
				{#snippet trigger()}
					<span class="flex items-center gap-1 text-xs text-secondary hover:text-emphasis">
						<History size={14} />
						Received {formatDateShort(selectedCapture?.created_at)}
						<ChevronDown size={14} />
					</span>
				{/snippet}
				{#snippet content()}
					<CaptureTable
						{captureType}
						isFlow={captureInfo.isFlow}
						path={captureInfo.path}
						on:selectCapture={handleSelectCapture}
						headless
						noBorder
					/>
				{/snippet}
			</Popover>
			<div class="flex items-center gap-2">
				{#if !captureInfo.hasPreprocessor && !isLoadingBigPayload && selectedCapture.main_args}
					<Button
						variant="subtle"
						unifiedSize="xs"
						onClick={() => (showRawPayload = !showRawPayload)}
					>
						{showRawPayload ? 'Show inputs' : 'Show raw payload'}
					</Button>
				{/if}
				{#if displayResult && toolbarLocation === 'external'}
					<DisplayResultControlBar
						result={payloadData}
						disableTooltips
						on:open-drawer={() => displayResult?.openDrawer()}
					/>
				{/if}
			</div>
		</div>
		{#if isLoadingBigPayload}
			<Loader2 class="animate-spin" />
		{:else if selectedCapture.main_args && selectedCapture.main_args !== 'WINDMILL_TOO_BIG'}
			<div
				bind:this={payloadBox}
				class="max-h-96 min-h-24 overflow-auto rounded-md border bg-surface-tertiary p-2 text-sm"
				class:animate-highlight={newCaptureReceived}
			>
				<DisplayResult
					bind:this={displayResult}
					result={payloadData}
					externalToolbarAvailable
					growVertical
					forceJson
					hideAsJson
					on:toolbar-location-changed={({ detail }) => (toolbarLocation = detail)}
				/>
			</div>
			{#if showRawPayload}
				<div class="flex shrink-0 flex-wrap items-center justify-between gap-2">
					<Description link="https://www.windmill.dev/docs/core_concepts/preprocessors">
						Add a preprocessor{canAddInlinePreprocessor ? '' : ' from the flow graph'} to use the raw
						event data.
					</Description>
					{#if canAddInlinePreprocessor}
						<Button
							unifiedSize="sm"
							variant="default"
							onClick={() => dispatch('addPreprocessor', { args: $state.snapshot(payloadData) })}
						>
							Add preprocessor
						</Button>
					{/if}
				</div>
			{:else}
				<div class="flex shrink-0 flex-wrap items-center gap-2">
					{#if captureInfo.isFlow && testKind === 'main'}
						<Button
							unifiedSize="sm"
							variant="default"
							startIcon={{ icon: TextCursorInput }}
							title="Use this event's values as the flow's test inputs"
							onClick={() => dispatch('updateSchema', { action: 'fill', payloadData })}
						>
							Fill test inputs…
						</Button>
						<Button
							unifiedSize="sm"
							variant="default"
							startIcon={{ icon: Import }}
							title="Add this event's fields to the flow's inputs"
							onClick={() => dispatch('updateSchema', { action: 'import', payloadData })}
						>
							Import fields…
						</Button>
					{:else}
						<Button
							unifiedSize="sm"
							variant="default"
							startIcon={{ icon: TextCursorInput }}
							onClick={applyArgs}
							title={testKind === 'preprocessor'
								? "Use this event's values as the preprocessor's test inputs"
								: "Use this event's values as test inputs"}
						>
							{testKind === 'preprocessor' ? 'Fill preprocessor inputs' : 'Fill test inputs'}
						</Button>
					{/if}
				</div>
			{/if}
		{:else}
			<p class="text-xs text-secondary">This event has no data to use as inputs.</p>
		{/if}
	{:else}
		<p class="text-xs text-secondary">
			{captureInfo.active ? 'Waiting for an event…' : 'No events yet.'}
		</p>
	{/if}
{/snippet}

<style>
	@keyframes highlight {
		0% {
			color: rgba(59, 130, 246, 1);
			background-color: rgba(59, 130, 246, 0.1);
		}
		100% {
			color: inherit;
		}
	}

	.animate-highlight {
		animation: highlight 2s ease-out forwards;
	}
</style>
