<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import { run } from 'svelte/legacy'

	import ScriptPicker from '$lib/components/ScriptPicker.svelte'
	import { Alert, Button } from '$lib/components/common'
	import { page } from '$app/stores'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
	import InstanceUiSync from '$lib/components/InstanceUiSync.svelte'
	import { userStore, workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import TokensDrawer from '$lib/components/account/TokensDrawer.svelte'
	import { generateRandomString } from '$lib/utils'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import WorkspaceMenu from '$lib/components/sidebar/WorkspaceMenu.svelte'
	import { Menubar } from '$lib/components/meltComponents'
	import { parseHttpUrl } from '$lib/logoutRedirect'

	let itemPath: string | undefined = $state(undefined)
	let itemKind: 'script' | 'flow' | 'app' = $state('script')
	let clientName = $page.url.searchParams.get('domain') ?? undefined
	const redirectURL = parseHttpUrl($page.url.searchParams.get('redirect_uri'))

	let userSettings: TokensDrawer | undefined = $state()
	let token: string | undefined = $state(undefined)
	let scopes: string[] = $state([])

	async function createWebhook(path: string, kind: 'script' | 'flow' | 'app', token: string) {
		try {
			let webhook: string
			switch (kind) {
				case 'script':
					webhook = `${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', $workspaceStore ?? '')}/jobs/run/p/${path}`
					redirectSuccess(webhook, token)
					break
				case 'flow':
					webhook = `${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', $workspaceStore ?? '')}/jobs/run/f/${path}`
					redirectSuccess(webhook, token)
					break
				default:
					sendUserToast('Invalid item type', true)
					break
			}
		} catch (error) {
			sendUserToast(error, true)
		}
	}

	function redirectSuccess(webhook: string, token: string) {
		if (!redirectURL) return
		const webhook_url = new URL(webhook)
		webhook_url.searchParams.append('token', token)
		const url = new URL(redirectURL)
		url.searchParams.append('webhook_url', webhook_url.toString())
		window.location.href = url.toString()
	}

	function redirectCancel(e: string): void {
		if (!redirectURL) return
		const url = new URL(redirectURL)
		url.searchParams.append('error', e)
		window.location.href = url.toString()
	}

	function updateTokenAndScope(scriptPath: string | undefined) {
		if (!scriptPath) {
			scopes = []
			token = undefined
			return
		}

		token = undefined

		scopes = [`jobs:run:${itemKind}s:${scriptPath}`]
	}
	run(() => {
		updateTokenAndScope(itemPath)
	})
</script>

<!-- This page skips the logged layout, which is what normally loads the API base url. -->
<InstanceUiSync />
<TokensDrawer
	bind:this={userSettings}
	onTokenCreated={(newToken) => {
		token = newToken
	}}
	newTokenLabel={`webhook-${$userStore?.username ?? 'superadmin'}-${generateRandomString(4)}`}
	{scopes}
/>

<div class="flex items-center justify-center h-screen w-screen min-w-0">
	<div class="flex flex-col gap-5 min-w-0 px-2">
		<div class="flex flex-row gap-3 items-center justify-center break-words whitespace-normal py-8">
			<h1 class="!text-3xl font-semibold text-center"
				>{`${clientName} wants to create a webhook`}</h1
			>
		</div>
		{#if redirectURL}
			<p class="text-center text-sm text-secondary">
				The webhook URL and its token will be sent to <b>{redirectURL.host}</b>
			</p>
		{:else}
			<Alert type="error" title="Invalid redirect address">
				This link has no valid http or https redirect address, so the request cannot be completed.
			</Alert>
		{/if}
		<div class="flex flex-row gap-3 items-center">
			<div
				class="flex items-center justify-center min-w-10 w-10 h-10 border-2 border-blue-500 text-blue-500 font-bold rounded-full"
			>
				1
			</div>
			<h2>Select the script or flow to be triggered by the webhook</h2>
		</div>
		<div class="flex flex-row items-center justify-center w-100%">
			<div class="flex flex-col items-center gap-3 w-full">
				<div class="flex flex-row items-center justify-center w-full">
					<span class="flex justify-end w-full items-right"> Selected Workspace: </span>
					<Menubar>
						{#snippet children({ createMenu })}
							<WorkspaceMenu strictWorkspaceSelect {createMenu} />
						{/snippet}
					</Menubar>
				</div>
				<ScriptPicker
					allowEdit={false}
					allowFlow={true}
					allowRefresh={true}
					bind:scriptPath={itemPath}
					bind:itemKind
				/>
				<h4>or</h4>
				<div class="flex flex-row gap-2">
					<Button size="xs" variant="default" target="_blank" href="/scripts/add"
						>Create new script</Button
					>
					<Button size="xs" variant="default" target="_blank" href="/flows/add"
						>Create new flow</Button
					>
				</div>
			</div>
		</div>
		<div class="flex flex-row gap-3 items-center mt-3">
			<div
				class="flex items-center justify-center w-10 h-10 border-2 border-blue-500 text-blue-500 font-bold rounded-full min-w-10"
			>
				2
			</div>
			<h2>Create a token for this webhook</h2>
			<Tooltip customSize="150%">
				By generating a webhook specific token, you get a token that can only be used to trigger
				this {itemKind}, making it safe to share without risk of impersonation. You can also opt to
				use another token by entering it in the input field directly.
			</Tooltip>
		</div>
		<div class="flex flex-row items-center justify-center">
			<div class="flex flex-col items-center gap-5 w-100%">
				<div class="flex flex-row items-center gap-2">
					<input
						bind:value={token}
						disabled={itemPath == undefined}
						placeholder="enter or generate token"
						class="!text-md min-w-10 max-w-40"
					/>
					<Button
						size="md"
						btnClasses="whitespace-normal break-words flex flex-wrap"
						disabled={itemPath == undefined}
						on:click={() => userSettings?.openDrawer()}
					>
						Generate webhook-specific Token
					</Button>
				</div>
				<div class="flex flex-row gap-2 mt-10">
					<Button
						disabled={!redirectURL || !itemPath || !token || token === ''}
						btnClasses="whitespace-normal break-words flex flex-wrap"
						on:click={() => itemPath && token && createWebhook(itemPath, itemKind, token)}
						>Approve and share with {clientName}</Button
					>
					<Button
						color="red"
						disabled={!redirectURL}
						on:click={() => redirectCancel('user_canceled')}>Cancel</Button
					>
				</div>
			</div>
		</div>
	</div>
</div>
