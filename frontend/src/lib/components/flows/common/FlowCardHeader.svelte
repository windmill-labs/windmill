<script lang="ts">
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import LanguageIcon from '$lib/components/common/languageIcons/LanguageIcon.svelte'
	import MetadataGen from '$lib/components/copilot/MetadataGen.svelte'
	import RunnableReferenceHeader from './RunnableReferenceHeader.svelte'
	import { ScriptService, type FlowModuleValue } from '$lib/gen'
	import { ArrowUpCircle, Lock, RefreshCw, Unlock } from 'lucide-svelte'
	import { createEventDispatcher, getContext, untrack } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import FlowPanelChrome from './FlowPanelChrome.svelte'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { getLatestHashForScript } from '$lib/scripts'
	import { sendUserToast, type Item } from '$lib/utils'
	import { twMerge } from 'tailwind-merge'
	import { getToolNameError } from '$lib/components/flows/agentToolUtils'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import autosize from '$lib/autosize'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()
	const composeOnlyFlows = $derived($roleCaps.flows === 'compose')

	interface Props {
		flowModuleValue?: FlowModuleValue | undefined
		title?: string | undefined
		summary?: string | undefined
		description?: string | undefined
		/** Static one-line explanation of what this kind of step does. Not the editable
		 *  `description`, which is the AI-tool prompt the user writes. */
		subtitle?: string | undefined
		subtitleDocLink?: string | undefined
		children?: import('svelte').Snippet
		action?: import('svelte').Snippet
		isAgentTool?: boolean
		siblingToolNames?: string[]
	}

	let {
		flowModuleValue = undefined,
		title = undefined,
		summary = $bindable(undefined),
		description = $bindable(undefined),
		subtitle = undefined,
		subtitleDocLink = undefined,
		children,
		action,
		isAgentTool = false,
		siblingToolNames = undefined
	}: Props = $props()

	let toolNameError = $derived(
		isAgentTool ? getToolNameError(summary ?? '', undefined, siblingToolNames) : undefined
	)
	// An agent tool's summary is the function name the model is given, not free text, so the field
	// asks for a name instead. That holds for every kind a tool can be, which is why the input
	// below is one shared snippet rather than one per branch.
	let summaryPlaceholder = $derived(isAgentTool ? 'Tool name' : 'Summary')

	const dispatch = createEventDispatcher()
	const customUi: FlowBuilderWhitelabelCustomUi | undefined = getContext('customUi')
	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	const { scriptEditorDrawer, workspaceScriptSettingsDrawer } = flowEditorContext

	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)
	const scriptPath = $derived(flowModuleValue?.type === 'script' ? flowModuleValue.path : undefined)
	const pinnedHash = $derived(flowModuleValue?.type === 'script' ? flowModuleValue.hash : undefined)
	const isHub = $derived(scriptPath?.startsWith('hub/') ?? false)
	const canEditScript = $derived(!isHub && customUi?.scriptEdit !== false && $roleCaps.code)
	const canForkScript = $derived(customUi?.scriptFork !== false && !composeOnlyFlows)

	let latestHash: string | undefined = $state(undefined)
	$effect(() => {
		const path = scriptPath
		if (!opWs || !path || isHub) return
		untrack(async () => {
			latestHash = (await ScriptService.getScriptByPath({ workspace: opWs, path })).hash
		})
	})

	async function editScript() {
		if (!scriptPath) return
		const hash = pinnedHash ?? (await getLatestHashForScript(scriptPath, opWs))
		// Local-dev editors provide the context store without mounting the drawer.
		const drawer = $scriptEditorDrawer
		if (!drawer) return
		logFeatureUsage('flow_step', 'script_edit', { key: 'opened' })
		drawer.openDrawer(hash, () => {
			logFeatureUsage('flow_step', 'script_edit', { key: 'saved' })
			dispatch('reload')
			sendUserToast('Script has been updated')
		})
	}

	function editSettings() {
		if (!scriptPath) return
		$workspaceScriptSettingsDrawer?.openDrawer(scriptPath, pinnedHash, () => dispatch('reload'))
	}

	const versionItems: Item[] = $derived.by(() => {
		const items: Item[] = []
		if (pinnedHash) {
			if (latestHash && latestHash !== pinnedHash) {
				items.push({
					displayName: 'Update to latest hash',
					icon: ArrowUpCircle,
					action: () => {
						dispatch('setHash', latestHash)
						dispatch('reload')
					}
				})
			}
			items.push({
				displayName: 'Unlock hash',
				icon: Unlock,
				tooltip: 'Always use the latest deployed version at that path',
				action: () => dispatch('setHash', undefined)
			})
		} else if (latestHash) {
			items.push({
				displayName: 'Lock hash',
				icon: Lock,
				tooltip: 'Always use this specific version',
				action: () => dispatch('setHash', latestHash)
			})
			items.push({
				displayName: 'Reload latest hash',
				icon: RefreshCw,
				action: () => dispatch('reload')
			})
		}
		return items
	})
