<script lang="ts">
	import { apiPath } from '$lib/apiPathParams'
	import ObjectViewer from './ObjectViewer.svelte'

	import { copyToClipboard, truncate } from '$lib/utils'
	import { downloadViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'

	import {
		createEventDispatcher,
		tick,
		untrack,
		setContext,
		getContext,
		type Snippet
	} from 'svelte'
	import { computeKey, keepByKeyOrValue } from './utils'
	import { NEVER_TESTED_THIS_FAR } from '../flows/models'
	import Portal from '$lib/components/Portal.svelte'
	import { Button } from '$lib/components/common'
	import {
		Download,
		PanelRightOpen,
		Search,
		TriangleAlertIcon,
		X,
		ClipboardCopy,
		Braces
	} from 'lucide-svelte'
	import S3FilePicker from '../S3FilePicker.svelte'
	import AnimatedButton from '$lib/components/common/button/AnimatedButton.svelte'
	import Popover from '../Popover.svelte'
	import { twMerge } from 'tailwind-merge'
	import ContextMenu, {
		type ContextMenuItem
	} from '$lib/components/common/contextmenu/ContextMenu.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		json: any
		level?: number
		currentPath?: string
		pureViewer?: boolean
		collapsed?: any
		rawKey?: boolean
		topBrackets?: boolean
		allowCopy?: boolean
		collapseLevel?: number | undefined
		prefix?: string
		expandedEvenOnLevel0?: string | undefined
		connecting?: boolean
		metaData?: Snippet<[any]>
		editKey?: Snippet<[any]>
		/** Keep each value on its key's line and widen the tree to its widest row, scrolling
		 * sideways. Off, a long value wraps, which narrow panels (the flow pickers) rely on to
		 * avoid a horizontal scrollbar. */
		wideRows?: boolean
	}

	let {
		json,
		level = 0,
		currentPath = '',
		pureViewer = false,
		collapsed = $bindable((level != 0 && level % 3 == 0) || (Array.isArray(json) && level != 0)),
		rawKey = false,
		topBrackets = false,
		allowCopy = true,
		collapseLevel = undefined,
		prefix = '',
		expandedEvenOnLevel0 = undefined,
		connecting = false,
		metaData,
		editKey,
		wideRows = false
	}: Props = $props()

	let jsonFiltered = $state(untrack(() => json))

	let search = $state('')
	let searchOpen = $state(false)

	function onJsonChange(json: any) {
		return searchOpen && search ? keepByKeyOrValue(json, search) : json
	}

	let searchTimeout: number | undefined = undefined
	function onSearch() {
		if (searchTimeout) {
			clearTimeout(searchTimeout)
		}
		searchTimeout = setTimeout(() => {
			jsonFiltered = search ? keepByKeyOrValue(json, search) : json
		}, 100)
	}

	let s3FileViewer: S3FilePicker | undefined = $state()
	let hoveredKey: string | null = $state(null)

	const collapsedSymbol = '...'

	export function getTypeAsString(arg: any): string {
		if (arg === null) {
			return 'null'
		}
		if (arg === undefined) {
			return 'undefined'
		}
		if (Object.keys(arg).length === 1 && Object.keys(arg).includes('s3')) {
			return 's3object'
		}
		if (
			Object.keys(arg).length === 2 &&
			Object.keys(arg).includes('s3') &&
			Object.keys(arg).includes('filename')
		) {
			return 's3object'
		}
		return typeof arg
	}

	function collapse() {
		collapsed = !collapsed
	}

	const dispatch = createEventDispatcher()

	function computeFullKey(key: string, rawKey: boolean) {
		if (rawKey) {
			return `${prefix}('${key}')`
		}
		const keyToSelect = computeKey(key, isArray, currentPath)
		const separator = !prefix || keyToSelect.startsWith('[') ? '' : '.'
		return prefix + separator + keyToSelect
	}

	function selectProp(key: string, value: any | undefined, clickedValue: boolean) {
		const fullKey = computeFullKey(key, rawKey)
		if (allowCopy) {
			if (pureViewer && clickedValue) {
				try {
					copyToClipboard(typeof value == 'string' ? value : JSON.stringify(value))
				} catch (e) {
					copyToClipboard(String(value))
				}
			} else {
				copyToClipboard(fullKey)
			}
		}
		dispatch('select', fullKey)
	}

	function clearSearch() {
		searchOpen = false
		jsonFiltered = json
		search = ''
	}
	$effect(() => {
		jsonFiltered = onJsonChange(json)
	})
	$effect(() => {
		search != undefined && searchOpen && untrack(() => onSearch())
	})
	let keys = $derived(
		['object', 's3object'].includes(getTypeAsString(jsonFiltered)) ? Object.keys(jsonFiltered) : []
	)
	let isArray = $derived(Array.isArray(jsonFiltered))
	let openBracket = $derived(isArray ? '[' : '{')
	let closeBracket = $derived(isArray ? ']' : '}')
	let keyLimit = $derived(isArray ? 5 : 100)
	let fullyCollapsed = $derived(keys.length > 1 && collapsed)
	let searchInput: HTMLInputElement | undefined = $state(undefined)

	// Context menu — shared via context so nested ObjectViewer instances
	// update the root-level data and a single ContextMenu renders the menu.
	let lastContextData = $state<{ key: string; value: any; parentObj: any }>({
		key: '',
		value: null,
		parentObj: null
	})

	function setContextMenuData(e: MouseEvent, key: string, value: any, parentObj: any) {
		// Only the deepest handler should set the data — mark the event
		// so ancestor <li> handlers skip their update.
		if (!(e as any).__objViewerCtxSet) {
			lastContextData = { key, value, parentObj }
			;(e as any).__objViewerCtxSet = true
		}
	}

	const CONTEXT_MENU_CTX_KEY = 'objectViewerContextMenu'

	if (level === 0) {
		setContext(CONTEXT_MENU_CTX_KEY, setContextMenuData)
	}

	const updateContextData: typeof setContextMenuData =
		level === 0 ? setContextMenuData : getContext<typeof setContextMenuData>(CONTEXT_MENU_CTX_KEY)

	let menuItems: ContextMenuItem[] = $derived([
		{
			id: 'copy-value',
			label: 'Copy value',
			icon: ClipboardCopy,
			onClick: () => {
				const v = lastContextData.value
				try {
					copyToClipboard(typeof v === 'string' ? v : v ? JSON.stringify(v) : String(v))
				} catch (e) {
					copyToClipboard(String(v))
				}
			}
		},
		...(lastContextData.key !== ''
			? [
					{
						id: 'copy-key',
						label: 'Copy object key',
						icon: ClipboardCopy,
						onClick: () => copyToClipboard(lastContextData.key)
					}
				]
			: []),
		...(lastContextData.parentObj != null
			? [
					{
						id: 'copy-object',
						label: 'Copy entire object',
						icon: Braces,
						onClick: () => {
							try {
								copyToClipboard(JSON.stringify(lastContextData.parentObj))
							} catch (e) {
								copyToClipboard(String(lastContextData.parentObj))
							}
						}
					}
				]
			: [])
	])
