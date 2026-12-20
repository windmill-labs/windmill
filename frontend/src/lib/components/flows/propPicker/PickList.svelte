<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import { Check, ChevronLeft, ChevronRight, CircleHelp, Folder, Plus, User } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import ExpressionHelp from './ExpressionHelp.svelte'
	import {
		directInputSource,
		type PickFolder,
		type PickItem,
		type PickList,
		type PickSource
	} from './pickList'

	interface Props {
		items: PickItem[]
		summaries?: PickSource['summaries']
		loopDepth?: number
		currentPath?: string
		/** The value whose children the list shows. */
		browsing?: PickList['browsing']
		note?: string
		highlight: number | undefined
		onHighlight: (index: number) => void
		onPick: (item: PickItem) => void
		/** List the children of a row that holds some. Unset where the field cannot browse. */
		onOpen?: (item: PickItem) => void
		/** List a folder of variables or resources: a click on its row. */
		onOpenFolder?: (folder: PickFolder) => void
		onUp?: () => void
		choosingSource?: boolean
		/** The field takes expressions: the list offers a page explaining them. */
		withHelp?: boolean
	}

	let {
		items,
		summaries,
		loopDepth,
		currentPath,
		browsing,
		note,
		highlight,
		onHighlight,
		onPick,
		onOpen,
		onOpenFolder,
		onUp,
		choosingSource = false,
		withHelp = false
	}: Props = $props()

	let helpOpen = $state(false)

	const scrollIntoView = (el: HTMLElement) => el.scrollIntoView({ block: 'nearest' })
</script>

<!-- The rows look like `SelectDropdown`'s. A mousedown here must not take the focus: the field
     keeps it, so typing goes on filtering and the arrows keep moving the highlight. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="flex flex-col min-h-0" onmousedown={(e) => e.preventDefault()}>
	{#if helpOpen}
		<div class="flex items-center border-b px-1 py-1 bg-surface">
			<Button
				variant="subtle"
				unifiedSize="sm"
				startIcon={{ icon: ChevronLeft }}
				btnClasses="font-normal"
				on:click={() => (helpOpen = false)}
			>
				How to connect inputs
			</Button>
		</div>
		<div class="flex-1 min-h-0 overflow-y-auto px-4 py-3 text-xs">
			<ExpressionHelp />
		</div>
	{:else}
		{#if browsing}
			<div class="flex items-center gap-1 border-b px-1 py-1 bg-surface text-xs min-w-0">
				{#if onUp}
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly
						startIcon={{ icon: ChevronLeft }}
						title="Up a level (←)"
						on:click={onUp}
					/>
				{/if}
				<span
					class={twMerge(
						'truncate text-primary min-w-0',
						!choosingSource && 'font-mono',
						!onUp && 'pl-3'
					)}
				>
					{choosingSource
						? (directInputSource(browsing.path, summaries, loopDepth) ?? browsing.path)
						: browsing.path}
				</span>
				<span class="ml-auto shrink-0 pr-3 text-2xs text-hint">{browsing.size}</span>
			</div>
		{/if}
		{#if items.length === 0}
			<div class="py-8 px-4 text-center text-primary text-xs">
				{choosingSource ? 'No matching sources' : 'Nothing to pick yet'}
			</div>
		{/if}
		<ul class="flex-1 flex flex-col overflow-y-auto min-h-0 pb-1">
			{#each items as item, i (item.path)}
				{@const source =
					choosingSource || item.group === 'Results'
						? directInputSource(item.path, summaries, loopDepth)
						: undefined}
				{#if item.group && (i === 0 || items[i - 1].group !== item.group)}
					<li
						class={twMerge(
							'mx-4 pb-1 mb-2 text-xs font-semibold text-primary border-b border-border-light',
							i === 0 ? 'mt-3' : 'mt-6'
						)}
					>
						{item.group}
					</li>
				{/if}
				<li
					class={twMerge(
						'flex items-center',
						i === highlight ? 'bg-surface-secondary dark:bg-surface-tertiary' : ''
					)}
					onpointermove={() => i !== highlight && onHighlight(i)}
					{@attach i === highlight ? scrollIntoView : undefined}
				>
					{#if item.folder}
						{@const FolderIcon = /^u\/[^/]+$/.test(item.folder.path) ? User : Folder}
						{@const folder = item.folder}
						<!-- Drawn like a folder row of `DrillPicker`, the workspace's folder navigation. -->
						<button
							type="button"
							tabindex={-1}
							class="py-2 pl-4 pr-3 min-w-0 flex-1 font-normal text-left text-primary text-xs flex items-center gap-2"
							onclick={() => onOpenFolder?.(folder)}
						>
							<FolderIcon size={12} class="shrink-0 text-secondary" />
							<span class="min-w-0 flex-1 truncate font-mono">{folder.name}</span>
							<span class="shrink-0 text-2xs text-hint">{folder.size}</span>
							<ChevronRight size={12} class="shrink-0 text-secondary" />
						</button>
					{:else}
						<button
							type="button"
							aria-current={currentPath === item.path ? 'true' : undefined}
							tabindex={-1}
							class={twMerge(
								'py-2 pl-4 min-w-0 flex-1 font-normal text-left text-primary text-xs flex items-baseline gap-2',
								item.drill && onOpen ? 'pr-1' : 'pr-4'
							)}
							onclick={() => onPick(item)}
						>
							<div class="min-w-0 flex-1">
								{#if item.addsFlowInput !== undefined}
									<div class="truncate">Ask when the flow runs</div>
									<div class="font-mono truncate text-2xs text-secondary">{item.path}</div>
								{:else}
									{#if source}
										<div class="truncate" title={choosingSource ? item.path : source}>{source}</div>
									{/if}
									{#if !choosingSource || !source}
										<div class="font-mono truncate {source ? 'text-2xs text-secondary' : ''}">
											{item.path}
										</div>
									{/if}
									{#if item.subtitle && (!source || item.group === 'Flow input')}
										<div class="text-2xs text-secondary truncate">{item.subtitle}</div>
									{/if}
								{/if}
							</div>
							{#if currentPath === item.path}
								<Check size={14} class="shrink-0 text-accent" />
							{/if}
							{#if item.addsFlowInput !== undefined}
								<Plus size={14} class="shrink-0" />
							{/if}
							{#if item.preview}
								<span class="shrink-0 max-w-[45%] truncate font-mono text-2xs text-hint">
									{item.preview}
								</span>
							{/if}
						</button>
						{#if item.drill && onOpen}
							<Button
								variant="subtle"
								unifiedSize="xs"
								iconOnly
								startIcon={{ icon: ChevronRight }}
								title="Open (Tab)"
								wrapperClasses="mr-2 shrink-0"
								on:click={() => onOpen(item)}
							/>
						{/if}
					{/if}
				</li>
			{/each}
		</ul>
		{#if note}
			<div class="border-t px-4 py-1.5 text-2xs text-hint">{note}</div>
		{/if}
		{#if withHelp}
			<div class="flex items-center gap-1.5 border-t bg-surface px-3 py-1.5 text-2xs text-hint">
				<CircleHelp size={12} class="shrink-0" />
				{#if !choosingSource}
					<span>Pick a value, or type an expression.</span>
				{/if}
				<button
					type="button"
					class="{choosingSource
						? ''
						: 'ml-auto'} underline underline-offset-2 hover:text-secondary"
					onclick={() => (helpOpen = true)}
				>
					How to connect inputs
				</button>
			</div>
		{/if}
	{/if}
</div>