</script>

{#snippet summaryInput()}
	<input
		bind:value={summary}
		placeholder={summaryPlaceholder}
		class={twMerge('w-full grow', toolNameError && '!border-red-400')}
	/>
{/snippet}

<div class="flex flex-col gap-1 px-4 py-2">
	<div
		class="overflow-x-auto scrollbar-hidden flex items-center justify-between flex-nowrap w-full"
	>
		{#if flowModuleValue}
			<span class="mr-4 min-w-0 flex-1 text-sm">
				<div class="flex min-w-0 items-center space-x-2">
					{#if flowModuleValue.type === 'identity'}
						<span class="font-bold text-xs">Identity (input copied to output)</span>
					{:else if flowModuleValue.type === 'rawscript'}
						<div class="mx-0.5">
							<LanguageIcon lang={flowModuleValue.language} width={20} height={20} />
						</div>
						<MetadataGen
							bind:content={summary}
							promptConfigName={isAgentTool ? 'agentToolFunctionName' : 'summary'}
							code={flowModuleValue.content}
							class="w-full"
							elementProps={{
								placeholder: summaryPlaceholder
							}}
							hideError={isAgentTool}
							{siblingToolNames}
						/>
					{:else if flowModuleValue.type === 'script' && 'path' in flowModuleValue && flowModuleValue.path}
						<RunnableReferenceHeader
							path={flowModuleValue.path}
							hash={flowModuleValue.hash}
							onEdit={canEditScript ? editScript : undefined}
							onSettings={canEditScript && $workspaceScriptSettingsDrawer
								? editSettings
								: undefined}
							onFork={canForkScript ? () => dispatch('fork') : undefined}
							extraItems={versionItems}
						>
							{@render summaryInput()}
						</RunnableReferenceHeader>
					{:else if flowModuleValue.type === 'flow'}
						<Badge color="indigo" capitalize>flow</Badge>
						{@render summaryInput()}
					{:else if flowModuleValue.type === 'aiagent'}
						<Badge color="indigo">AI Agent</Badge>
						{@render summaryInput()}
					{:else if flowModuleValue.type === 'aidecision'}
						<Badge color="indigo">AI Decision</Badge>
						{@render summaryInput()}
					{/if}
				</div>
			</span>
		{/if}
		{#if title}
			<!-- Absorbs the free space so the actions stay together on the right: with
			     justify-between alone, adding the detach button centres them. -->
			<div class="mr-auto truncate pr-2 text-sm font-semibold text-emphasis">{title}</div>
		{/if}
		{@render children?.()}
		{@render action?.()}
		<FlowPanelChrome />
	</div>
	{#if subtitle}
		<p class="text-xs leading-snug text-tertiary">
			{subtitle}
			{#if subtitleDocLink}
				<a
					href={subtitleDocLink}
					target="_blank"
					rel="noreferrer"
					class="text-blue-500 hover:underline">Docs</a
				>
			{/if}
		</p>
	{/if}
	{#if isAgentTool}
		{#if toolNameError}
			<p class="text-3xs text-red-400 leading-tight w-full">{toolNameError}</p>
		{/if}
		<textarea
			rows="1"
			use:autosize={{ minHeight: 0 }}
			bind:value={description}
			maxlength={3000}
			placeholder="Tool description (optional): tells the AI when and how to use this tool"
			class="w-full text-xs resize-none"
		></textarea>
	{/if}
</div>
