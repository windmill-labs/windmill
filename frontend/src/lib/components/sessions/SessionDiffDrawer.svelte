<script lang="ts">
	import { itemRoute } from '$lib/itemPath'
	import WorkspaceDiffDrawer from './WorkspaceDiffDrawer.svelte'
	import FlowTriggerReview from '../flows/FlowTriggerReview.svelte'
	import { ArrowRight, GitFork, Pencil } from 'lucide-svelte'
	import { userWorkspaces } from '$lib/stores'
	import DevWorkspaceBadge from '$lib/components/DevWorkspaceBadge.svelte'
	import { useSessionDeployModel } from './sessionDeployModel.svelte'
	import type { DeployItem } from './sessionDeployModel'
	import type { DeployResult } from '$lib/utils_workspace_deploy'

	// Session "Edits" drawer. Builds the deploy model over the session
	// workspace's drafts and hands it to WorkspaceDiffDrawer, which renders the
	// tree + scroll-through diff column. The parent workspace only informs the
	// title identity and the compare-page link — deploys land in the session
	// workspace itself.
	let {
		workspaceId,
		parentWorkspaceId,
		chatId,
		keys,
		onDataChanged,
		onItemDeployed,
		onItemDiscarded,
		deployPipeline,
		readOnly = false,
		agentPaths
	}: {
		workspaceId: string
		parentWorkspaceId?: string
		/** CHAT id (Session.chatId — the IndexedDB `chats` key, NOT the session id),
		 *  threaded to the footer's compare-page link as `from_session`: the compare
		 *  page resolves it via readChatModifiedItems to preselect this chat's edits. */
		chatId?: string
		keys?: Set<string>
		/** Notified after a deploy/discard mutated workspace state, so the owner
		 *  (session bar) can refresh its cached draft sources. */
		onDataChanged?: () => void
		/** Mask maintenance, forwarded to the deploy model (see its args' docs):
		 *  a deploy moves the item's mask entry to its deployed path, a discard
		 *  drops it. */
		onItemDeployed?: (item: DeployItem) => void
		onItemDiscarded?: (item: DeployItem) => void
		/** Forwarded to the deploy model: deploys a pipeline folder's draft bundle. */
		deployPipeline?: (folder: string) => Promise<DeployResult>
		/** Forwarded to the deploy model: the session is in Use. */
		readOnly?: boolean
		/** Resource rows that are agents, which get the agent's icon and editor. */
		agentPaths?: Set<string>
	} = $props()

	const isFork = $derived(!!parentWorkspaceId)
	const ws = $derived($userWorkspaces.find((w) => w.id === workspaceId))
	const parentWs = $derived(
		parentWorkspaceId ? $userWorkspaces.find((w) => w.id === parentWorkspaceId) : undefined
	)

	let inner: WorkspaceDiffDrawer | undefined = $state(undefined)
	let triggerReview = $state<FlowTriggerReview>()

	const model = useSessionDeployModel(() => ({
		workspaceId,
		mask: keys,
		onDataChanged,
		onItemDeployed,
		onItemDiscarded,
		deployPipeline,
		reviewFlowTriggers: async (request) =>
			request.workspace === workspaceId && !readOnly ? triggerReview?.ask(request) : undefined,
		readOnly
	}))

	// Editor URL for a row (every item lives in the session workspace).
	function editUrlFor(item: DeployItem): string | undefined {
		const ws = encodeURIComponent(workspaceId)
		const path = item.path
		if (item.deployKind === 'flow') return `${itemRoute('/flows/edit', path)}?workspace=${ws}`
		if (item.deployKind === 'script') return `${itemRoute('/scripts/edit', path)}?workspace=${ws}`
		if (item.deployKind === 'app') return `${itemRoute('/apps/edit', path)}?workspace=${ws}`
		if (item.deployKind === 'raw_app') return `${itemRoute('/apps_raw/edit', path)}?workspace=${ws}`
		if (isAgent(item)) return `${itemRoute('/agents/edit', path)}?workspace=${ws}`
		return undefined
	}

	const isAgent = (item: DeployItem) =>
		item.agent || (item.deployKind === 'resource' && (agentPaths?.has(item.path) ?? false))

	const title = 'Edited during session'

	// Compare page = the batch/PR surface. The footer hands off THIS session's
	// edits via `from_session`, so the compare page opens preselected.
	const compareSessionHref = $derived(
		`/forks/compare?workspace_id=${encodeURIComponent(workspaceId)}&mode=${isFork ? 'fork' : 'draft'}` +
			(chatId ? `&from_session=${encodeURIComponent(chatId)}` : '')
	)

	export function open(focusKey?: string) {
		inner?.open(focusKey)
	}
</script>

<WorkspaceDiffDrawer
	bind:this={inner}
	{model}
	{title}
	{editUrlFor}
	iconKindFor={(item) => (isAgent(item) ? 'agent' : undefined)}
	{compareSessionHref}
	workspaceLabel={ws?.name ?? workspaceId}
	reviewWorkspaceId={workspaceId}
>
	{#snippet titleExtra()}
		<div class="flex items-center gap-1.5 text-xs text-secondary min-w-0">
			{#if isFork}
				<GitFork class="w-3.5 h-3.5 shrink-0" />
				<span class="font-medium truncate" title={ws?.name ?? workspaceId}>
					{ws?.name ?? workspaceId}
				</span>
				{#if ws?.is_dev_workspace}
					<DevWorkspaceBadge
						label={ws.dev_workspace_label}
						color={ws.color}
						fallbackColor="indigo"
					/>
				{/if}
				<ArrowRight class="w-3 h-3 shrink-0 text-tertiary" />
				<span class="font-medium truncate" title={parentWs?.name ?? parentWorkspaceId}>
					{parentWs?.name ?? parentWorkspaceId}
				</span>
			{:else}
				<Pencil class="w-3.5 h-3.5 shrink-0" />
				<span class="font-medium truncate" title={ws?.name ?? workspaceId}>
					{ws?.name ?? workspaceId}
				</span>
			{/if}
		</div>
	{/snippet}
</WorkspaceDiffDrawer>

{#key readOnly ? undefined : workspaceId}
	<FlowTriggerReview bind:this={triggerReview} />
{/key}
