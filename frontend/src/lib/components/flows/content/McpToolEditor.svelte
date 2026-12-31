<script module lang="ts">
	import { get } from 'svelte/store'
	import { workspaceStore, userStore } from '$lib/stores'
	import { ResourceService } from '$lib/gen'
	import { createCache } from '$lib/utils'

	let loadToolsCached = createCache(
		({ workspace, path }: { workspace?: string; path?: string; refreshCount?: number }) =>
			workspace && path && get(userStore)
				? ResourceService.getMcpTools({ workspace, path })
				: undefined,
		{
			initial: { workspace: get(workspaceStore), path: undefined, refreshCount: 0 },
			invalidateMs: 1000 * 60
		}
	)
</script>

<script lang="ts">
	import type { McpTool } from '../agentToolUtils'
	import FlowCard from '../common/FlowCard.svelte'
	import Section from '$lib/components/Section.svelte'
	import Label from '$lib/components/Label.svelte'
	import { Button } from '$lib/components/common'
	import { RefreshCw } from 'lucide-svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import { safeSelectItems } from '$lib/components/select/utils.svelte'
	import ResourcePicker from '$lib/components/ResourcePicker.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { getContext, untrack } from 'svelte'
	import McpConnect from '$lib/components/mcp/McpConnect.svelte'
	import type { FlowEditorContext } from '../types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { hasListedMcpTools, rememberListedMcpTools } from './mcpToolsConsent'
	import { getAllModules } from '../flowExplorer'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { mcpInputName, mcpPassedInputs, unwireMcpInput, wireMcpInputs } from '../mcpPassedInputs'
	import { providerKey } from '$lib/components/mcp/providerIcon'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		tool: McpTool
		noEditor?: boolean
	}

	let { tool = $bindable(), noEditor = false }: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	let refreshCount = $state(0)
	let resourcePicker: ResourcePicker | undefined = $state()

	let tools = usePromise(
		async () =>
			await loadToolsCached({
				workspace: opWs!,
				path: tool.value.resource_path,
				refreshCount
			}),
		{ loadInit: false, clearValueOnRefresh: false }
	)

	let toolOptions = $derived(safeSelectItems((tools.value ?? []).map((t) => t.name)))
	let resourcePath = $derived(tool.value.resource_path)
	let error = $derived(tools.error?.body?.message || tools.error?.message)

	let listedVersion = $state(0)
	let mayList = $derived.by(() => {
		listedVersion
		return !!opWs && resourcePath?.length > 0 && hasListedMcpTools(opWs, resourcePath)
	})

	function allowListing(path: string | undefined) {
		if (!opWs || !path) return
		rememberListedMcpTools(opWs, path)
		listedVersion += 1
	}

	$effect(() => {
		resourcePath
		opWs
		refreshCount
		const allowed = mayList
		untrack(() => {
			if (allowed) {
				tools.refresh()
			} else {
				tools.clear()
			}
		})
	})

	$effect(() => {
		if (!tool.value.include_tools) {
			tool.value.include_tools = []
		}
		if (!tool.value.exclude_tools) {
			tool.value.exclude_tools = []
		}
	})

	$effect(() => {
		if (resourcePath?.length > 0 && tool.summary?.length === 0) {
			tool.summary = `MCP: ${tool.value.resource_path}`
		}
	})

	const flowStore = flowEditorContext?.flowStore
	let allModules = $derived(getAllModules(flowStore?.val?.value?.modules ?? []))
	let owner = $derived(
		allModules.find(
			(m) => m.value.type === 'aiagent' && m.value.tools?.some((t) => t.id === tool.id)
		)
	)
	// A nested agent's inputs are filled by the model of the agent using it, which cannot pass a
	// resource, so only a step's own MCP tools can take their server per run.
	let nested = $derived(
		!!owner &&
			allModules.some(
				(m) => m.value.type === 'aiagent' && m.value.tools?.some((t) => t.id === owner!.id)
			)
	)

	/** Takes the server from a step input, wired to a flow input of the same name, so each person
	 *  running the agent passes their own. */
	function setPassed(on: boolean) {
		const agent = owner?.value.type === 'aiagent' ? owner.value : undefined
		if (!on) {
			if (tool.value.input && flowStore && agent) {
				unwireMcpInput(flowStore.val, agent.input_transforms, tool.value.input)
			}
			delete tool.value.input
			delete tool.value.provider
			return
		}
		const taken = [
			...mcpPassedInputs(agent?.tools),
			...Object.keys(flowStore?.val?.schema?.properties ?? {})
		]
		tool.value.input = mcpInputName(tool.value.resource_path, taken)
		logFeatureUsage('ai_agent', 'mcp_per_user')
		if (flowStore && agent) {
			wireMcpInputs(flowStore.val, agent.input_transforms, [tool])
		}
	}

	// Recorded on the tool rather than read from `resource_path` at chat time: that server is
	// usually the author's own, which the people chatting cannot read.
	$effect(() => {
		const ws = opWs
		const requested = resourcePath
		const path = tool.value.input ? requested?.replace(/^\$res:/, '') : undefined
		if (!ws || !path) return
		void ResourceService.getResource({ workspace: ws, path })
			.then((r) => {
				const provider = providerKey((r.value as { url?: unknown } | undefined)?.url)
				// Compared to the path this read was for, so a slower read of a previous server
				// cannot record that server's provider.
				if (!tool.value.input || tool.value.resource_path !== requested || opWs !== ws) return
				if (provider) {
					if (tool.value.provider !== provider) tool.value.provider = provider
				} else if (tool.value.provider !== undefined) {
					delete tool.value.provider
				}
			})
			.catch(() => {})
	})

	async function handleOAuthConnected(resourcePath: string, resourceName: string) {
		await resourcePicker?.refreshResources()
		allowListing(resourcePath)
		tool.value.resource_path = resourcePath
		tool.summary = `MCP: ${resourceName}`
	}
