<script lang="ts">
	import { WorkspaceService } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { Button } from '../common'
	import ScriptPicker from '../ScriptPicker.svelte'
	import SettingCard from '../instanceSettings/SettingCard.svelte'
	import Alert from '../common/alert/Alert.svelte'
	import CollapseLink from '../CollapseLink.svelte'
	import { resource } from 'runed'

	// Stored as `script/<path>` or `flow/<path>`.
	const stored = resource(
		() => $workspaceStore,
		async (workspace, _prev, { signal }) => {
			if (!workspace) return ''
			const settings = await WorkspaceService.getSettings({ workspace })
			if (signal.aborted) throw new DOMException('superseded', 'AbortError')
			return settings.post_fork_script ?? ''
		}
	)

	// Reset to the stored value whenever it reloads; the picker overrides them while editing.
	let itemKind: 'script' | 'flow' | 'app' = $derived(
		stored.current?.startsWith('flow/') ? 'flow' : 'script'
	)
	let path: string | undefined = $derived(
		stored.current ? stored.current.slice(stored.current.indexOf('/') + 1) : undefined
	)
	let saving = $state(false)
	// Collapsed while unset, so a tab most workspaces never need this in stays about data tables.
	let open = $derived(!!stored.current)

	let value = $derived(path ? `${itemKind}/${path}` : '')
	let changed = $derived(stored.current !== undefined && value !== stored.current)

	async function save() {
		if (!$workspaceStore) return
		saving = true
		try {
			await WorkspaceService.editPostForkScript({
				workspace: $workspaceStore,
				requestBody: { path: value || undefined }
			})
			await stored.refetch()
			sendUserToast(value ? 'Post-fork script saved' : 'Post-fork script removed')
		} finally {
			saving = false
		}
	}
</script>

<div class="mt-8">
	<CollapseLink text="Post-fork script" bind:open>
		<SettingCard>
			<span class="text-secondary font-normal text-xs mb-1">
				Each new fork of this workspace runs this script or flow in itself, with no arguments, once its data tables are copied. Use it to grant roles, set up foreign servers or seed data in the fork's data tables; a data table the forker keeps shared is this workspace's own, so it writes there. If it fails, the fork is kept and the failure shows in its runs. Forks of a fork run it too.
			</span>
			<Alert type="info" title="Runs as g/post_fork_script" size="xs" class="mb-2">
				Not as the user who forks, so whoever can edit the script cannot act as them. The group starts
				with no access: grant it what the script needs, such as the data table permissions it uses.
				Forks copy the group with its grants.
			</Alert>
			<div class="flex flex-row gap-2 items-center">
				{#key stored.current}
					<ScriptPicker
						initialPath={path}
						bind:scriptPath={path}
						bind:itemKind
						allowFlow
						clearable
						disabled={stored.current === undefined}
					/>
				{/key}
				<Button variant="accent" unifiedSize="md" disabled={!changed || saving} onclick={save}>
					Save
				</Button>
			</div>
		</SettingCard>
	</CollapseLink>
</div>
