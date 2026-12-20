<script lang="ts">
	import { ResourceService, VariableService } from '$lib/gen'
	import { copyToClipboard, truncate } from '$lib/utils'
	import { ClipboardCopy, Expand, Pen } from 'lucide-svelte'
	import { tick } from 'svelte'
	import Drawer from './common/drawer/Drawer.svelte'
	import ObjectViewer from './propertyPicker/ObjectViewer.svelte'
	import Tooltip from './Tooltip.svelte'
	import { Button, DrawerContent } from './common'
	import type { inlineObject } from './runs/inputFields'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useEditRights } from '$lib/operatorWriteRights'
	import type ResourceEditorDrawer from './ResourceEditorDrawer.svelte'
	import type VariableEditor from './VariableEditor.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		value: any
		view?: 'fields' | 'table'
		inline?: ReturnType<typeof inlineObject>
		/** The job's workspace: a job list can span workspaces, and a path names a different
		 * item in each. */
		workspace?: string
	}

	let { value, view, inline, workspace = undefined }: Props = $props()
	let effectiveWorkspace = $derived(workspace ?? $operatingWorkspace!)
	// The reference the viewer shows. Rights are asked for only once one is opened: a job's args
	// render on public pages, where looking up the viewer's role on mount is a wasted request.
	let opened:
		| { kind: 'resource' | 'variable'; path: string; extraPerms: Record<string, boolean> }
		| undefined = $state()
	const editRights = useEditRights(() => (opened ? effectiveWorkspace : undefined))
	let editable = $derived(
		opened && editRights.canEditItem(opened.kind, opened.path, opened.extraPerms)
			? opened
			: undefined
	)
	let jsonViewer: Drawer | undefined = $state()
	let jsonViewerContent: any | undefined = $state()
	const reference = $derived(typeof value === 'string' && /^\$(res|var|jsonvar):/.test(value))
	const shortList = $derived(
		Array.isArray(value) &&
			value.length > 0 &&
			value.length <= 6 &&
			value.every(
				(item) => typeof item === 'number' || (typeof item === 'string' && item.trim())
			) &&
			value.join(' · ').length <= 90
	)
	// Loaded on first Edit: job args render on public run and approval pages, which must not
	// carry the editors.
	let ResourceEditorCmp: typeof ResourceEditorDrawer | undefined = $state()
	let VariableEditorCmp: typeof VariableEditor | undefined = $state()
	let resourceEditor: ResourceEditorDrawer | undefined = $state()
	let variableEditor: VariableEditor | undefined = $state()

	function isString(value: any) {
		return typeof value === 'string' || value instanceof String
	}

	async function getResource(path: string) {
		const workspace = effectiveWorkspace
		opened = undefined
		const [content, resource] = await Promise.all([
			ResourceService.getResourceValue({ workspace, path }),
			ResourceService.getResource({ workspace, path }).catch(() => undefined)
		])
		jsonViewerContent = content
		if (resource) opened = { kind: 'resource', path, extraPerms: resource.extra_perms ?? {} }
	}

	async function getVariable(path: string) {
		const workspace = effectiveWorkspace
		opened = undefined
		const [content, variable] = await Promise.all([
			VariableService.getVariableValue({ workspace, path }),
			VariableService.getVariable({ workspace, path, decryptSecret: false }).catch(() => undefined)
		])
		jsonViewerContent = content
		if (variable) opened = { kind: 'variable', path, extraPerms: variable.extra_perms ?? {} }
	}

	async function openEditor() {
		if (!editable) return
		const { kind, path } = editable
		if (kind === 'resource') {
			ResourceEditorCmp ??= (await import('./ResourceEditorDrawer.svelte')).default
		} else {
			VariableEditorCmp ??= (await import('./VariableEditor.svelte')).default
		}
		jsonViewer?.closeDrawer()
		await tick()
		if (kind === 'resource') {
			await resourceEditor?.initEdit(path)
		} else {
			variableEditor?.editVariable(path)
		}
	}
</script>

