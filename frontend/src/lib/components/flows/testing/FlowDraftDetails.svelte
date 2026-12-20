<script lang="ts">
	import { getContext, onMount } from 'svelte'
	import { Braces, ChevronRight, TextCursorInput, Pin } from 'lucide-svelte'
	import { Button, Kbd } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import RunInputs from '$lib/components/runs/RunInputs.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { DynamicInput, isMac, type Item } from '$lib/utils'
	import { collectFlowNodes } from '../flowTree'
	import type { FlowEditorContext } from '../types'
	import FlowExecutionDetails from './FlowExecutionDetails.svelte'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { draftInputValues } from './flowTestInputs'
	import { summarizeInputs } from './runLabel'
	import { savedInputItems } from './savedInputs.svelte'
	import FlowInput from '../content/FlowInput.svelte'

	let {
		noEditor = false,
		flowModuleSchemaMap,
		disabledInputs = false,
		openInputs = false
	}: {
		noEditor?: boolean
		flowModuleSchemaMap?: import('../map/FlowModuleSchemaMap.svelte').default
		disabledInputs?: boolean
		openInputs?: boolean
	} = $props()

	const {
		flowStore,
		previewArgs,
		selectionManager,
		initialPathStore,
		opWorkspace,
		detailPage,
		flowInputEditorState,
		overview
	} = getContext<FlowEditorContext>('FlowEditorContext')
	const inputsLabel = 'Inputs'
	const session = getFlowTestSession()
	const role = useRoleCapabilities()
	const operatingWorkspace = useOperatingWorkspace()
	const workspace = $derived(opWorkspace?.() ?? $operatingWorkspace)
	// SchemaForm can reorder the properties of the schema it is given.
	const schema = $derived($state.snapshot(flowStore.val.schema))
	// A run of the deployed flow only uses the pins set for every run.
	const pins = $derived(
		collectFlowNodes(flowStore.val.value).filter(
			({ module }) => module.mock?.enabled && !(detailPage && module.mock.preview_only)
		)
	)
	let form = $state<HTMLDivElement>()
	let isValid = $state(true)
	// With a run on screen the inputs fold into one line, so the run sits right under the details.
	// They open in place until the next run, and whenever Test flow points at one of them.
	let openedFor = $state<string>()
	const formOpen = $derived(
		!session?.visibleRunId ||
			openedFor === session.visibleRunId ||
			session.showInputErrors ||
			openInputs
	)

	// The flow's page keeps its saved inputs one pick away from the form, as its Inputs library did.
	async function inputOptions(): Promise<Item[]> {
		return [
			{
				displayName: 'Fill inputs…',
				description: 'From past runs, saved inputs or JSON',
				icon: TextCursorInput,
				action: () => flowInputEditorState.set({ action: 'fill' })
			},
			{
				displayName: 'Edit as JSON…',
				icon: Braces,
				action: () => flowInputEditorState.set({ action: 'values' })
			},
			...(await savedInputItems({
				flowStore,
				previewArgs,
				session,
				workspace,
				path: $initialPathStore
			}))
		]
	}

	// The graph's input node opens Flow details on its inputs.
	function scrollToInputs(node: HTMLElement) {
		if (openInputs) node.scrollIntoView({ block: 'nearest' })
	}

	onMount(() => {
		// In the editor the Inputs row is the flow's input form, which registers itself.
		if (!session || !detailPage) return
		// Test flow checks and focuses the form on screen, so a missing input is shown here.
		const registration = () => ({ element: form, valid: isValid })
		session.inputForm = registration
		return () => {
			if (session.inputForm === registration) session.inputForm = undefined
		}
	})
</script>

