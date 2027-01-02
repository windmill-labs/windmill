<script lang="ts">
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { GitForkIcon } from 'lucide-svelte'
	import CreateWorkspaceInner from './CreateWorkspaceInner.svelte'
	import { Alert, Button } from '$lib/components/common'
	import { untrack } from 'svelte'
	import { superadmin, workspaceStore } from '$lib/stores'
	import { workspaceCreationAccess, type WorkspaceCreationAccess } from '$lib/workspaceCreation'
	import { goto } from '$app/navigation'
	import { page } from '$app/state'
	import { toSameOriginRelativePath } from '$lib/logoutRedirect'

	interface Props {
		isFork?: boolean
	}

	let { isFork = false }: Props = $props()
	const rd = toSameOriginRelativePath(page.url.searchParams.get('rd'))

	// Forks stay possible while new workspaces are disabled.
	const access: Promise<WorkspaceCreationAccess> = untrack(() => isFork)
		? Promise.resolve({ allowed: true })
		: workspaceCreationAccess(!!$superadmin)
</script>

<CenteredModal title="{isFork ? 'Forking' : 'New'} Workspace" centerVertically={false}>
	{#if isFork}
		<div class="flex flex-block gap-2 mb-6">
			<GitForkIcon size={16} />
			<span class="text-xs text-normal">Forking </span>
			<span class="text-xs text-emphasis font-semibold">
				{$workspaceStore}
			</span>
		</div>
	{/if}
	{#await access then { reason }}
		{#if reason}
			<Alert type="info" title="New workspaces are disabled">
				<span class="whitespace-pre-line">{reason}</span>
			</Alert>
			<div class="mt-6 flex justify-end">
				<Button variant="default" unifiedSize="md" href="/user/workspaces"
					>Back to workspaces</Button
				>
			</div>
		{:else}
			<CreateWorkspaceInner {isFork} onFinish={() => goto(rd ?? '/')} />
		{/if}
	{/await}
</CenteredModal>
