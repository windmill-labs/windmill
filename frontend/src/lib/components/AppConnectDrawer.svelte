<script lang="ts">
	import { run } from 'svelte/legacy'

	import { createEventDispatcher } from 'svelte'
	import { Button, Drawer } from './common'
	import DrawerContent from './common/drawer/DrawerContent.svelte'

	import AppConnectInner from './AppConnectInner.svelte'
	import McpConnect from './mcp/McpConnect.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import GoogleSigninButton from './GoogleSigninButton.svelte'
	import IconedResourceType from './IconedResourceType.svelte'
	import { addResourceTitle } from './resourceTypeDisplay'

	interface Props {
		expressOAuthSetup?: boolean
		workspace?: string
	}

	let { expressOAuthSetup = false, workspace = undefined }: Props = $props()

	const operatingWorkspace = useOperatingWorkspace()

	/** Set by `open(rt, fillPath, requiredScopes)`, not by the parent: which resource this run
	 *  fills is a property of the click, and a prop would go stale between two different rows. */
	let fillPath: string | undefined = $state(undefined)
	let requiredScopes: string[] = $state([])
	let viaWorkspaceApp = $state(false)

	let drawer: Drawer | undefined = $state()
	let resourceType = $state('')
	let step = $state(1)
	let disabled = $state(false)
	let isGoogleSignin = $state(false)
	let manual = $state(true)
	let actionLabel: string | undefined = $state(undefined)
	let canGoBack: boolean | undefined = $state(undefined)

	let appConnectInner: AppConnectInner | undefined = $state(undefined)

	// A new MCP server is connected through its own wizard, which discovers the server's auth
	// and signs in; the generic form would only take a raw URL and headers. Filling an existing
	// one keeps the form.
	const mcpWizard = $derived(step > 1 && resourceType === 'mcp' && !fillPath)

	let rtToLoad: string | undefined = $state('')
	/** `fill` connects into a resource that already exists, instead of creating one; filling an
	 *  OAuth resource reconnects it in place. `scopes` replace the provider's defaults.
	 *  `workspaceApp` connects through the workspace's OAuth app when it has one, as triggers do. */
	export async function open(
		rt?: string,
		fill?: string,
		scopes: string[] = [],
		workspaceApp = false
	) {
		fillPath = fill
		requiredScopes = scopes
		viaWorkspaceApp = workspaceApp
		handedOff = false
		rtToLoad = rt
		drawer?.openDrawer?.()
	}

	/**
	 * Hand off to the inner component exactly once per opening. The reactive statement below
	 * re-runs both when `rtToLoad` changes and when `appConnectInner` binds — and it binds
	 * afresh on every opening, since the drawer destroys its content on close. A second
	 * `open()` runs `next()` a second time, which walks a drawer opened on a resource type
	 * straight past the Connect button and into `window.open`; a popup opened from a reactive
	 * effect rather than from the click is blocked, leaving "Finish connection in popup
	 * window" with no popup behind it.
	 *
	 * A flag rather than the last resource type: `open()` with no argument leaves `rtToLoad`
	 * undefined, which compares equal to the initial state and would skip the hand-off
	 * entirely — the resources page opens it that way.
	 */
	let handedOff = false
	function onRtToLoadChange(rtToLoad: string | undefined) {
		if (handedOff) return
		handedOff = true
		appConnectInner?.open(rtToLoad)
	}

	const dispatch = createEventDispatcher()

	run(() => {
		appConnectInner && onRtToLoadChange(rtToLoad)
	})
</script>

<Drawer
	bind:this={drawer}
	on:close={() => {
		step = 1
		handedOff = false
		dispatch('close')
	}}
	size="700px"
>
	<DrawerContent
		title={addResourceTitle(step > 1 ? resourceType : undefined)}
		id="add-resource-drawer"
		on:close={drawer?.closeDrawer}
		tooltip="Resources represent connections to third party systems. Learn more on how to integrate external APIs."
		documentationLink="https://www.windmill.dev/docs/integrations/integrations_on_windmill"
	>
		{#snippet titleExtra()}
			{#if step > 1 && resourceType}
				<IconedResourceType name={resourceType} silent width="20px" height="20px" />
			{/if}
		{/snippet}
		{#if mcpWizard}
			<McpConnect
				bordered={false}
				workspace={workspace ?? $operatingWorkspace!}
				onConnected={(_ws, path) => {
					dispatch('refresh', path)
					drawer?.closeDrawer()
				}}
			/>
		{/if}
		<!-- Kept mounted under the wizard: Back returns to its type list. -->
		<div class={mcpWizard ? 'hidden' : 'contents'}>
			<AppConnectInner
				bind:this={appConnectInner}
				bind:step
				bind:resourceType
				bind:isGoogleSignin
				bind:disabled
				bind:manual
				bind:actionLabel
				bind:canGoBack
				on:close={drawer?.closeDrawer}
				on:refresh
				express={expressOAuthSetup}
				{workspace}
				{fillPath}
				{requiredScopes}
				{viaWorkspaceApp}
			/>
		</div>
		{#snippet actions()}
			<div class="flex gap-1">
				{#if canGoBack}
					<Button variant="default" unifiedSize="md" onClick={() => appConnectInner?.back()}>
						Back
					</Button>
				{/if}
				{#if mcpWizard}
					<!-- The wizard carries its own connect button. -->
				{:else if isGoogleSignin}
					<GoogleSigninButton {disabled} onClick={() => appConnectInner?.next()} />
				{:else}
					<Button
						variant="accent"
						unifiedSize="md"
						{disabled}
						onClick={() => appConnectInner?.next()}
					>
						{actionLabel ?? 'Next'}
					</Button>
				{/if}
			</div>
		{/snippet}
	</DrawerContent>
</Drawer>
