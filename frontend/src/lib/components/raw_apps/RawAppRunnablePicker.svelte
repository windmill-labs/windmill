<script lang="ts">
	import { Plus } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import type { ScriptLang } from '$lib/gen'
	import { loadSchema } from '$lib/infer'
	import { initialCode } from '$lib/script_helpers'
	import { sendUserToast } from '$lib/toast'
	import { emptySchema } from '$lib/utils'
	import { onDestroy } from 'svelte'
	import Popover from '../meltComponents/Popover.svelte'
	import {
		buildPathRunnableSelection,
		type LoadedRunnableSchema
	} from '../apps/editor/settingsPanel/mainInput/runnableSelectorUtils'
	import InsertModuleInner from '../flows/map/InsertModuleInner.svelte'
	import type { PathRunType } from '../apps/inputType'
	import type { Runnable } from './utils'
	import HubFlowPreview from './HubFlowPreview.svelte'

	let {
		id,
		label,
		onPick
	}: {
		id: string
		label?: string
		onPick: (runnable: NonNullable<Runnable>) => void
	} = $props()

	const operatingWorkspace = useOperatingWorkspace()
	let open = $state(false)
	let pending = $state<symbol>()
	onDestroy(() => {
		pending = undefined
	})

	function pick(runnable: NonNullable<Runnable>) {
		open = false
		onPick(runnable)
	}

	function addInline(language: ScriptLang) {
		pick({
			type: 'inline',
			name: 'new_script',
			inlineScript: { language, content: initialCode(language, 'script', 'flow') }
		})
	}

	async function pickPath(path: string, runType: PathRunType, preview?: LoadedRunnableSchema) {
		const workspace = $operatingWorkspace
		if (pending || !workspace) return
		const request = Symbol()
		pending = request
		try {
			const loaded = preview ?? (await loadSchema(workspace, path, runType))
			if (pending !== request || workspace !== $operatingWorkspace) return
			loaded.schema ??= emptySchema()
			loaded.schema.order ??= Object.keys(loaded.schema.properties ?? {})
			const { runnable, fields } = buildPathRunnableSelection(path, runType, loaded, false, true)
			pick({ ...runnable, fields })
		} catch (e) {
			if (pending === request) {
				sendUserToast(`Could not load ${path}: ${e.body ?? e.message ?? e}`, true)
			}
		} finally {
			if (pending === request) pending = undefined
		}
	}
</script>

<Popover
	bind:isOpen={
		() => open,
		(next) => {
			open = next
			if (!next) pending = undefined
		}
	}
	usePointerDownOutside
	excludeSelectors=".windmill-drawer-hub-flow-preview"
	escapeBehavior="ignore"
	closeFocus={`#${id}`}
	floatingConfig={{
		placement: 'right-start',
		gutter: 8,
		overflowPadding: 12,
		flip: true,
		fitViewport: true
	}}
	contentClasses="p-2 h-[480px] has-[[data-step-home]]:h-auto has-[[data-flow-expanded]]:hidden max-w-[calc(100vw-24px)] max-h-[calc(100vh-24px)] flex flex-col bg-surface"
>
	{#snippet triggerButton(props)}
		<Button
			{...props}
			{id}
			aria-label={label ?? 'Add to backend'}
			title={label ?? 'Add to backend'}
			variant={label ? 'default' : 'subtle'}
			unifiedSize={label ? 'sm' : 'xs'}
			startIcon={{ icon: Plus }}
			iconOnly={!label}
			selected={open}
		>
			{label ?? ''}
		</Button>
	{/snippet}
	{#snippet content({ close })}
		<InsertModuleInner
			appMode
			on:close={close}
			on:new={({ detail }) => {
				if (!pending && detail.inlineScript) addInline(detail.inlineScript.language)
			}}
			on:pickScript={({ detail: { path } }) =>
				pickPath(path, path.startsWith('hub/') ? 'hubscript' : 'script')}
			on:pickFlow={({ detail }) => pickPath(detail.path, 'flow')}
			on:pickAgent={({ detail }) => pickPath(detail.path, 'agent')}
		>
			{#snippet hubFlowPreview(id, summary, back)}
				<HubFlowPreview {id} {summary} {back} onAdd={(flow) => pickPath(flow.path, 'flow', flow)} />
			{/snippet}
		</InsertModuleInner>
		{#if pending}
			<div class="px-3 py-1 text-xs text-secondary" role="status">Loading source…</div>
		{/if}
	{/snippet}
</Popover>
