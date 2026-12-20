<script module lang="ts">
	import { derived } from 'svelte/store'
	import { userStore } from '$lib/stores'
	import { useLocalStorageValue } from '$lib/svelte5Utils.svelte'

	const inputView = derived(userStore, (user) =>
		useLocalStorageValue<'fields' | 'table' | 'json'>(
			`run_inputs_view:${user?.email ?? 'guest'}`,
			'fields',
			'string'
		)
	)
</script>

<script lang="ts">
	import type { Snippet } from 'svelte'
	import {
		Braces,
		ChevronRightSquare,
		ClipboardCopy,
		Download,
		Expand,
		FormInput,
		Table2
	} from 'lucide-svelte'
	import ArgInfo from './ArgInfo.svelte'
	import FieldHeader from './FieldHeader.svelte'
	import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
	import { inlineObject, inputFields, safeInputs, type InputSchema } from './runs/inputFields'
	import { Badge, Button, CopyButton, Drawer, DrawerContent, Skeleton } from './common'

	import { Highlight } from 'svelte-highlight'
	import { copyToClipboard } from '$lib/utils'
	import { json } from 'svelte-highlight/languages'
	import DataTable from './table/DataTable.svelte'
	import Cell from './table/Cell.svelte'
	import Head from './table/Head.svelte'
	import Row from './table/Row.svelte'
	import HighlightTheme from './HighlightTheme.svelte'
	import { deepEqual } from 'fast-equals'
	import { isWindmillTooBigObject } from './job_args'
	import { downloadViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'
	import { appendViewToken } from '$lib/viewToken'
	import { apiPath } from '$lib/apiPathParams'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'

	interface Props {
		id?: string | undefined
		args: any
		inspect?: boolean
		layout?: Snippet<[toggle: Snippet | undefined, content: Snippet]>
		schema?: InputSchema
		argLabel?: string | undefined
		workspace?: string | undefined
		/** Drop the header's expand-into-a-drawer button, for a caller that already offers a
		 * way to open the run in full. */
		disableExpand?: boolean
	}

	let {
		id = undefined,
		args: rawArgs,
		inspect = false,
		layout,
		schema,
		argLabel = undefined,
		workspace = undefined,
		disableExpand = false
	}: Props = $props()

	const preference = $derived($inputView)
	const args = $derived(
		inspect && rawArgs && typeof rawArgs === 'object' && !Array.isArray(rawArgs)
			? safeInputs(rawArgs, schema)
			: rawArgs
	)
	// Internal flag injected by "test this step" runs to suppress the asset
	// dispatcher. Not a real input: shown as a badge instead of a table row,
	// but kept in the expanded JSON drawer and download.
	const SKIP_ASSET_DISPATCH_ARG = '_wmill_skip_asset_dispatch'
	// Internal map (path -> content digest) injected by local-dev previews so
	// relative imports resolve from not-yet-deployed local content. Same
	// treatment: badge, not a noisy table row.
	const TEMP_SCRIPT_REFS_ARG = '_TEMP_SCRIPT_REFS'
	const INTERNAL_ARGS = [SKIP_ASSET_DISPATCH_ARG, TEMP_SCRIPT_REFS_ARG]
	const PREVIEW_ARGS = ['_MODULES', '_FLOW_PATH', '_ENTRYPOINT_OVERRIDE']

	let skippedAssetDispatch = $derived(
		args != undefined && typeof args === 'object' && args[SKIP_ASSET_DISPATCH_ARG] === true
	)
	let hasTempScriptRefs = $derived(
		args != undefined && typeof args === 'object' && args[TEMP_SCRIPT_REFS_ARG] != undefined
	)
	let displayArgs = $derived(
		args != undefined && typeof args === 'object'
			? Object.fromEntries(
					Object.entries(args).filter(
						([k]) =>
							!INTERNAL_ARGS.includes(k) &&
							(!inspect || !PREVIEW_ARGS.includes(k) || Object.hasOwn(schema?.properties ?? {}, k))
					)
				)
			: args
	)

	const fields = $derived(inputFields(displayArgs ?? {}, schema))
	const discarded = $derived(
		args &&
			typeof args === 'object' &&
			deepEqual(Object.keys(args ?? {}), ['reason']) &&
			args['reason'] == 'PREPROCESSOR_ARGS_ARE_DISCARDED'
	)
	const tooBig = $derived(id && workspace && args && isWindmillTooBigObject(args))
	const canSwitch = $derived(
		inspect &&
			!discarded &&
			!tooBig &&
			!Array.isArray(args) &&
			typeof args === 'object' &&
			fields.length > 0
	)
	const view = $derived(canSwitch ? preference.val : 'table')

	let jsonViewer: Drawer | undefined = $state()
	let runLocally: Drawer | undefined = $state()
	const jsonStr = $derived(JSON.stringify(args, null, 4) ?? '')

	const argsDownloadName = 'windmill-args.json'
	let argsApiPath = $derived(
		id && workspace && (args === rawArgs || isWindmillTooBigObject(args))
			? appendViewToken(apiPath`/w/${workspace}/jobs_u/get_args/${id}`)
			: undefined
	)
	let argsDataHref = $derived(`data:text/json;charset=utf-8,${encodeURIComponent(jsonStr)}`)

	function pythonCode() {
		return `
if __name__ == "__main__":
${Object.entries(displayArgs)
	.map(([arg, value]) => {
		return `    ${arg} = ${JSON.stringify(value)}`
	})
	.join('\n')}

	main(${Object.keys(displayArgs)
		.map((x) => `${x} = ${x}`)
		.join(', ')})
`
	}

	function typescriptCode() {
		return `
if (import.meta.main) {
${Object.entries(displayArgs)
	.map(([arg, value]) => {
		return `  let ${arg} = ${JSON.stringify(value)}`
	})
	.join('\n')}

  await main(...)
}
`
	}
</script>

{#snippet inputToggle()}
	{@const buttonClass = layout ? 'px-2' : ''}
	<ToggleButtonGroup
		ariaLabel="Input display"
		bind:selected={() => view, (v) => (preference.val = v)}
		noWFull
		class={layout ? 'mr-auto [@container(min-width:352px)]:ml-1' : ''}
		wrap
	>
		{#snippet children({ item })}
			<ToggleButton
				value="fields"
				label="Form"
				size="sm"
				class={buttonClass}
				icon={layout ? undefined : FormInput}
				{item}
			/>
			<ToggleButton
				value="table"
				label="Table"
				size="sm"
				class={buttonClass}
				icon={layout ? undefined : Table2}
				{item}
			/>
			<ToggleButton
				value="json"
				label="JSON"
				size="sm"
				class={buttonClass}
				icon={layout ? undefined : Braces}
				{item}
			/>
		{/snippet}
	</ToggleButtonGroup>
{/snippet}

{#if layout}
	{@render layout(canSwitch ? inputToggle : undefined, content)}
{:else}
	{@render content()}
{/if}

{#snippet downloadInputs(label: string)}
	{@const client = argsApiPath && shouldDownloadViaClient()}
	<Button
		unifiedSize="sm"
		variant="default"
		startIcon={{ icon: Download }}
		download={client ? undefined : argsDownloadName}
		href={client ? undefined : argsApiPath ? `/api${argsApiPath}` : argsDataHref}
		onClick={client ? () => downloadViaClient(argsApiPath!, argsDownloadName) : undefined}
	>
		{label}
	</Button>
{/snippet}

{#snippet largeInputs()}
	<div class="flex flex-wrap items-center justify-between gap-2 text-xs text-secondary">
		These inputs are too large to display in full.
		{@render downloadInputs('Download JSON')}
	</div>
{/snippet}

{#snippet content()}
	{#if discarded}
		Inputs were discarded after preprocessing.
	{:else if tooBig}
		{@render largeInputs()}
	{:else}
		{#snippet badges()}
			{#if skippedAssetDispatch}
				<Badge
					color="gray"
					verySmall
					title="This run did not auto-trigger downstream asset consumers"
				>
					asset dispatch skipped
				</Badge>
			{/if}
			{#if hasTempScriptRefs}
				<Badge
					color="gray"
					verySmall
					title="This preview resolved relative imports from local content"
				>
					local import refs
				</Badge>
			{/if}
		{/snippet}
		{#snippet expand()}
			{#if !disableExpand}
				<Button
					unifiedSize={canSwitch ? 'xs' : 'sm'}
					variant="subtle"
					title={canSwitch ? 'Expand JSON' : 'View inputs as JSON'}
					onClick={() => jsonViewer?.openDrawer()}
					iconOnly
					startIcon={{ icon: Expand }}
				/>
			{/if}
		{/snippet}
		<div class="relative flex min-w-0 flex-col gap-3">
			{#if canSwitch && (!layout || skippedAssetDispatch || hasTempScriptRefs || view === 'json')}
				<div class="flex flex-wrap items-center justify-between gap-1">
					{#if !layout}{@render inputToggle()}{/if}
					{@render badges()}
					{#if view === 'json'}
						<div class="ml-auto flex items-center gap-1">
							<CopyButton value={jsonStr} title="Copy inputs as JSON" />
							{@render expand()}
						</div>
					{/if}
				</div>
			{/if}
			{#if inspect && args && typeof args === 'object' && !Array.isArray(args) && !fields.length}
				<div class="flex items-center gap-2 text-xs text-secondary">
					<span class="mr-auto">No inputs</span>
					{@render badges()}
					{#if Object.keys(args).length}{@render expand()}{/if}
				</div>
			{:else if view === 'json'}
				<div class="max-h-[400px] overflow-auto text-xs">
					{@render jsonContent()}
				</div>
			{:else if view === 'fields'}
				<dl
					class="grid min-w-0 grid-cols-[repeat(auto-fit,minmax(min(100%,21rem),1fr))] gap-4 text-xs text-primary"
				>
					{#each fields as { key, value, property, label } (key)}
						<div class="flex min-w-0 flex-col gap-1">
							<dt title={[key, property?.format || property?.type].filter(Boolean).join(' · ')}>
								<FieldHeader
									{label}
									labelClass={inspect ? 'break-all font-normal text-secondary' : 'break-all'}
									displayType={false}
								/>
							</dt>
							{#if property?.description}
								<dd class="break-words text-secondary">{property.description}</dd>
							{/if}
							<dd class="min-w-0 break-words">
								<ArgInfo {value} {view} {workspace} inline={inlineObject(value, property, key)} />
							</dd>
						</div>
					{/each}
				</dl>
			{:else}
				<DataTable size={inspect ? 'xs' : 'sm'} containerClass="bg-surface-tertiary">
					<Head>
						<tr class="w-full">
							<Cell head first>
								{argLabel ?? 'Input'}
								{#if !canSwitch}{@render badges()}{/if}
							</Cell>
							<Cell head last>Value</Cell>
						</tr>
						{#snippet headerAction()}
							{#if !canSwitch}
								<div class="center-center -m-1">{@render expand()}</div>
							{/if}
						{/snippet}
					</Head>

					<tbody class="divide-y w-full">
						{#if displayArgs && typeof displayArgs === 'object' && fields.length > 0}
							{#each fields as { key, value, property } (key)}
								<Row>
									<Cell
										first
										head={inspect}
										scope={inspect ? 'row' : undefined}
										wrap={inspect}
										class={inspect ? 'text-xs' : ''}
									>
										<span title={property?.description} class="break-all">{key}</span>
									</Cell>
									<Cell wrap={inspect}>
										<div class="group flex items-center justify-between gap-1">
											<div class="min-w-0 break-words"
												><ArgInfo {value} {workspace} view={inspect ? 'table' : undefined} /></div
											>
											{#if canSwitch}
												<CopyButton
													value={typeof value === 'string' ? value : JSON.stringify(value)}
													title={`Copy ${key}`}
													class="opacity-0 group-hover:opacity-100 focus-within:opacity-100"
												/>
											{/if}
										</div>
									</Cell>
								</Row>
							{/each}
						{:else if displayArgs && typeof displayArgs !== 'object'}
							<Row><Cell>Argument is not an object (type: {typeof displayArgs})</Cell></Row>
						{:else if args}
							<Row><Cell>No inputs</Cell></Row>
						{:else}
							<Row>
								<Cell first>
									<Skeleton layout={[[1], 0.5, [1]]} />
								</Cell>
								<Cell last>
									<Skeleton layout={[[1], 0.5, [1]]} />
								</Cell>
							</Row>
						{/if}
					</tbody>
				</DataTable>
			{/if}
		</div>
	{/if}
{/snippet}

<HighlightTheme />

{#snippet jsonContent()}
	{#if jsonStr.length > 100000 || tooBig}
		{@render largeInputs()}
	{:else}
		<Highlight language={json} code={inspect ? jsonStr : jsonStr.replace(/\\n/g, '\n')} />
	{/if}
{/snippet}

<Drawer bind:this={jsonViewer} size="900px">
	<DrawerContent
		title={inspect ? 'Inputs as JSON' : 'Expanded Args'}
		on:close={jsonViewer.closeDrawer}
	>
		{#snippet actions()}
			{@render downloadInputs('Download')}
			<Button
				on:click={() => runLocally?.openDrawer()}
				variant="default"
				unifiedSize="sm"
				startIcon={{ icon: ChevronRightSquare }}
			>
				Use in a local script
			</Button>
			<Button
				on:click={() => copyToClipboard(jsonStr)}
				variant="default"
				unifiedSize="sm"
				startIcon={{ icon: ClipboardCopy }}
			>
				Copy to clipboard
			</Button>
		{/snippet}
		{@render jsonContent()}
	</DrawerContent>
</Drawer>
<Drawer bind:this={runLocally} size="900px">
	<DrawerContent title="Run locally" on:close={runLocally.closeDrawer}>
		<h3 class="mb-2">Envs</h3>
		If using the wmill client in your code, set the following env variables:
		<pre
			><code
				>BASE_URL="{apiBaseUrl('cli')}"
WM_TOKEN="{'<TOKEN>'}"</code
			></pre
		>
		<h3 class="mt-8">TypeScript</h3>
		<pre><code>{typescriptCode()}</code></pre>
		<h3 class="mt-8">Python</h3>
		<pre><code>{pythonCode()}</code></pre>
	</DrawerContent>
</Drawer>
