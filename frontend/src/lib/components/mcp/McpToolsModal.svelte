<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import AssistantToolsSection from '$lib/components/copilot/chat/AssistantToolsSection.svelte'
	import { runnableToolset, toolset, type ToolsetLevel } from './toolsets.svelte'

	let {
		open = $bindable(false),
		level,
		workspace,
		superAdmin = false
	}: {
		open: boolean
		level?: ToolsetLevel
		/** Lists the scripts and flows the role offers as tools there, in place of a level's. */
		workspace?: string
		superAdmin?: boolean
	} = $props()

	let blocksClose = $state(false)
	const tools = $derived(
		!open ? undefined : workspace ? runnableToolset(workspace, superAdmin) : level ? toolset(level) : []
	)
	const summaries = $derived(
		(tools ?? [])
			.map((t) => ({
				name: t.name,
				description: t.description,
				parameters: { required: [], ...(t.parameters ?? {}) }
			}))
			.sort((a, b) => a.name.localeCompare(b.name))
	)
</script>

<Modal2
	bind:isOpen={open}
	title="What the client can call"
	fixedWidth="md"
	fixedHeight="lg"
	closeOnOutsideClick={!blocksClose}
	closeOnEscape={!blocksClose}
>
	<div class="flex grow min-h-0 flex-col overflow-hidden">
		{#if tools}
			<AssistantToolsSection
				tools={summaries}
				providerTools={[]}
				active={open}
				bind:blocksClose
				description={workspace
					? `The scripts and flows your role offers in ${workspace}, one tool each.`
					: "Where a workspace's role allows less, the call is refused there."}
			/>
		{:else}
			<p class="p-4 text-xs text-secondary">Loading tools…</p>
		{/if}
	</div>
</Modal2>
