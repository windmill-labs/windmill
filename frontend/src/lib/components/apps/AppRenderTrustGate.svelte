<script lang="ts">
	import { untrack, type Snippet } from 'svelte'
	import { AppService } from '$lib/gen'
	import { Loader2 } from 'lucide-svelte'
	import AppTrustPrompt from './editor/AppTrustPrompt.svelte'
	import { hasStoredAppTrust, storeAppTrust } from './appTrust'

	// Mounts an app's editor, whose expressions, frontend scripts, previews and bundle run in
	// this page with the viewer's session, only once the viewer trusts the live version: they
	// deployed it, or answered the viewer's trust prompt for it (here or in the viewer).
	let {
		workspace,
		path,
		children
	}: {
		workspace: string
		/** Empty for an app that has no path yet: there is no deployed version to ask about. */
		path: string
		children: Snippet
	} = $props()

	// Asked once for the app this gate opened on: a later path change (a first deploy, a
	// rename) is the same app in the same editor, which must not unmount.
	let prompt = $state<{ version: number; deployed_by: string; email: string } | undefined>()
	let trusted = $state<boolean | undefined>(undefined)
	untrack(() => {
		if (!path) {
			trusted = true
			return
		}
		AppService.getAppEditorTrust({ workspace, path })
			.then((r) => {
				const p = r.trust_prompt
				if (!p || hasStoredAppTrust(r.viewer_email, workspace, path, p.version)) {
					trusted = true
				} else {
					prompt = { ...p, email: r.viewer_email }
					trusted = false
				}
			})
			.catch((e) => {
				console.error('Could not read whether to ask before opening this app', e)
				prompt = { version: -1, deployed_by: 'another member', email: '' }
				trusted = false
			})
	})

	function onContinue() {
		if (prompt && prompt.version >= 0) {
			storeAppTrust(prompt.email, workspace, path, prompt.version)
		}
		trusted = true
	}
</script>

{#if trusted === undefined}
	<div class="flex h-full w-full items-center justify-center">
		<Loader2 class="animate-spin" />
	</div>
{:else if trusted}
	{@render children()}
{:else if prompt}
	<AppTrustPrompt deployedBy={prompt.deployed_by} {onContinue} />
{/if}