{#if ResourceEditorCmp}
	<ResourceEditorCmp bind:this={resourceEditor} workspace={effectiveWorkspace} />
{/if}
{#if VariableEditorCmp}
	<VariableEditorCmp bind:this={variableEditor} workspace={effectiveWorkspace} />
{/if}

<Drawer bind:this={jsonViewer} size="800px">
	<DrawerContent
		title={reference ? 'Current value' : 'Argument details'}
		on:close={jsonViewer.closeDrawer}
	>
		{#snippet actions()}
			{#if editable}
				<Button onClick={openEditor} variant="default" unifiedSize="md" startIcon={{ icon: Pen }}>
					Edit {editable.kind}
				</Button>
			{/if}
			<Button
				on:click={() => copyToClipboard(JSON.stringify(jsonViewerContent, null, 4))}
				variant="subtle"
				unifiedSize="md"
				startIcon={{ icon: ClipboardCopy }}
			>
				Copy
			</Button>
		{/snippet}
		{#if isString(jsonViewerContent)}
			<pre class="text-xs whitespace-pre-wrap">{jsonViewerContent}</pre>
		{:else}
			<ObjectViewer pureViewer json={jsonViewerContent} />
		{/if}
	</DrawerContent>
</Drawer>

{#if value == undefined || value == null}
	<span class="text-primary">null</span>
{:else if value === '<function call>'}
	{'<function call>'}<Tooltip
		>The arg was none and the default argument of the script is a function call, hence the actual
		value used for this arg was the output of the script's function call for this arg</Tooltip
	>
{:else if reference}
	<Button
		unifiedSize="xs"
		variant="subtle"
		btnClasses="!px-0 text-accent text-left break-all whitespace-normal"
		title="Show the current value in this workspace"
		onClick={async () => {
			const path = value.slice(value.indexOf(':') + 1)
			if (value.startsWith('$res:')) await getResource(path)
			else await getVariable(path)
			jsonViewer?.toggleDrawer()
		}}>{value}</Button
	>
{:else if view && typeof value === 'object'}
	{@const count = Array.isArray(value) ? value.length : Object.keys(value).length}
	{@const noun = Array.isArray(value) ? 'item' : 'field'}
	<div class="flex items-center gap-1">
		<span class="min-w-0 break-words">
			{#if inline}
				{#each inline as [key, field], i (key)}
					{#if i}<span class="text-secondary mx-1">·</span>{/if}
					<span class="text-secondary">{key}</span>
					{typeof field === 'boolean' ? (field ? 'Yes' : 'No') : field}
				{/each}
			{:else if shortList}
				{view === 'fields' ? value.join(' · ') : JSON.stringify(value)}
			{:else}
				{count === 0 ? JSON.stringify(value) : `${count} ${noun}${count === 1 ? '' : 's'}`}
			{/if}
		</span>
		{#if count}
			<Button
				variant="subtle"
				unifiedSize="xs"
				iconOnly
				title="View full value"
				startIcon={{ icon: Expand }}
				onClick={() => {
					opened = undefined
					jsonViewerContent = value
					jsonViewer?.openDrawer()
				}}
			/>
		{/if}
	</div>
{:else if view === 'fields' && value === ''}
	<span class="italic text-primary" title="Empty string">Empty</span>
{:else if view === 'fields' && typeof value === 'boolean'}
	{value ? 'Yes' : 'No'}
{:else if view === 'fields' && typeof value === 'string' && value.trim() && value.length <= 240}
	<span class="whitespace-pre-wrap break-words">{value}</span>
{:else if typeof value !== 'object'}
	<span>
		{truncate(JSON.stringify(value), 80)}
		{#if JSON.stringify(value).length > 80}
			<button
				class="text-xs text-accent"
				onclick={() => {
					opened = undefined
					jsonViewerContent = value
					jsonViewer?.toggleDrawer()
				}}>See expanded</button
			>
		{/if}
	</span>
{:else}
	<div class="relative">
		{#if JSON.stringify(value).length > 120}
			<button
				class="text-xs absolute top-0 right-8 text-primary"
				onclick={() => {
					opened = undefined
					jsonViewerContent = value
					jsonViewer?.toggleDrawer()
				}}><Expand size={18} /></button
			>
		{/if}
		<div class="max-h-60 overflow-auto" style="scrollbar-gutter: stable">
			<ObjectViewer collapsed={false} topBrackets={true} pureViewer={true} json={value} />
		</div>
	</div>
{/if}
