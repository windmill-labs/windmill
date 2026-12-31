<script lang="ts">
	import { AppService, type GetAppRunApprovalResponse, type Script } from '$lib/gen'
	import { Alert, Badge, Button } from '$lib/components/common'
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import { truncateHash } from '$lib/utils'
	import { ChevronDown, ChevronRight, ExternalLink, ShieldAlert } from 'lucide-svelte'

	// Asked before a Viewer-mode app (or a raw app's SDK token) acts as the viewer, once per
	// deployed version: its runnables start as the app opens and as it is used, with the viewer's
	// access. The server refuses those runs until this records an approval, so this prompt is a
	// consequence of that refusal, never the boundary.
	let {
		workspace,
		path,
		deployedBy,
		alsoRendersWithSession = false,
		onApproved,
		onLeave
	}: {
		workspace: string
		path: string
		deployedBy: string
		/** The app also runs unsandboxed in this page: one answer covers both. */
		alsoRendersWithSession?: boolean
		/** Called once the approval is recorded, with the SDK scopes it covered. */
		onApproved: (sdkScopes: string[]) => void
		onLeave: () => void
	} = $props()

	let info = $state<GetAppRunApprovalResponse | undefined>(undefined)
	let loadError = $state<string | undefined>(undefined)
	let showRunnables = $state(false)
	let shownCode = $state<Record<number, boolean>>({})
	let approving = $state(false)
	let approveError = $state<string | undefined>(undefined)

	async function load() {
		loadError = undefined
		try {
			info = await AppService.getAppRunApproval({ workspace, path })
		} catch (e: any) {
			loadError = e?.body ?? String(e)
		}
	}
	load()

	function runnableHref(kind: string, runnablePath: string): string | undefined {
		const w = encodeURIComponent(workspace)
		if (kind === 'script') return `/scripts/get/${runnablePath}?workspace=${w}`
		if (kind === 'flow') return `/flows/get/${runnablePath}?workspace=${w}`
		return undefined
	}

	async function approve() {
		if (!info) return
		approving = true
		approveError = undefined
		try {
			await AppService.approveAppRun({
				workspace,
				path,
				requestBody: { version: info.version, settings_digest: info.settings_digest }
			})
			onApproved(info.sdk_scopes ?? [])
		} catch (e: any) {
			approveError = e?.body ?? String(e)
			// Deployed again since it was read: show the new version.
			if (e?.status === 409) await load()
		} finally {
			approving = false
		}
	}

	// The deployer of the version this approves, read with it: the embed response may name an
	// older one.
	let shownDeployer = $derived(info?.deployed_by ?? deployedBy)
	let changes = $derived(info?.changes)
	let changeLines = $derived(
		changes
			? [
					...changes.added.map((x) => `Added: ${x}`),
					...changes.changed.map((x) => `Changed: ${x}`),
					...changes.removed.map((x) => `Removed: ${x}`),
					...(changes.settings_changed ? ['Its settings changed'] : [])
				]
			: []
	)
</script>

<div class="px-4 mt-20 max-w-xl mx-auto">
	<div class="border rounded-md p-6 bg-surface shadow-sm flex flex-col gap-4">
		<div class="flex items-center gap-2">
			<ShieldAlert size={20} class="text-yellow-500" />
			<div class="text-lg font-semibold">Run this app with your access?</div>
		</div>
		<div class="flex flex-col gap-2 text-sm text-secondary">
			<p>
				This version was deployed by <span class="font-medium text-primary">{shownDeployer}</span>.
				Its backend scripts run as you, with your access to this workspace, as the app opens and as
				you use it.
				{#if info?.settings_edited_by && info.settings_edited_by !== shownDeployer}
					Its settings were changed since by
					<span class="font-medium text-primary">{info.settings_edited_by}</span>.
				{/if}
				{#if alsoRendersWithSession}
					The app also runs in this page with your Windmill session.
				{/if}
			</p>
			<p class="text-xs text-tertiary"> You won't be asked again until it is deployed again. </p>
		</div>
		{#if changes && changeLines.length > 0}
			<Alert type="info" size="xs" title="Changed since the version you approved">
				<ul class="list-disc pl-4">
					{#each changeLines as line (line)}
						<li>{line}</li>
					{/each}
				</ul>
			</Alert>
		{/if}
		{#if info}
			<div class="flex flex-col gap-2">
				<Button
					variant="subtle"
					unifiedSize="sm"
					wrapperClasses="self-start"
					btnClasses="!w-auto"
					startIcon={{ icon: showRunnables ? ChevronDown : ChevronRight }}
					onclick={() => (showRunnables = !showRunnables)}
				>
					What runs ({info.runnables.length})
				</Button>
				{#if showRunnables}
					<div class="flex flex-col gap-1 text-xs">
						{#each info.runnables as runnable, i (runnable.kind + (runnable.path ?? runnable.name) + i)}
							<div class="flex flex-col gap-1">
								<div class="flex items-center gap-2">
									<span class="text-tertiary w-16 shrink-0">{runnable.kind}</span>
									{#if runnable.path}
										{@const href = runnableHref(runnable.kind, runnable.hash ?? runnable.path)}
										{#if href}
											<a
												{href}
												target="_blank"
												rel="noopener noreferrer"
												class="inline-flex items-center gap-1 text-primary underline"
											>
												{runnable.path}
												<ExternalLink size={12} />
											</a>
										{:else}
											<span class="text-primary">{runnable.path}</span>
										{/if}
										{#if runnable.hash}
											<Badge small>{truncateHash(runnable.hash)}</Badge>
										{/if}
										{#if runnable.deployed_by}
											<span class="text-tertiary">deployed by {runnable.deployed_by}</span>
										{/if}
									{:else}
										<span class="text-primary">{runnable.name}</span>
										<Button
											variant="subtle"
											unifiedSize="2xs"
											onclick={() => (shownCode[i] = !shownCode[i])}
										>
											{shownCode[i] ? 'Hide code' : 'View code'}
										</Button>
									{/if}
								</div>
								{#if shownCode[i] && runnable.content !== undefined}
									<div class="max-h-60 overflow-auto rounded-md border border-light bg-surface">
										<HighlightCode
											language={runnable.language as Script['language']}
											code={runnable.content}
											className="p-2"
										/>
									</div>
								{/if}
							</div>
						{/each}
					</div>
				{/if}
				{#if (info.sdk_scopes ?? []).length > 0}
					<p class="text-xs text-tertiary">
						Its page code can also call Windmill as you: {info.sdk_scopes?.join(', ')}.
					</p>
				{/if}
			</div>
		{:else if loadError}
			<div class="text-red-400 text-xs">{loadError}</div>
		{/if}
		{#if approveError}
			<div class="text-red-400 text-xs">{approveError}</div>
		{/if}
		<div class="flex items-center justify-end gap-2 pt-2">
			<Button variant="default" onclick={onLeave}>Leave</Button>
			<Button variant="accent" loading={approving} disabled={!info} onclick={approve}>
				Run it
			</Button>
		</div>
	</div>
</div>