</script>

<FlowCard {noEditor} title="MCP tool">
	<div class="flex flex-col gap-4 overflow-auto p-4" style="scrollbar-gutter: stable">
		<div class="w-full">
			<Label label="MCP resource">
				<ResourcePicker
					bind:this={resourcePicker}
					resourceType="mcp"
					placeholder="Select an MCP resource"
					bind:value={tool.value.resource_path}
					workspace={opWs}
					onValueChange={(path) => allowListing(path)}
				/>
			</Label>
		</div>

		{#if !resourcePath}
			<McpConnect
				workspace={opWs!}
				onConnected={(_ws, path) => handleOAuthConnected(path, path.split('/').pop() ?? path)}
			/>
		{/if}

		{#if resourcePath?.length > 0}
			{#if !nested || tool.value.input}
				<div class="flex flex-col gap-1">
					<Toggle
						size="xs"
						textClass="text-xs font-normal text-primary"
						disabled={noEditor}
						bind:checked={() => !!tool.value.input, setPassed}
						options={{
							right: 'Each user uses their own MCP connection',
							rightTooltip:
								'Runs take the MCP connection as an input, so whoever runs the agent acts with their own credentials. The resource above only lists the tools here.'
						}}
					/>
					{#if tool.value.input}
						<span class="text-2xs text-secondary">
							Passed in the input <code>{tool.value.input}</code>, which the run form and the chat
							ask for.
						</span>
					{/if}
				</div>
			{/if}
			<div class="w-full">
				<Label label="Summary">
					<input
						type="text"
						bind:value={tool.summary}
						placeholder="e.g., GitHub MCP"
						class="text-sm w-full"
					/>
				</Label>
			</div>
			<Toggle
				size="xs"
				textClass="text-xs font-normal text-primary"
				disabled={noEditor}
				bind:checked={
					() => tool.requires_approval ?? false, (v) => (tool.requires_approval = v || undefined)
				}
				options={{
					right: 'Require approval',
					rightTooltip:
						'Each call waits for someone to approve or reject it from the run page or the chat, without holding a worker. Other calls in the same turn run right away. A rejected call is reported to the agent as not run. An agent used as a tool of another agent cannot wait, so it leaves such tools out.'
				}}
			/>

			<Section label="Available Tools">
				{#snippet action()}
					<Button
						size="xs"
						color="light"
						onClick={() => {
							allowListing(resourcePath)
							refreshCount += 1
						}}
						startIcon={{ icon: RefreshCw }}
						disabled={tools.status === 'loading'}
					>
						{tools.status === 'loading' ? 'Loading...' : 'Refresh Tools'}
					</Button>
				{/snippet}
				<div class="w-full flex flex-col gap-2">
					{#if error}
						<div class="text-xs text-red-600 dark:text-red-400 mb-4"
							>{`Failed to load tools from MCP connection: ${error}`}</div
						>
					{:else if tools.status === 'loading'}
						<div class="max-h-48 overflow-y-auto border rounded p-2 bg-surface-secondary">
							<div class="text-xs text-secondary italic">Loading tools...</div>
						</div>
					{:else if (tools.value ?? []).length === 0 && !error}
						<div class="max-h-48 overflow-y-auto border rounded p-2 bg-surface-secondary">
							<div class="text-xs text-secondary italic">
								No tools loaded yet. Click "Refresh Tools" to fetch tools from the MCP connection.
							</div>
						</div>
					{:else if (tools.value ?? []).length > 0}
						<div class="max-h-48 overflow-y-auto border rounded p-2 bg-surface-secondary">
							<div class="flex flex-col gap-1">
								{#each tools.value ?? [] as mcpTool}
									<div class="text-xs">
										<span class="font-semibold">{mcpTool.name}</span>
										{#if mcpTool.description}
											<span class="text-secondary">— {mcpTool.description}</span>
										{/if}
									</div>
								{/each}
							</div>
						</div>
					{/if}
				</div>
			</Section>

			{#if tool.value.include_tools && tool.value.exclude_tools}
				<Section label="Tool Filtering">
					<div class="w-full flex flex-col gap-3">
						<div class="flex flex-col gap-2">
							<Label label="Only include specified tools">
								<MultiSelect
									bind:value={tool.value.include_tools}
									items={toolOptions}
									placeholder="Choose tools to include..."
								/>
							</Label>
						</div>
						<div class="flex flex-col gap-2">
							<Label label="Exclude specified tools">
								<MultiSelect
									bind:value={tool.value.exclude_tools}
									items={toolOptions}
									placeholder="Choose tools to exclude..."
								/>
							</Label>
						</div>
					</div>
				</Section>
			{/if}
		{/if}
	</div>
</FlowCard>
