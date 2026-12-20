<script lang="ts">
	import { getContext } from 'svelte'
	import { Check, ChevronDown, Pencil, Sparkles, Undo2, X } from 'lucide-svelte'
	import { Button, ListRow } from '$lib/components/common'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { sendUserToast } from '$lib/toast'
	import { DUPLICATE_MODULE_PREFIX, NEW_MODULE_PREFIX } from '../flowDiff'
	import type { FlowDiffManager } from '../flowDiffManager.svelte'
	import { describeStepChange } from '../stepReview'
	import { reviewFieldLabel } from '../flowReviewFields'
	import { findModuleInFlow } from '../flowTree'
	import type { FlowEditorContext } from '../types'

	let { review, compact = false }: { review: FlowDiffManager; compact?: boolean } = $props()
	const { flowStore, selectionManager } = getContext<FlowEditorContext>('FlowEditorContext')
	let open = $state(false)
	let beforeDeploy = $state(false)
	const changes = $derived.by(() =>
		Object.entries(review.moduleActions)
			.filter(([, change]) => change.pending)
			.map(([key, change]) => {
				const removed = change.action === 'removed' || change.action === 'shadowed'
				const id =
					key.startsWith(DUPLICATE_MODULE_PREFIX) && removed
						? key.slice(DUPLICATE_MODULE_PREFIX.length)
						: key.startsWith(NEW_MODULE_PREFIX) && change.action === 'added'
							? key.slice(NEW_MODULE_PREFIX.length)
							: key
				const before = review.beforeFlow && findModuleInFlow(review.beforeFlow.value, id)
				const after = !removed && findModuleInFlow(flowStore.val.value, id)
				const summary = (after || before)?.summary
				const scope = review.reviewScope(key)
				const edited = review.isManuallyEdited(key)
				const revised = review.revisedByAi(key)
				const field = reviewFieldLabel(key)
				const name = field ?? (id === 'Input' ? 'Flow inputs' : summary || `Step ${id}`)
				const action = removed ? 'Removed' : change.action === 'added' ? 'Added' : 'Changed'
				const details =
					review.flowFields[key]?.description ??
					(before && after && change.action === 'modified' ? describeStepChange(before, after) : '')
				const description = [
					edited ? 'Edited by you' : revised ? 'AI revised your edit' : '',
					details || action,
					scope === 'subtree'
						? 'includes nested steps'
						: scope === 'settings'
							? 'settings only'
							: ''
				]
					.filter(Boolean)
					.join(' · ')
				return { key, id, name, description, edited, revised, canEdit: !removed && !field }
			})
	)
	const manual = $derived(changes.filter((change) => change.edited).length)

	export function requestReview() {
		beforeDeploy = true
		open = true
	}

	function rejectSuggestions() {
		if (review.rejectAll(flowStore)) {
			sendUserToast('Your edits are still open for review.')
		}
	}
</script>

{#if changes.length}
	<Popover
		placement="bottom-end"
		bind:isOpen={
			() => open,
			(v) => {
				open = v
				if (!v) beforeDeploy = false
			}
		}
		triggerAttrs={{
			'aria-label': `Review ${changes.length} AI ${changes.length === 1 ? 'change' : 'changes'}`
		}}
		class="flex h-7 shrink-0 items-center gap-1.5 rounded-md border bg-surface px-2 text-xs font-medium text-primary hover:bg-surface-hover"
		contentClasses="w-[min(26rem,94vw)] border overflow-hidden"
	>
		{#snippet trigger()}
			<Sparkles size={14} class="text-secondary" />
			{#if !compact}Review{/if}
			{changes.length}
			{#if !compact}<ChevronDown size={12} class="text-secondary" />{/if}
		{/snippet}
		{#snippet content()}
			<div class="flex flex-col max-h-[min(65vh,32rem)]">
				<div class="px-3 py-2">
					<div class="text-sm font-semibold text-emphasis"
						>{beforeDeploy ? 'Review before deploying' : 'AI changes'}</div
					>
					<p class="text-xs text-secondary mt-1">
						{beforeDeploy
							? 'Decide what to keep, then return to deployment.'
							: 'Select a change to see what’s different.'}
					</p>
				</div>
				<div class="min-h-0 overflow-auto px-1 pb-1">
					{#each changes as change (change.key)}
						<ListRow
							onClick={() => {
								open = false
								review.showModuleDiff(change.key)
							}}
						>
							{#snippet title()}{change.name}{/snippet}
							{#snippet subtitle()}{change.description}{/snippet}
							{#snippet trailing()}
								<div class="flex shrink-0 items-center gap-0.5">
									{#if change.canEdit}
										<Button
											variant="subtle"
											unifiedSize="xs"
											iconOnly
											startIcon={{ icon: Pencil }}
											title="Edit {change.name}"
											onClick={() => {
												open = false
												selectionManager.selectId(change.id, { openPanel: true })
											}}
										/>
									{/if}
									<Button
										variant="subtle"
										unifiedSize="xs"
										iconOnly
										startIcon={{ icon: Check }}
										title={change.edited
											? `Keep your edits to ${change.name}`
											: `Keep changes to ${change.name}`}
										onClick={() => review.acceptModule(change.key, flowStore)}
									/>
									<Button
										variant="subtle"
										unifiedSize="xs"
										iconOnly
										startIcon={{ icon: X }}
										title={change.edited
											? `Revert your edits and the AI changes to ${change.name}`
											: change.revised
												? `Restore your edits to ${change.name}`
												: `Reject changes to ${change.name}`}
										onClick={() => review.rejectModule(change.key, flowStore)}
									/>
								</div>
							{/snippet}
						</ListRow>
					{/each}
				</div>
				<div class="flex flex-wrap items-center justify-end gap-1 border-t px-2 py-2">
					{#if review.canUndoReview}
						<Button
							variant="subtle"
							unifiedSize="xs"
							title={review.undoReviewTitle}
							wrapperClasses="mr-auto"
							startIcon={{ icon: Undo2 }}
							onClick={() => review.undoReview(flowStore)}>Undo</Button
						>
					{/if}
					{#if manual < changes.length}
						<Button
							variant="subtle"
							unifiedSize="sm"
							onClick={rejectSuggestions}
							title={manual ? 'Keep your edits for separate review' : 'Reject all pending changes'}
						>
							{manual ? 'Reject AI edits only' : 'Reject all'}
						</Button>
					{/if}
					<Button variant="default" unifiedSize="sm" onClick={() => review.acceptAll(flowStore)}
						>Keep all</Button
					>
				</div>
			</div>
		{/snippet}
	</Popover>
{:else if review.canUndoReview}
	<Button
		variant="subtle"
		unifiedSize="sm"
		startIcon={{ icon: Undo2 }}
		iconOnly={compact}
		title={review.undoReviewTitle}
		onClick={() => review.undoReview(flowStore)}>Undo last decision</Button
	>
{/if}