</script>

{#snippet renderScalar(k: string, v: any)}
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<span
		class="val inline text-left {pureViewer ? 'cursor-auto' : ''} rounded pl-0.5 {getTypeAsString(
			v
		)}"
		onclick={() => {
			selectProp(k, v, true)
		}}
		title={JSON.stringify(v)}
	>
		{#if v === NEVER_TESTED_THIS_FAR}
			<span class="text-2xs text-primary font-normal"> Test the flow to see a value </span>
		{:else if v == undefined}
			<span class="text-2xs">undefined</span>
		{:else if v == null}
			<span class="text-2xs">null</span>
		{:else if typeof v == 'string'}
			<span class="text-2xs">"{truncate(v, 200)}"</span>
		{:else if typeof v == 'number' && Number.isInteger(v) && !Number.isSafeInteger(v)}
			<span class="inline-flex flex-row gap-1 items-center text-2xs">
				{truncate(JSON.stringify(v), 200)}
				<Popover>
					<TriangleAlertIcon size={14} class="text-yellow-500 mb-0.5" />
					{#snippet text()}
						This number is too large for the frontend to handle correctly and may be rounded.
					{/snippet}
				</Popover>
			</span>
		{:else}
			<span class="text-2xs">
				{truncate(JSON.stringify(v), 200)}
			</span>
		{/if}
	</span>
{/snippet}

{#snippet viewerContent()}
	{#if getTypeAsString(jsonFiltered) === 's3object'}
		<Portal name="object-viewer">
			<S3FilePicker bind:this={s3FileViewer} readOnlyMode={true} />
		</Portal>
	{/if}

	{#if level == 0}
		{#snippet searchControl()}
			{#if searchOpen}
				<div class="px-1 relative">
					<input
						onkeydown={(event) => {
							if ((event as KeyboardEvent)?.key === 'Escape') {
								clearSearch()
							}
							event.stopPropagation()
						}}
						type="text"
						class="!h-6 !text-2xs mt-0.5"
						bind:value={search}
						placeholder="Search..."
						bind:this={searchInput}
					/>
					<button
						class="absolute right-2 top-1 rounded-full hover:bg-surface-hover focus:bg-surface-hover text-secondary p-0.5"
						onclick={() => {
							clearSearch()
						}}><X size={12} /></button
					>
				</div>
			{:else}
				<Button
					color="light"
					size="xs3"
					iconOnly
					btnClasses="text-primary hover:text-primary"
					startIcon={{ icon: Search }}
					on:click={() => {
						searchOpen = true
						tick().then(() => searchInput?.focus())
					}}
				></Button>
			{/if}
		{/snippet}
		{#if wideRows}
			<!-- Sticky, so it stays at the right edge when a wide value scrolls the viewer sideways. No
			height, so it overlays the first line rather than taking room on it, which pushed a long
			first value onto the next line. -->
			<div class="float-right sticky right-0 z-[1] h-0 overflow-visible">
				<div class="bg-surface rounded-md">
					{@render searchControl()}
				</div>
			</div>
		{:else}
			<div class="float-right">
				{@render searchControl()}
			</div>
		{/if}
	{/if}

	{#if keys.length > 0}
		{#if !fullyCollapsed}
			<span>
				{#if level != 0 && keys.length > 1}
					<!-- svelte-ignore a11y_click_events_have_key_events -->
					<!-- svelte-ignore a11y_no_static_element_interactions -->

					<Button
						size="xs2"
						variant="default"
						on:click={collapse}
						wrapperClasses="!inline-flex w-fit"
						btnClasses="font-mono h-4 text-2xs px-1 font-thin text-primary rounded-[0.275rem]"
						>-</Button
					>
				{/if}
				{#if level == 0 && topBrackets}<span class="text-primary">{openBracket}</span>{/if}
				<ul
					class={`w-full ${
						level === 0 ? `border-none ${topBrackets ? 'pl-2' : ''}` : 'pl-2 border-l border-dotted'
					}`}
				>
					{#each keys.length > keyLimit ? keys.slice(0, keyLimit) : keys as key, index (key)}
						<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
						<li
							oncontextmenu={(e) => updateContextData(e, key, json[key], json)}
							class="[&:hover:not(:has(li:hover))]:bg-surface-hover"
						>
							<AnimatedButton
								animate={connecting && hoveredKey === key}
								marginWidth="1px"
								wrapperClasses="inline-flex h-fit w-fit items-center"
								baseRadius="0.275rem"
								animationDuration="2s"
							>
								<Button
									on:click={() => selectProp(key, undefined, false)}
									on:mouseenter={() => {
										hoveredKey = key
									}}
									on:mouseleave={() => (hoveredKey = null)}
									size="xs2"
									color="light"
									variant="border"
									wrapperClasses="p-0 whitespace-nowrap w-fit"
									btnClasses={twMerge(
										'hover:bg-surface',
										'font-mono h-4 py-1 text-2xs',
										'font-thin px-1 rounded-[0.275rem]',
										metaData ? 'rounded-r-none border-r-0.5' : ''
									)}
									title={computeFullKey(key, rawKey)}
								>
									<span class={pureViewer ? 'cursor-auto' : ''}>{!isArray ? key : index}</span>
								</Button>
								{@render metaData?.(key)}
							</AnimatedButton>
							<span class="text-2xs -ml-0.5 text-primary">:</span>

							{#if getTypeAsString(jsonFiltered[key]) === 'object'}
								<ObjectViewer
									{connecting}
									json={jsonFiltered[key]}
									level={level + 1}
									currentPath={computeFullKey(key, rawKey)}
									{pureViewer}
									{allowCopy}
									on:select
									{collapseLevel}
									collapsed={collapseLevel !== undefined
										? level + 1 >= collapseLevel && key != expandedEvenOnLevel0
										: undefined}
								/>
							{:else}
								{@render renderScalar(key, jsonFiltered[key])}
							{/if}
							{@render editKey?.(key)}
						</li>
					{/each}
					{#if keys.length > keyLimit}
						{@const increment = Math.min(100, keys.length - keyLimit)}
						<button onclick={() => (keyLimit += increment)} class="text-2xs px-2 text-secondary">
							{keyLimit}/{keys.length}: Load {increment} more...
						</button>
					{/if}
				</ul>
				{#if level == 0 && topBrackets}
					<div class="flex">
						<span class="text-primary">{closeBracket}</span>
						{#if getTypeAsString(jsonFiltered) === 's3object'}
							{@const s3DownloadApiPath = apiPath`/w/${$operatingWorkspace}/job_helpers/download_s3_file?file_key=${encodeURIComponent(jsonFiltered?.s3 ?? '')}${jsonFiltered?.storage ? `&storage=${jsonFiltered.storage}` : ''}`}
							{@const s3DownloadName = jsonFiltered?.s3.split('/').pop() ?? 'unnamed_download.file'}
							{#if shouldDownloadViaClient()}
								<button
									class="text-secondary underline font-semibold text-2xs whitespace-nowrap ml-1 w-fit"
									onclick={() => downloadViaClient(s3DownloadApiPath, s3DownloadName)}
								>
									<span class="flex items-center gap-1"><Download size={12} />download</span>
								</button>
							{:else}
								<a
									class="text-secondary underline font-semibold text-2xs whitespace-nowrap ml-1 w-fit"
									href={`/api${s3DownloadApiPath}`}
									download={s3DownloadName}
								>
									<span class="flex items-center gap-1"><Download size={12} />download</span>
								</a>
							{/if}
							<button
								class="text-secondary underline text-2xs whitespace-nowrap ml-1"
								onclick={() => {
									s3FileViewer?.open?.(jsonFiltered)
								}}
								><span class="flex items-center gap-1"
									><PanelRightOpen size={12} />open preview</span
								>
							</button>
						{/if}
					</div>
				{/if}
			</span>
		{/if}

		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->

		{#if fullyCollapsed}
			<span>
				<Button
					size="xs2"
					variant="default"
					on:click={collapse}
					wrapperClasses="!inline-flex w-fit"
					btnClasses="h-4 text-[9px] px-1 text-primary rounded-[0.275rem]"
				>
					{openBracket}{collapsedSymbol}{closeBracket}
				</Button>
			</span>
		{/if}
	{:else if topBrackets}
		<span class="text-primary">{openBracket}{closeBracket}</span>
	{:else if jsonFiltered == undefined}
		<span class="text-primary text-2xs ml-2">undefined</span>
	{:else if typeof jsonFiltered != 'object'}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<span oncontextmenu={(e) => updateContextData(e, '', jsonFiltered, null)}>
			{@render renderScalar('', jsonFiltered)}
		</span>
	{:else}
		<span class="text-primary text-2xs ml-2">No items</span>
	{/if}
{/snippet}

{#if level === 0}
	<ContextMenu items={menuItems}>
		{#if wideRows}
			<!-- As wide as the widest row, so a long value widens every row (and its hover) instead of
			running past it, and the sticky search button has the full width to stay in -->
			<div class="w-max min-w-full">
				{@render viewerContent()}
			</div>
		{:else}
			{@render viewerContent()}
		{/if}
	</ContextMenu>
{:else}
	{@render viewerContent()}
{/if}

<style lang="postcss">
	ul {
		list-style: none;
		@apply text-sm;
	}

	.val.undefined {
		@apply text-primary;
	}
	.val.null {
		@apply text-primary;
	}
	.val.string {
		@apply text-green-600 dark:text-green-400/80;
	}

	.val.number {
		@apply text-orange-600 dark:text-orange-400/90;
		@apply font-mono;
	}
	.val.boolean {
		@apply text-blue-600 dark:text-blue-400/90;
	}
</style>
