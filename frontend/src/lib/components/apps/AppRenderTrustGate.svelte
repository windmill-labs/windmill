<script module lang="ts">
	export type TrustGateRender = {
		/** The editor must render its preview isolated: the viewer has not chosen to run this
		 * app with their access yet. */
		isolated: boolean
		/** Resolves once the viewer chooses to run this app with their access; the preview's
		 * backend runs that would run as them wait on it. */
		waitToRun: () => Promise<void>
	}
</script>

<script lang="ts">
	import { untrack, type Snippet } from 'svelte'
	import { AppService } from '$lib/gen'
	import { Loader2 } from 'lucide-svelte'
	import { Alert } from '$lib/components/common'
	import MarkupApprovalGate from '$lib/components/MarkupApprovalGate.svelte'
	import { setAppRunHold } from './appRunHold'
	import {
		hasStoredAppTrust,
		SANDBOX_ISSUE_URL,
		storeAppTrust,
		type TrustSubject
	} from './appTrust'

	// An app's editor runs its expressions, frontend scripts, previews and bundle in this page
	// with the viewer's session. It mounts at once, but runs the app with that access only once
	// the viewer trusts the loaded version: they deployed it, or chose to trust its deployer
	// (here or in the viewer). Until then a raw app's preview renders isolated (`isolate`) and a
	// low-code app's does not run at all (`pause`, see appRunHold.ts), with one inline action to
	// run it. A raw app isolated for the viewer anyway (its sandbox setting, or a non-member)
	// shows nothing: running it with their access would not change its preview.
	// An app seeded from elsewhere (`seedSource`) waits for the viewer to open it instead: its
	// content is not the workspace's, and a link alone can seed it.
	let {
		workspace,
		path,
		version,
		seedSource,
		draftOf,
		inline,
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
		/** Whose unsaved draft the editor loaded. Nobody deployed it, so trusting its author
		 * here is not remembered, and a deployer the viewer trusts does not cover it. */
		draftOf?: string
		/** What the editor does until the viewer chooses to run the app with their access. */
		inline: 'isolate' | 'pause'
		children: Snippet<[TrustGateRender]>
	} = $props()

	let seedRun = $state(false)

	// Asked once for the app this gate opened on: a later path change (a first deploy, a
	// rename) is the same app in the same editor, which must not unmount.
	let prompt = $state<
		| (TrustSubject & { deployed_by: string; deployed_by_viewer?: boolean; email: string })
		| undefined
	>()
	let trusted = $state<boolean | undefined>(undefined)
	// The preview is isolated for this viewer whatever they choose (its sandbox setting, or a
	// non-member): the bar shows only once a backend run waits for them.
	let alwaysIsolated = $state(false)
	let runsWaiting = $state(0)
	untrack(() => {
		if (!path || seedSource) {
			trusted = true
			return
		}
		AppService.getAppEditorTrust({ workspace, path, version })
			.then((r) => {
				if (version !== undefined && r.version !== version) {
					throw new Error(`asked about version ${version}, answered about ${r.version}`)
				}
				const p = draftOf ? { version: -1, deployed_by: draftOf } : r.trust_prompt
				if (!p || (!draftOf && hasStoredAppTrust(r.viewer_email, workspace, path, p))) {
					trusted = true
				} else {
					prompt = { ...p, email: r.viewer_email }
					alwaysIsolated = inline === 'isolate' && r.viewer_isolates
					trusted = false
				}
			})
			.catch((e) => {
				console.error('Could not read whether to ask before opening this app', e)
				prompt = { version: -1, deployed_by: 'another member', email: '' }
				trusted = false
			})
	})

	let releaseRuns: (() => void) | undefined
	const runsReleased = new Promise<void>((resolve) => (releaseRuns = resolve))

	function subject(p: { deployed_by: string; deployed_by_viewer?: boolean }): string {
		if (draftOf) return `draft of ${draftOf}`
		return p.deployed_by_viewer ? 'deployed under your name' : `deployed by ${p.deployed_by}`
	}

	function onContinue() {
		if (prompt && prompt.version >= 0) {
			storeAppTrust(prompt.email, workspace, path, prompt)
		}
		trusted = true
		releaseRuns?.()
	}

	setAppRunHold({
		get held() {
			return inline === 'pause' && trusted !== true
		},
		released: runsReleased
	})

	const render: TrustGateRender = {
		get isolated() {
			return trusted !== true || alwaysIsolated
		},
		waitToRun: async () => {
			if (trusted) return
			runsWaiting++
			await runsReleased
		}
	}
</script>

{#if seedSource && !seedRun}
	<div class="p-4">
		<MarkupApprovalGate
			title="Create an app from {seedSource}"
			approveLabel="Open in the editor"
			onApprove={() => {
				seedRun = true
			}}
		>
			{#snippet message()}
				<p>
					This opens a new, unsaved app with the content of {seedSource}. In the editor its
					expressions, frontend scripts and runnable previews run in this page with your session, so
					open it only if you trust where it comes from.
				</p>
			{/snippet}
		</MarkupApprovalGate>
	</div>
{:else if trusted === undefined}
	<div class="flex h-full w-full items-center justify-center">
		<Loader2 class="animate-spin" />
	</div>
{:else}
	<!-- One tree whether trusted or not: running it with the viewer's access must not lose
	     what they did in the editor meanwhile. -->
	<div class="flex h-full w-full flex-col">
		{#if !trusted && prompt && (!alwaysIsolated || runsWaiting > 0)}
			{#if inline === 'pause'}
				<Alert
					type="info"
					size="xs"
					notRounded
					title={`Preview paused: ${subject(prompt)}`}
					actions={[{ label: 'Run preview', onClick: onContinue }]}
				>
					Its components, expressions and runnables don't run until you run the preview, with your
					access.
					{#if prompt.deployed_by_viewer}
						You'll be asked again after its next deploy.
						{@render sandboxHint()}
					{:else if !draftOf}
						You won't be asked again about what {prompt.deployed_by} deploys here.
					{/if}
				</Alert>
			{:else}
				<Alert
					type="info"
					size="xs"
					notRounded
					title={`Preview isolated: ${subject(prompt)}`}
					actions={[{ label: 'Run with your access', onClick: onContinue }]}
				>
					{#if runsWaiting > 0}
						Its backend runs wait until you run it with your access.
					{:else}
						It can't act as you, so what in it needs your access may not work.
					{/if}
					{#if prompt.deployed_by_viewer}
						You'll be asked again after its next deploy.
						{@render sandboxHint()}
					{:else if !draftOf}
						You won't be asked again about what {prompt.deployed_by} deploys here.
					{/if}
				</Alert>
			{/if}
		{/if}
		<div class="min-h-0 flex-1">
			{@render children(render)}
		</div>
	</div>
{/if}

{#snippet sandboxHint()}
	Turn on Sandbox isolation in the app's settings and you won't be asked again. If something in the
	app stops working once sandboxed,
	<a href={SANDBOX_ISSUE_URL} target="_blank" rel="noopener noreferrer" class="underline"
		>report it as a GitHub issue</a
	>.
{/snippet}
