<script lang="ts">
	import { untrack } from 'svelte'
	import { Popover } from '$lib/components/meltComponents'
	import { X } from 'lucide-svelte'
	import { ContextIconMap, runContextLabel, type ContextElement } from './context'
	import { twMerge } from 'tailwind-merge'
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import FlowModuleIcon from '$lib/components/flows/FlowModuleIcon.svelte'
	import type { FlowModule } from '$lib/gen'
	import { getFileIcon } from '$lib/components/icons/fileIcon'
	import ItemIcon from '$lib/components/common/table/ItemIcon.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	interface Props {
		contextElement: ContextElement
		deletable?: boolean
		onDelete?: () => void
		/** Render context-picker / inspector picks (see COMPACT_TYPES) in a smaller
		 * size — used above a sent message; the composer keeps every badge the
		 * same size. */
		compact?: boolean
	}

	let { contextElement, deletable = false, onDelete, compact = false }: Props = $props()

	// Context-picker / inspector picks that render smaller above a sent message
	// (the composer keeps every badge the same size).
	const COMPACT_TYPES = new Set([
		'app_dom_selector',
		'code_piece',
		'flow_module_code_piece',
		'workspace_app',
		'workspace_agent',
		'workspace_script',
		'workspace_flow',
		'attached_file'
	])
	const icon = ContextIconMap[untrack(() => contextElement).type]
	const operatingWorkspace = useOperatingWorkspace()
	let showDelete = $state(false)

	const isDeletable = $derived(deletable && contextElement.deletable !== false)
</script>

<Popover>
	{#snippet trigger()}
		{@const label =
			contextElement.type === 'workspace_run'
				? runContextLabel(contextElement)
				: contextElement.title}
		{@const small = compact && COMPACT_TYPES.has(contextElement.type)}
		{@const iconSize = small ? 12 : 16}
		<div
			class={twMerge(
				'border rounded-md flex flex-row items-center text-primary font-normal cursor-default hover:bg-surface-hover hover:cursor-pointer max-w-48 bg-surface',
				small ? 'px-1 py-0 gap-0.5 text-2xs' : 'px-1 py-0.5 gap-1 text-xs'
			)}
			onmouseenter={() => (showDelete = true)}
			onmouseleave={() => (showDelete = false)}
			aria-label="Context element"
			role="button"
			tabindex={0}
		>
			<button onclick={isDeletable ? onDelete : undefined} class:cursor-default={!isDeletable}>
				{#if showDelete && isDeletable}
					<X size={iconSize} />
				{:else if contextElement.type === 'flow_module_code_piece'}
					<FlowModuleIcon module={contextElement as FlowModule} size={iconSize} />
				{:else if contextElement.type === 'attached_file'}
					{@const fileIcon = getFileIcon(contextElement.title)}
					{@const FileIconComponent = fileIcon.icon}
					<FileIconComponent size={iconSize} class={fileIcon.className ?? ''} />
				{:else if contextElement.type === 'workspace_app'}
					<ItemIcon
						kind="raw_app"
						path={contextElement.path}
						icon={contextElement.icon}
						workspace={$operatingWorkspace}
						size={iconSize}
					>
						{#snippet fallback()}
							{@const SvelteComponent = icon}
							<SvelteComponent size={iconSize} />
						{/snippet}
					</ItemIcon>
				{:else}
					{@const SvelteComponent = icon}
					<SvelteComponent size={iconSize} />
				{/if}
			</button>
			<span class="truncate" title={label}>{label}</span>
		</div>
	{/snippet}
	{#snippet content()}
		{#if contextElement.type === 'code_piece' || contextElement.type === 'flow_module_code_piece'}
			<div class="max-w-96 max-h-[300px] text-xs overflow-auto">
				<HighlightCode
					language={contextElement.lang}
					code={contextElement.content}
					className="w-full p-2 "
				/>
			</div>
		{:else if contextElement.type === 'app_dom_selector'}
			<div class="p-2 max-w-96 text-xs overflow-auto">
				<div class="text-tertiary mb-1">Selected preview element</div>
				<div class="font-mono break-all">{contextElement.selector}</div>
			</div>
		{:else if contextElement.type === 'attached_file'}
			<div class="p-2 max-w-96 max-h-[300px] text-xs overflow-auto">
				<pre class="whitespace-pre-wrap break-words font-mono text-2xs"
					>{contextElement.content.length > 5000
						? contextElement.content.slice(0, 5000) + '\n…'
						: contextElement.content}</pre
				>
			</div>
		{/if}
	{/snippet}
</Popover>
