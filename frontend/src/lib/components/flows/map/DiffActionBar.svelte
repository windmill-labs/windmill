<script lang="ts">
	import { DiffIcon } from 'lucide-svelte'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import type { FlowDiffManager } from '../flowDiffManager.svelte'

	interface Props {
		moduleId: string
		moduleAction: ModuleActionInfo | undefined
		diffManager: FlowDiffManager | undefined
	}

	let { moduleId, moduleAction, diffManager }: Props = $props()
</script>

{#if moduleAction?.action === 'modified' && diffManager?.beforeFlow}
	<div class="absolute right-0 left-0 top-0 -translate-y-full flex flex-row z-20">
		<button
			class="p-1 bg-surface hover:bg-surface-hover rounded-t-md text-3xs font-normal flex flex-row items-center gap-1 text-orange-800 dark:text-orange-400"
			onclick={() => diffManager.showModuleDiff(moduleId)}
		>
			<DiffIcon size={14} /> Diff
		</button>
	</div>
{/if}
