<script lang="ts">
	/**
	 * Records a raw app's session for its Hub page: the app runs full-screen, the
	 * user drives it, and what they did becomes a step-by-step recording visitors
	 * can replay before forking the project. A raw app cannot demo itself with a
	 * job log the way a script or flow does — this is its equivalent.
	 */
	import { hasStoredAppTrust, storeAppTrust } from '$lib/components/apps/appTrust'
	import AppTrustPrompt from '$lib/components/apps/editor/AppTrustPrompt.svelte'
	import { Button } from '$lib/components/common'
	import RawAppPreview from '$lib/components/raw_apps/RawAppPreview.svelte'
	import RawAppRecordingReplay from '$lib/components/recording/RawAppRecordingReplay.svelte'
	import { createRawAppRecording } from '$lib/components/recording/rawAppRecording.svelte'
	import type { RawAppRecording } from '$lib/components/recording/types'
	import type { Runnable } from '$lib/components/raw_apps/rawAppPolicy'
	import { AppService } from '$lib/gen'
	import { userStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { Check, Circle, Download, Loader2, Square } from 'lucide-svelte'
	import { onDestroy, setContext } from 'svelte'

	interface Props {
		workspace: string
		path: string
		/** Saves the finished recording against the Hub item. Absent while the
		 * project has no Hub draft yet, which leaves Download as the only action. */
		onsave?: (recording: RawAppRecording) => Promise<boolean>
	}

	let { workspace, path, onsave }: Props = $props()

	const recorder = createRawAppRecording()

	let app = $state<any>(undefined)
	// The publisher's isolation opt-in decides this, exactly as in the viewer:
	// forcing the unsandboxed path here would run a bundle its own author marked
	// untrusted same-origin with the session of whoever is recording it. An
	// isolated app simply cannot be recorded — its DOM is unreachable by design.
	// The server decides it as for the viewer (a non-member is isolated too), and it is isolated
	// for a viewer who has not trusted the version loaded here (`AppTrustPrompt`).
	let renderTrusted = $state(false)
	let viewerIsolates = $state(true)
	/** Set while the viewer is to be asked about the version loaded here. */
	let trustPrompt = $state<
		| { version: number; deployed_by: string; deployed_by_viewer?: boolean; email: string }
		| undefined
	>()
	let sandboxed = $derived(viewerIsolates || !renderTrusted)
	setContext('IS_APP_UNSANDBOXED', {
		get value() {
			return app !== undefined && !sandboxed
		}
	})
	let loadError = $state<string | undefined>(undefined)
	let iframe = $state<HTMLIFrameElement | undefined>(undefined)
	let recording = $state<RawAppRecording | undefined>(undefined)
	let saving = $state(false)

	async function load() {
		try {
			// The lite read carries the bundle of the version it returns, the one asked about below.
			const loaded: any = await AppService.getAppLiteByPath({ workspace, path })
			const version: number | undefined = loaded?.versions?.at(-1)
			const trust = await AppService.getAppEditorTrust({ workspace, path, version })
			const prompt = trust.trust_prompt
			viewerIsolates = trust.viewer_isolates
			const sameVersion = version !== undefined && trust.version === version
			renderTrusted =
				sameVersion && (!prompt || hasStoredAppTrust(trust.viewer_email, workspace, path, prompt))
			trustPrompt =
				sameVersion && prompt && !renderTrusted
					? { ...prompt, email: trust.viewer_email }
					: undefined
			app = loaded
		} catch (e: any) {
			loadError = e?.body ?? e?.message ?? String(e)
		}
	}
	load()

	// Showing the replay unmounts the preview, so "Record again" has to wait for the
	// fresh one: `iframe` still points at the removed document until it mounts and
	// hands its own back.
	let startWhenReady = $state(false)

	function start() {
		if (recording) {
			recording = undefined
			startWhenReady = true
			return
		}
		beginRecording()
	}

	function beginRecording() {
		if (!iframe) return
		if (!recorder.start(iframe, { appPath: path, workspace })) {
			sendUserToast('Cannot record this app: its bundle runs sandbox-isolated', true)
			return
		}
		sendUserToast(
			'Recording — walk through the app as a visitor would. Passwords are masked; mark ' +
				'sensitive elements with data-wm-no-record to leave them out.'
		)
	}

	function onIframe(el: HTMLIFrameElement | undefined) {
		iframe = el
		if (el && startWhenReady) {
			startWhenReady = false
			beginRecording()
		}
	}

	async function stop() {
		recording = await recorder.stop()
	}

	async function save() {
		if (!recording || !onsave) return
		saving = true
		try {
			if (await onsave(recording)) recording = undefined
		} finally {
			saving = false
		}
	}

	onDestroy(() => {
		// Not awaited: the drawer is going away, and the recorder resolves on its own
		// once the document it was reading is gone.
		if (recorder.active) recorder.stop()
	})
</script>

<div class="flex flex-col h-full min-h-0 gap-2">
	<div class="flex items-center gap-2 shrink-0 flex-wrap">
		<span class="text-sm font-semibold text-primary">{path}</span>
		{#if !app || trustPrompt}
			<!-- Nothing to record yet. -->
		{:else if sandboxed}
			<span class="text-xs text-secondary">Sandbox-isolated: not recordable</span>
		{:else if recorder.active || recorder.stopping}
			<span class="flex items-center gap-1 text-xs text-primary">
				<Circle size={10} class="text-red-500 animate-pulse" fill="currentColor" />
				{recorder.stepCount} step{recorder.stepCount === 1 ? '' : 's'}
			</span>
			<Button
				size="xs"
				variant="border"
				loading={recorder.stopping}
				startIcon={{ icon: Square }}
				onclick={stop}
			>
				{recorder.stopping ? 'Waiting for the job…' : 'Stop recording'}
			</Button>
		{:else}
			<!-- While the replay is showing there is no preview and so no iframe; the
			     re-record path remounts one and starts against it. -->
			<Button
				size="xs"
				variant="accent"
				disabled={!iframe && !recording}
				startIcon={{ icon: Circle }}
				onclick={start}
			>
				{recording ? 'Record again' : 'Start recording'}
			</Button>
		{/if}
		{#if recording}
			<span class="text-xs text-secondary">
				{recording.steps.length} step{recording.steps.length === 1 ? '' : 's'} captured
			</span>
			<div class="ml-auto flex items-center gap-2">
				<Button
					size="xs"
					variant="border"
					startIcon={{ icon: Download }}
					onclick={() => recorder.download(recording!)}
				>
					Download
				</Button>
				{#if onsave}
					<Button
						size="xs"
						variant="accent"
						loading={saving}
						startIcon={{ icon: Check }}
						onclick={save}
					>
						Save as recording
					</Button>
				{/if}
			</div>
		{/if}
	</div>

	{#if loadError}
		<div class="text-sm text-red-600 dark:text-red-400">Could not load the app: {loadError}</div>
	{:else if !app}
		<div class="flex items-center gap-2 text-sm text-secondary">
			<Loader2 size={14} class="animate-spin" /> Loading the app…
		</div>
	{:else if trustPrompt && !viewerIsolates}
		<AppTrustPrompt
			deployedBy={trustPrompt.deployed_by}
			deployedByViewer={trustPrompt.deployed_by_viewer}
			onContinue={() => {
				if (!trustPrompt) return
				storeAppTrust(trustPrompt.email, workspace, path, trustPrompt)
				trustPrompt = undefined
				renderTrusted = true
			}}
		/>
	{:else if sandboxed}
		<div class="text-sm text-secondary max-w-2xl">
			This app runs isolated for you, in an opaque-origin frame that nothing on this page can read,
			including the recorder. That is the case when it is opted into sandbox isolation (turn it off
			in the app's settings to record a demo of it), when you are not a member of its workspace, or
			when it was deployed again while loading (reopen this step).
		</div>
	{:else if recording}
		<!-- What was captured, in the same player the Hub page will use. -->
		<div class="flex-1 min-h-0">
			<RawAppRecordingReplay {recording} />
		</div>
	{:else}
		<div class="flex-1 min-h-0 border rounded-md overflow-hidden">
			<RawAppPreview
				{workspace}
				user={$userStore}
				secret={app.bundle_secret}
				{path}
				runnables={(app.value?.runnables ?? {}) as Record<string, Runnable>}
				oniframe={onIframe}
				ownsPageUrl={false}
			/>
		</div>
	{/if}
</div>
