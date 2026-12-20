<script lang="ts">
	import BranchRemoval from '../BranchRemoval.svelte'
	import { Alert, Badge, Tab, Tabs } from '$lib/components/common'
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
	import StepSettingsBadges from './StepSettingsBadges.svelte'
	import { tick, untrack } from 'svelte'

	import type { BranchOne, FlowModule } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'
	import BranchPredicateEditor from './BranchPredicateEditor.svelte'
	import FlowRunSettings from './FlowRunSettings.svelte'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import { push } from '$lib/history.svelte'
	import {
		addChoiceBranches,
		checkRouting,
		quoteOptions,
		type RoutingCheck
	} from '../aiDecisionBranching'
	import StepIdBadge from './StepIdBadge.svelte'
	import StepTestButton from '../testing/StepTestButton.svelte'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'

	interface Props {
		flowModule: FlowModule
		previousModule: FlowModule | undefined
		parentModule: FlowModule | undefined
		noEditor: boolean
		enableAi?: boolean
	}

	let {
		flowModule = $bindable(),
		previousModule,
		parentModule,
		noEditor,
		enableAi = false
	}: Props = $props()

	const value = $derived(flowModule.value as BranchOne)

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

	const { flowStore, history } = getContext<FlowEditorContext>('FlowEditorContext')

	function addBranch() {
		addBranchOp(flowModule.id, { flowStore, history })
		refreshStateStore(flowStore)
	}
	let branchRemoval: BranchRemoval
	function removeBranch(arrayIndex: number) {
		branchRemoval.request(flowModule.id, graphBranchIndex(value.type, arrayIndex))
	}

	// Kept in step with the AI decision questions its branches were generated from.
	let routingChecks = $derived(checkRouting(flowStore.val, flowModule))

	function addMissing(check: RoutingCheck) {
		push(history, flowStore.val)
		addChoiceBranches(flowModule, check.decisionId, check.question, check.kind, check.missing)
		refreshStateStore(flowStore)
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

	useUiIntent(`branchone-${flowModule.id}`, {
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

<div class="h-full" id="flow-editor-branch-one-wrapper">
	<FlowCard
		{noEditor}
		title="Choose a path"
		flowModuleValue={flowModule.value}
		bind:summary={flowModule.summary}
		subtitle="Only the first matching branch runs."
		subtitleDocLink="https://www.windmill.dev/docs/flows/flow_branches#branch-one"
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
					<section>
						<div class="flex flex-col gap-3">
							{#each routingChecks as check (JSON.stringify([check.decisionId, check.question]))}
								{#if check.missing.length > 0}
									<Alert
										type="info"
										size="xs"
										title="{check.missing.length === 1
											? 'An option has'
											: 'Options have'} no branch yet: {quoteOptions(check.missing)}"
										actions={[
											{
												label: check.missing.length === 1 ? 'Add branch' : 'Add branches',
												onClick: () => addMissing(check)
											}
										]}
									>
										From the {check.question} question of <StepIdBadge id={check.decisionId} />
									</Alert>
								{/if}
								{#each check.stale as stale (stale.index)}
									<Alert
										type="warning"
										size="xs"
										title="Branch {stale.index + 1} handles {quoteOptions([
											stale.option
										])}, which is no longer an option"
										actions={[{ label: 'Remove branch', onClick: () => removeBranch(stale.index) }]}
									>
										The {check.question} question of <StepIdBadge id={check.decisionId} /> no longer
										offers it.
									</Alert>
								{/each}
							{/each}
							<!-- The drag handle disables dragging between gestures. The form controls inside
							     the list must remain enabled for keyboard and assistive technology users. -->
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
									<!-- The handle and the delete button each own a column, so the predicate
									     below lines up with the summary instead of running under them. -->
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
										<div class="col-start-2 pt-2">
											<BranchPredicateEditor
												branch={item.branch}
												parentModule={flowModule}
												{previousModule}
												{enableAi}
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
								onClick={addBranch}
							>
								Add branch
							</Button>
							<div class="flex items-center gap-2 rounded-md bg-surface-tertiary p-3 shadow-sm">
								<Badge color="blue" class="text-xs">Otherwise</Badge>
								<p class="text-xs text-secondary">Runs if no condition matches</p>
							</div>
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