<div class="flex flex-col gap-4 text-xs text-primary">
	<!-- With an editor, the description is the card's subtitle. -->
	{#if noEditor && flowStore.val.description?.trim()}
		<p class="whitespace-pre-wrap leading-snug text-secondary">{flowStore.val.description}</p>
	{/if}
	<div class="flex min-w-0 flex-col gap-1">
		<FlowExecutionDetails />
		{#if session && (session.hasInputs || !detailPage) && !flowStore.val.value.chat_input_enabled}
			{#if !formOpen}
				<Button
					variant="subtle"
					unifiedSize="sm"
					wrapperClasses="w-full"
					btnClasses="w-full min-w-0 justify-start px-1 h-7 font-normal"
					startIcon={{ icon: TextCursorInput, classes: 'text-secondary' }}
					title={detailPage ? 'Show the inputs' : 'Show the test inputs'}
					onClick={() => (openedFor = session.visibleRunId)}
				>
					<span class="w-20 shrink-0 text-left text-secondary">{inputsLabel}</span>
					<span class="min-w-0 grow truncate text-left text-primary"
						>{summarizeInputs(previewArgs.val, flowStore.val.schema) ?? 'None set'}</span
					>
					<span class="shrink-0 text-secondary">{$role.run ? 'Edit' : 'Show'}</span>
				</Button>
			{/if}
			<!-- Hidden rather than unmounted: Test flow checks and focuses this form, and opens it
			     by setting `showInputErrors` just before it looks for a field. -->
			{#if !detailPage}
				<div class={formOpen ? 'block' : 'hidden'} {@attach scrollToInputs}>
					{#key session.inputRevision}
						<FlowInput inline {noEditor} disabled={disabledInputs} {flowModuleSchemaMap} />
					{/key}
				</div>
			{:else}
				<div class={['min-w-0 items-start gap-2 px-1', formOpen ? 'flex' : 'hidden']}>
					<div class="flex h-7 shrink-0 items-center gap-2">
						<TextCursorInput size={14} class="shrink-0 text-secondary" />
						<span class="flex w-20 items-center gap-1 text-secondary">
							{inputsLabel}
							{#if detailPage && $role.run}
								<DropdownV2
									fixedHeight={false}
									class="size-6 justify-center rounded-md text-primary hover:bg-surface-hover focus-visible:ring-2"
									placement="bottom-start"
									triggerLabel="Input options"
									items={inputOptions}
								/>
							{/if}
						</span>
					</div>
					<div class="min-w-0 grow pt-1">
						{#if $role.run}
							<div bind:this={form}>
								{#key session.inputRevision}
									<SchemaForm
										compact
										noVariablePicker
										{workspace}
										{schema}
										bind:args={previewArgs.val}
										bind:isValid
										shouldDispatchChanges={!!overview?.inputsChanged}
										on:change={() => overview?.inputsChanged?.()}
										deferRequired={!session.showInputErrors}
										helperScript={DynamicInput.flowHelperScript(
											schema?.['x-windmill-dyn-select-code'],
											schema?.['x-windmill-dyn-select-lang'],
											$initialPathStore,
											!$role.code
										)}
									/>
								{/key}
							</div>
							<span
								class="hidden items-center justify-end gap-1 text-2xs text-secondary sm:flex [@media(pointer:coarse)]:hidden"
							>
								<Kbd small isModifier>{isMac() ? '⌘' : 'Ctrl'}</Kbd><Kbd small>Enter</Kbd>
								{detailPage
									? 'to run'
									: session.testThrough
										? `to test up to ${session.testThrough}`
										: 'to test'}
							</span>
						{:else}
							<RunInputs
								cardClass="p-3"
								args={draftInputValues(flowStore.val.schema, previewArgs.val)}
								schema={flowStore.val.schema}
							/>
						{/if}
					</div>
				</div>
			{/if}
		{/if}
		{#if pins.length}
			<div class="flex min-w-0 items-start gap-2 px-1">
				<div
					class="flex h-7 shrink-0 items-center gap-2"
					title={detailPage
						? 'Runs use the pinned result of these steps instead of running them'
						: 'Tests use the pinned result of these steps instead of running them'}
				>
					<Pin size={14} class="shrink-0 text-secondary" />
					<span class="w-20 text-secondary">Pinned</span>
				</div>
				<ul class="flex min-w-0 grow flex-col" aria-label="Pinned steps">
					{#each pins as { module } (module.id)}
						<li>
							<Button
								variant="subtle"
								unifiedSize="sm"
								wrapperClasses="w-full"
								btnClasses="w-full min-w-0 justify-start px-1 h-7 font-normal"
								endIcon={{ icon: ChevronRight, classes: 'text-secondary' }}
								onClick={() => selectionManager.selectId(module.id, { openPanel: true })}
							>
								<span class="grow truncate text-left text-primary"
									>{module.summary || module.id}</span
								>
							</Button>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>
	{#if !$role.run}
		<p class="text-secondary">Your role cannot run flows in this workspace.</p>
	{/if}
</div>
