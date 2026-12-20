<script lang="ts">
	import BranchRemoval from '../BranchRemoval.svelte'
	import { Badge, Tab, Tabs } from '$lib/components/common'
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import { GripVertical, Plus, Trash2 } from 'lucide-svelte'
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import {
		addBranch as addBranchOp,
		reorderBranches as reorderBranchesOp,
		graphBranchIndex
	} from '../branchOps'
	import Button from '$lib/components/common/button/Button.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { dragHandle, dragHandleZone } from '@windmill-labs/svelte-dnd-action'
	import { randomUUID } from '$lib/utils/uuid'
	import Toggle from '$lib/components/Toggle.svelte'
	import StepSettingsBadges from './StepSettingsBadges.svelte'
	import { tick, untrack } from 'svelte'

	import type { BranchAll, FlowModule } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'
	import FlowRunSettings from './FlowRunSettings.svelte'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import { parallelismInput } from './parallelismInput'
	import InputTransformForm from '$lib/components/InputTransformForm.svelte'
	import PropPickerWrapper from '../propPicker/PropPickerWrapper.svelte'
	import { getStepPropPicker } from '../previousResults'
	import { emptySchema } from '$lib/utils'
	import { slideDynamic } from '$lib/transitions'
	import StepTestButton from '../testing/StepTestButton.svelte'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'

	interface Props {
		noEditor: boolean
		flowModule: FlowModule
		previousModule: FlowModule | undefined
		parentModule: FlowModule | undefined
	}

	let { noEditor, flowModule = $bindable(), previousModule, parentModule }: Props = $props()

	let value = $state(flowModule.value as BranchAll)
	$effect(() => {
		value = flowModule.value as BranchAll
	})

	// dnd needs a stable id per item; branches have none and must not gain one (it would
	// land in the saved flow), so ids are held beside them, keyed by object identity.
	const branchIds = new WeakMap<object, string>()
	function idFor(branch: object): string {
		let id = branchIds.get(branch)
		if (!id) {
			id = randomUUID()
			branchIds.set(branch, id)
		}
		return id
	}

	let items = $state(untrack(() => value.branches.map((b) => ({ id: idFor(b), branch: b }))))
	// dnd owns `items` for the length of a gesture: mid-drag it holds a shadow placeholder
	// alongside the real entries, so rebuilding from `value.branches` there would splice a
	// second copy of the dragged branch into the list (duplicate keys).
	let dragging = false

	$effect(() => {
		const next = value.branches.map((b) => ({ id: idFor(b), branch: b }))
		// untrack: this reads and writes `items`, which would otherwise re-invalidate itself.
		untrack(() => {
			if (dragging) return
			const same = next.length === items.length && next.every((it, i) => it.id === items[i].id)
			if (!same) items = next
		})
	})

	function handleConsider(e: CustomEvent<{ items: typeof items }>) {
		dragging = true
		items = e.detail.items
	}
	function handleFinalize(e: CustomEvent<{ items: typeof items }>) {
		items = e.detail.items
		reorderBranchesOp(
			flowModule.id,
			items.map((it) => it.branch),
			{ flowStore, history }
		)
		dragging = false
	}

	const { flowStore, flowStateStore, history, previewArgs } =
		getContext<FlowEditorContext>('FlowEditorContext')

	const parallelismArg = $derived(parallelismInput(value))

	const DEFAULT_PARALLELISM = 2
	let parallelismSchema = $state(emptySchema())
	parallelismSchema.properties['parallelism'] = { type: 'integer' }
	const parallelismCapped = $derived(value.parallelism != undefined)
	let stepPropPicker = $derived(
		getStepPropPicker(
			flowStateStore.val,
			parentModule,
			previousModule,
			flowModule.id,
			flowStore.val,
			previewArgs.val,
			false
		)
	)

	function addBranch() {
		addBranchOp(flowModule.id, { flowStore, history })
		refreshStateStore(flowStore)
	}
	let branchRemoval: BranchRemoval
	function removeBranch(arrayIndex: number) {
		branchRemoval.request(flowModule.id, graphBranchIndex(value.type, arrayIndex))
	}

	let runSettings: FlowRunSettings | undefined = $state(undefined)
	const session = getFlowTestSession()
	let localTab = $state('branches')
	// The tab is the one every step panel shares in the flow editor. A branch step has no tab
	// for a step's inputs or result, which both show its first one, and "settings" counts only
	// when it was opened on this step.
	const selectedTab = $derived(
		!session
			? localTab
			: session.tab === 'settings' && session.settingsFor === flowModule.id
				? 'settings'
				: 'branches'
	)
	function selectTab(tab: string) {
		// A click on the tab already shown must not turn a shared "result" into "inputs".
		if (tab === selectedTab) return
		localTab = tab
		if (!session) return
		session.tab = tab === 'settings' ? 'settings' : 'inputs'
		if (tab === 'settings') session.settingsFor = flowModule.id
	}

	useUiIntent(`branchall-${flowModule.id}`, {
		openTab: async (tab) => {
			// Every setting the intent can name lives in the other tab, which only mounts
			// `runSettings` once selected.
			selectTab('settings')
			await tick()
			runSettings?.openSetting(tab)
		}
	})
</script>

<BranchRemoval bind:this={branchRemoval} />

