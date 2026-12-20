<script lang="ts">
	import { getContext } from 'svelte'
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import { sendUserToast } from '$lib/toast'
	import ConfirmationModal from '../common/confirmationModal/ConfirmationModal.svelte'
	import { graphBranchIndex, removeBranch } from './branchOps'
	import { dfs } from './dfs'
	import { findModuleInFlow } from './flowTree'
	import type { FlowEditorContext } from './types'

	const ctx = getContext<FlowEditorContext>('FlowEditorContext')
	let pending = $state.raw<{ label: string; steps: string[]; confirm: () => void }>()

	function branchAt(id: string, index: number) {
		const value = findModuleInFlow(ctx.flowStore.val.value, id)?.value
		if (value?.type !== 'branchone' && value?.type !== 'branchall') return
		const at = index - graphBranchIndex(value.type, 0)
		const branch = value.branches[at]
		if (branch) return { branch, label: branch.summary?.trim() || `Branch ${at + 1}` }
	}

	export function request(id: string, index: number, afterDelete?: () => void) {
		const target = branchAt(id, index)
		if (!target || pending) return
		const { branch, label } = target
		const trigger = document.activeElement
		const editor = trigger?.closest('#flow-editor')
		const steps = dfs(branch.modules, (step) => step)
		function confirm() {
			pending = undefined
			// A live edit can put another branch in this slot while the dialog is open.
			const current = branchAt(id, index)?.branch
			const now = current && dfs(current.modules, (step) => step)
			if (
				current !== branch ||
				!now ||
				now.length !== steps.length ||
				now.some((s, i) => s !== steps[i])
			) {
				sendUserToast('The branch changed. Review it before deleting it.', true)
				return
			}
			removeBranch(id, index, ctx)
			refreshStateStore(ctx.flowStore)
			if (afterDelete) return afterDelete()

			// Removing a branch can remount the inspector, including its Add button.
			requestAnimationFrame(() => {
				if (document.activeElement !== document.body && document.activeElement !== trigger) return
				editor?.querySelector<HTMLElement>(`[data-add-branch-for="${CSS.escape(id)}"]`)?.focus()
			})
		}
		if (!steps.length) return confirm()
		pending = { label, steps: steps.map((step) => step.summary || step.id), confirm }
	}
</script>

{#if pending}
	<ConfirmationModal
		open
		title="Delete branch"
		confirmationText="Delete branch"
		onCanceled={() => (pending = undefined)}
		onConfirmed={() => pending?.confirm()}
	>
		<p class="break-words"
			>Delete <strong>{pending.label}</strong> and {pending.steps.length === 1
				? 'its step'
				: `all ${pending.steps.length} steps inside it`}?</p
		>
		<ul class="mt-2 list-disc pl-4 text-sm">
			{#each pending.steps.slice(0, 4) as name, i (i)}
				<li class="break-words">{name}</li>
			{/each}
			{#if pending.steps.length > 4}
				<li>and {pending.steps.length - 4} more</li>
			{/if}
		</ul>
	</ConfirmationModal>
{/if}
