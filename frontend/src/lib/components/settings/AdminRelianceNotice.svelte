<script lang="ts">
	import { GranularAclService, TokenService, type TokenAdminReliance } from '$lib/gen'
	import { Alert, Button } from '../common'
	import CollapseLink from '../CollapseLink.svelte'
	import { sendUserToast } from '$lib/toast'
	import { resource } from 'runed'

	interface Props {
		/** The workspaces the token reaches; undefined for every workspace the user is in. */
		workspaceIds: string[] | undefined
		/** The token's scopes; undefined or empty for an unscoped token. */
		scopes: string[] | undefined
		readOnly?: boolean
		/** What reaches less: a token, or a connection being approved. */
		noun?: 'token' | 'connection'
	}

	let { workspaceIds, scopes, readOnly = false, noun = 'token' }: Props = $props()

	let adding = $state(false)

	const res = resource(
		() => ({
			ws: workspaceIds ? [...workspaceIds] : undefined,
			sc: scopes && scopes.length > 0 ? [...scopes] : undefined,
			ro: readOnly
		}),
		async ({ ws, sc, ro }, _, { signal }) => {
			if (ws && ws.length === 0) return []
			const out = await TokenService.getTokenAdminReliance({
				requestBody: { workspace_ids: ws, scopes: sc, read_only: ro }
			}).catch(() => [])
			// A superseded fetch must not overwrite the newer one.
			if (signal.aborted) throw new DOMException('superseded', 'AbortError')
			return out
		},
		{ debounce: 300 }
	)
	const reliance = $derived(res.current ?? [])

	async function addMe(r: TokenAdminReliance, folders: string[]) {
		adding = true
		try {
			for (const folder of folders) {
				await GranularAclService.addGranularAcls({
					workspace: r.workspace_id,
					path: folder,
					kind: 'folder',
					requestBody: { owner: `u/${r.username}`, write: true }
				})
			}
			sendUserToast(
				folders.length === 1
					? `Added you as a writer of ${folders[0]}`
					: `Added you as a writer of ${folders.length} folders`
			)
		} catch (e) {
			sendUserToast(`Could not add you to the folder: ${e?.body ?? e}`, true)
		}
		adding = false
		await res.refetch()
	}

	const many = $derived(reliance.length > 1)

	function foldersLabel(r: TokenAdminReliance) {
		const count = r.folders_total === 1 ? 'A folder' : `${r.folders_total} folders`
		return `${count} ${r.folders_write ? 'you cannot write to' : 'you are not a member of'}`
	}
</script>

{#if reliance.length > 0}
	<Alert
		type="warning"
		title={`Without your admin rights, this ${noun} reaches less than you do`}
		size="xs"
		collapsible
	>
		<div class="flex flex-col gap-3">
			<p>
				Workspace admin rights are off, so the {noun}, and the jobs it starts, act as a regular
				member. Your admin role gives you the access below; the {noun} will not have it.
			</p>
			<!-- Up to 50 workspaces of up to 50 folders each: unbounded, this list pushes the form
				it sits in (the CLI login page, the token drawer) out of the window. -->
			<div class="flex flex-col gap-3 max-h-64 overflow-y-auto">
				{#each reliance as r (r.workspace_id)}
					<div class="flex flex-col gap-1.5">
						{#if many}
							<span class="font-semibold text-emphasis">In {r.workspace_id}</span>
						{/if}
						{#if r.folders_total > 0}
							<CollapseLink text={foldersLabel(r)}>
								<div class="flex flex-wrap items-center gap-x-3 gap-y-1">
									{#each r.folders as folder (folder)}
										<span class="inline-flex flex-wrap items-center gap-1">
											<code class="break-all">f/{folder}</code>
											<Button
												variant="default"
												unifiedSize="2xs"
												disabled={adding}
												onclick={() => addMe(r, [folder])}>Add me as writer</Button
											>
										</span>
									{/each}
									{#if r.folders.length > 1}
										<span class="inline-flex">
											<Button
												variant="default"
												unifiedSize="2xs"
												disabled={adding}
												onclick={() => addMe(r, r.folders)}
											>
												Add me to {r.folders.length === r.folders_total
													? 'all of them'
													: `these ${r.folders.length}`}
											</Button>
										</span>
									{/if}
								</div>
							</CollapseLink>
						{/if}
						{#if r.assets.length > 0}
							<div class="flex flex-col gap-0.5">
								<span>What the {noun}'s scripts and flows use, outside your own access:</span>
								<ul class="list-disc pl-4">
									{#each r.assets as a (`${a.runnable_kind}:${a.runnable_path}:${a.kind}:${a.path}`)}
										<li>
											<code>{a.runnable_path}</code> uses {a.kind} <code>{a.path}</code>
										</li>
									{/each}
								</ul>
							</div>
						{/if}
						{#if r.other_users_items > 0}
							<span>
								{r.other_users_items === 1
									? "1 item in another user's space is not shared with you. Ask its owner to share it, or move it into a folder."
									: `${r.other_users_items} items in other users' spaces are not shared with you. Ask their owners to share them, or move them into a folder.`}
							</span>
						{/if}
						{#if r.admin_only.length > 0}
							<span>
								It will be refused what only an admin can do: {r.admin_only.join('; ')}. Turn on
								Workspace admin rights if it needs that.
							</span>
						{/if}
					</div>
				{/each}
			</div>
			<p class="text-2xs text-secondary">
				Variables, and resources a script reads from a path built at runtime, are not checked.
			</p>
		</div>
	</Alert>
{/if}
