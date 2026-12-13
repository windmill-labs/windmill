<script lang="ts">
	import { untrack, type Snippet } from 'svelte'
	import { AppService } from '$lib/gen'
	import { Loader2 } from 'lucide-svelte'
	import MarkupApprovalGate from '$lib/components/MarkupApprovalGate.svelte'
	import AppTrustPrompt from './editor/AppTrustPrompt.svelte'
	import { hasStoredAppTrust, storeAppTrust } from './appTrust'

	// Mounts an app's editor, whose expressions, frontend scripts, previews and bundle run in
	// this page with the viewer's session, only once the viewer trusts the loaded version: they
	// deployed it, or answered the viewer's trust prompt for it (here or in the viewer).
	// An app seeded from elsewhere (`seedSource`) waits for the viewer to run it instead: its
	// content is not the workspace's, and a link alone can seed it.
	let {
		workspace,
		path,
		version,
		seedSource,
		children
	}: {
		workspace: string
		/** Empty for an app that has no path yet: there is no deployed version to ask about. */
		path: string
		/** The deployed version the editor loaded; the live one when unset. The answer is for
		 * this version, so a deploy landing between the editor's read and this one is not
		 * mounted on an answer about another version. */
		version?: number
		/** Where the editor's content came from, when it is not a saved app or draft. */
		seedSource?: string
		children: Snippet
	} = $props()

	let seedRun = $state(false)

	// Asked once for the app this gate opened on: a later path change (a first deploy, a
	// rename) is the same app in the same editor, which must not unmount.
	let prompt = $state<{ version: number; deployed_by: string; email: string } | undefined>()
	let trusted = $state<boolean | undefined>(undefined)
	untrack(() => {
		if (!path || seedSource) {
			trusted = true
			return
		}
		AppService.getAppEditorTrust({ workspace, path, version })
			.then((r) => {
				const p = r.trust_prompt
				if (version !== undefined && r.version !== version) {
					throw new Error(`asked about version ${version}, answered about ${r.version}`)
				}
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

{#if seedSource && !seedRun}
	<div class="p-4">
		<MarkupApprovalGate
			title="This app has not run yet"
			approveLabel="Run this app"
			onApprove={() => (seedRun = true)}
		>
			{#snippet message()}
				<p>
					This app was loaded from {seedSource}. Running it evaluates its expressions, starts its
					frontend scripts and previews its runnables in this page, with your session. Run it only
					if you trust where it comes from.
				</p>
			{/snippet}
		</MarkupApprovalGate>
	</div>
{:else if trusted === undefined}
	<div class="flex h-full w-full items-center justify-center">
		<Loader2 class="animate-spin" />
	</div>
{:else if trusted}
	{@render children()}
{:else if prompt}
	<AppTrustPrompt deployedBy={prompt.deployed_by} {onContinue} />
{/if}
