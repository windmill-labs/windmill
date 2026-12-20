<script lang="ts">
	import { DiffIcon, Check, X } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import type { FlowDiffManager } from '../flowDiffManager.svelte'
	import type { StateStore } from '$lib/utils'
	import type { OpenFlow } from '$lib/gen'
	import { twMerge } from 'tailwind-merge'

	interface Props {
		moduleId: string
		moduleAction: ModuleActionInfo | undefined
		diffManager: FlowDiffManager | undefined
		flowStore: StateStore<OpenFlow> | undefined
		placement?: 'top' | 'bottom'
	}

	let { moduleId, moduleAction, diffManager, flowStore, placement = 'top' }: Props = $props()
	const edited = $derived(moduleAction?.pending && diffManager?.isManuallyEdited(moduleId))
	const scope = $derived(moduleAction?.pending && diffManager?.reviewScope(moduleId))
	const target = $derived(
		scope === 'settings'
			? 'these settings only. Review nested steps separately'
			: scope === 'subtree'
				? 'this step and its nested steps'
				: 'this step'
	)
</script>

{#if moduleAction && diffManager}
	<div
		class={twMerge(
			'absolute right-0 left-0 flex flex-row z-20',
			placement === 'top' ? 'top-0 -translate-y-full' : 'bottom-0 translate-y-full',
			'justify-between'
		)}
	>
		{#if diffManager.beforeFlow && (moduleAction.action === 'modified' || moduleAction.pending)}
			<Button
				variant="default"
				unifiedSize="2xs"
				startIcon={{ icon: DiffIcon }}
				title="Compare step {moduleId} with the previous version"
				onClick={() => diffManager?.showModuleDiff(moduleId)}
			>
				Diff
			</Button>
		{/if}
		{#if moduleAction?.pending}
			<div
				class={twMerge(
					'flex flex-row gap-0.5 bg-surface',
					placement === 'top' ? 'rounded-t-md' : 'rounded-b-md'
				)}
			>
				<Button
					variant="default"
					unifiedSize="2xs"
					startIcon={{ icon: Check }}
					title="Keep {target}"
					onClick={() => {
						if (flowStore) diffManager?.acceptModule(moduleId, flowStore)
					}}
				>
					{edited
						? 'Keep edits'
						: scope === 'settings'
							? 'Keep settings'
							: scope === 'subtree'
								? 'Keep nested'
								: 'Keep'}
				</Button>
				<Button
					variant="subtle"
					unifiedSize="2xs"
					destructive
					startIcon={{ icon: X }}
					title={edited
						? `Discard your edits and the suggested changes to ${target}`
						: `Reject changes to ${target}`}
					onClick={() => {
						if (flowStore) diffManager?.rejectModule(moduleId, flowStore)
					}}
				>
					{edited
						? 'Revert edits'
						: scope === 'settings'
							? 'Reject settings'
							: scope === 'subtree'
								? 'Reject nested'
								: 'Reject'}
				</Button>
			</div>
		{/if}
	</div>
{/if}