{#snippet parallelismToggle()}
	<Toggle
		size="xs"
		textClass="text-xs font-normal text-primary"
		checked={parallelismCapped}
		on:change={({ detail }) => {
			value.parallelism = detail ? { type: 'static', value: DEFAULT_PARALLELISM } : undefined
		}}
		options={{
			right: 'Limit concurrent branches',
			rightTooltip:
				'Cap how many branches run at once. The others wait and start as running ones finish. Without a cap every branch starts at once.',
			rightDocumentationLink: 'https://www.windmill.dev/docs/flows/flow_branches#branch-all'
		}}
	/>
{/snippet}

<div class="h-full flex flex-col w-full" id="flow-editor-branch-all-wrapper">
	<FlowCard
		{noEditor}
		title="Run all branches"
		flowModuleValue={flowModule.value}
		bind:summary={flowModule.summary}
		subtitle="Every branch runs. Their results are collected in a list."
		subtitleDocLink="https://www.windmill.dev/docs/flows/flow_branches#branch-all"
	>
		{#snippet header()}
			<StepTestButton mod={flowModule} kind="branch" />
		{/snippet}
		<div class="flex h-full min-h-0 flex-col">
			<Tabs bind:selected={() => selectedTab, selectTab} wrapperClass="shrink-0">
				<Tab value="branches" label="Branches" />
				<Tab value="settings" label="Run settings">
					{#snippet extra()}
						<StepSettingsBadges {flowModule} />
					{/snippet}
				</Tab>
			</Tabs>

			<div
				class="flex min-h-0 flex-1 flex-col gap-6 overflow-auto p-4"
				style="scrollbar-gutter: stable"
			>
				{#if selectedTab === 'branches'}
					<section class="flex w-full flex-col gap-4">
						<div>
							<section
								role="list"
								aria-label="Branch order"
								class="flex flex-col gap-3"
								use:dragHandleZone={{
									items,
									flipDurationMs: 150,
									dropTargetStyle: {},
									autoAriaDisabled: true
								}}
								onconsider={handleConsider}
								onfinalize={handleFinalize}
							>
								{#each items as item, i (item.id)}
									<!-- The handle and the delete button each own a column, so the row below
									     lines up with the summary instead of running under them. -->
									<div
										role="listitem"
										class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-0 rounded-md bg-surface-tertiary p-3 shadow-sm"
									>
										<!-- svelte-ignore a11y_no_static_element_interactions -->
										<div
											class="-m-1 cursor-move p-1 text-tertiary hover:text-primary focus-visible:text-primary"
											use:dragHandle
											aria-label="Reorder branch {i + 1}"
											title="Drag to reorder, or press Space and use the arrow keys"
										>
											<GripVertical size={16} />
										</div>
										<div class="flex min-w-0 items-center gap-2">
											<Badge color="blue" class="text-xs">Branch {i + 1}</Badge>
											<TextInput
												size="sm"
												class="grow"
												bind:value={
													() => item.branch.summary ?? '', (v) => (item.branch.summary = String(v))
												}
												inputProps={{
													placeholder: 'Branch name',
													'aria-label': `Branch ${i + 1} name`
												}}
											/>
										</div>
										<Button
											unifiedSize="sm"
											variant="subtle"
											destructive
											iconOnly
											startIcon={{ icon: Trash2 }}
											title="Delete branch {i + 1}"
											on:click={() => removeBranch(i)}
										/>
										<div class="col-start-2 py-2">
											<Toggle
												size="xs"
												textClass="text-xs font-normal text-primary"
												bind:checked={
													() => item.branch.skip_failure ?? false,
													(checked) => (item.branch.skip_failure = checked)
												}
												options={{
													right: 'Skip failure'
												}}
											/>
										</div>
									</div>
								{/each}
							</section>
							<Button
								data-add-branch-for={flowModule.id}
								unifiedSize="sm"
								variant="default"
								startIcon={{ icon: Plus }}
								wrapperClasses="mt-4 self-start"
								on:click={addBranch}
							>
								Add branch
							</Button>
						</div>
						<div>
							<label
								for="branchall-parallel-{flowModule.id}"
								class="mb-2 block w-fit cursor-pointer text-xs font-semibold text-emphasis"
							>
								Run in parallel
							</label>
							<Toggle
								id="branchall-parallel-{flowModule.id}"
								bind:checked={() => value.parallel ?? true, (checked) => (value.parallel = checked)}
								on:change={({ detail }) => {
									// An absent `parallelism` means "no cap" to the worker.
									if (!detail) value.parallelism = undefined
								}}
								options={{
									right: 'All branches run in parallel'
								}}
							/>
							{#if value.parallel !== false}
								<div class="mt-2 pl-9" transition:slideDynamic>
									<PropPickerWrapper
										dropdown
										noPadding
										pickableProperties={stepPropPicker.pickableProperties}
									>
										<!-- Keyed on the toggle: the form seeds its static/expression mode once. -->
										{#key parallelismCapped}
											<InputTransformForm
												bind:arg={() => parallelismArg, (v) => (value.parallelism = v)}
												argName="parallelism"
												noNewFlowInput
												collapsed={!parallelismCapped}
												header={parallelismToggle}
												schema={parallelismSchema}
												argExtra={{ min: 1, step: 1 }}
												animateAppear
												extraLib={stepPropPicker.extraLib}
												pickableProperties={stepPropPicker.pickableProperties}
												previousModuleId={previousModule?.id}
											/>
										{/key}
									</PropPickerWrapper>
								</div>
							{/if}
						</div>
					</section>
				{:else}
					<FlowRunSettings
						embedded
						loopSubset
						bind:this={runSettings}
						bind:flowModule
						{parentModule}
						{previousModule}
						selectedId={flowModule.id}
					/>
				{/if}
			</div>
		</div>
	</FlowCard>
</div>
