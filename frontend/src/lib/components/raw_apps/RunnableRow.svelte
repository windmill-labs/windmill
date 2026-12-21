<script lang="ts">
	import { Button, CopyButton } from '$lib/components/common'
	import { Code2, Ellipsis, Pencil } from 'lucide-svelte'
	import LanguageIcon from '../common/languageIcons/LanguageIcon.svelte'
	import RunnableIcon from '../RunnableIcon.svelte'
	import { isRunnableByPath } from '../apps/inputType'
	import DropdownV2 from '../DropdownV2.svelte'
	import type { Runnable } from './utils'

	interface Props {
		id: string
		runnable: NonNullable<Runnable>
		isSelected: boolean
		onSelect: () => void
		onDelete: () => void
		onEdit: () => void
	}

	let { id, runnable, isSelected, onSelect, onEdit, onDelete }: Props = $props()

	const source = $derived(isRunnableByPath(runnable) ? runnable : undefined)
	const reference = $derived(`backend.${id}`)
	const title = $derived(
		source
			? `${reference} · Linked ${source.runType === 'hubscript' ? 'Hub script' : source.runType}\n${source.path}`
			: `${reference} · Inline script${runnable.name && runnable.name !== id ? '\n' + runnable.name : ''}`
	)
	let dropdownOpen = $state(false)
</script>

<div class="relative w-full group">
	<Button
		{id}
		{title}
		variant="subtle"
		unifiedSize="sm"
		selected={isSelected}
		btnClasses="w-full justify-start gap-1.5 px-1.5 h-6 group-hover:pr-11 group-focus-within:pr-11 {dropdownOpen
			? 'pr-11'
			: ''}"
		aria-current={isSelected}
		onClick={onSelect}
	>
		<span class="flex shrink-0 items-center justify-center w-4">
			{#if source}
				<RunnableIcon kind={source.runType} path={source.path} size={14} />
			{:else if runnable.inlineScript?.language}
				<LanguageIcon lang={runnable.inlineScript.language} width={14} height={14} />
			{:else}
				<Code2 size={14} />
			{/if}
		</span>
		<span class="truncate text-xs font-normal text-left">{id}</span>
		{#if source}
			<span class="sr-only">Linked {source.runType} {source.path}</span>
		{/if}
	</Button>
	<div
		class="absolute inset-y-0 right-0 flex items-center {dropdownOpen
			? ''
			: 'pointer-events-none opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100'}"
	>
		<CopyButton value={reference} title="Copy reference to {reference}" />
		<DropdownV2
			triggerLabel={`Actions for ${id}`}
			fixedHeight={false}
			items={[
				{
					displayName: 'Edit function details',
					icon: Pencil,
					action: onEdit
				},
				{
					displayName: 'Remove from app',
					action: onDelete,
					type: 'delete'
				}
			]}
			bind:open={dropdownOpen}
		>
			{#snippet buttonReplacement()}
				<span class="flex items-center justify-center rounded-md h-6 w-6 hover:bg-surface-hover">
					<Ellipsis size={15} />
				</span>
			{/snippet}
		</DropdownV2>
	</div>
</div>
