<script lang="ts">
	import { Alert, Badge, Button } from '$lib/components/common'
	import type { AIProviderModel } from '$lib/gen'
	import {
		aiReviewModel,
		copilotInfo,
		setAiReviewModelPick,
		tryResolveModelFor,
		type CopilotInfo
	} from '$lib/aiStore'
	import ProviderModelSelector from '$lib/components/copilot/chat/ProviderModelSelector.svelte'
	import type { ReasoningProviderModel } from '$lib/components/copilot/reasoningRegistry'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { Loader2, MessageSquarePlus, Sparkles, WandSparkles, X } from 'lucide-svelte'
	import OpenInSessionButton, {
		type OpenInSessionSource
	} from '$lib/components/sessions/OpenInSessionButton.svelte'
	import { AIBtnClasses } from '$lib/components/copilot/chat/AIButtonStyle'
	import { buildCompareUrl } from '$lib/components/copilot/chat/global/pageNavigation'
	import type { SessionTarget } from '$lib/components/sessions/sessionState.svelte'
	import {
		instructionsWorkspace,
		reviewChanges,
		scopeItems,
		scopeWorkspace,
		type AiReviewFinding,
		type AiReviewResult,
		type ReviewScope
	} from './aiReview'

	interface Props {
		scope: ReviewScope
		/**
		 * Where the review runs: the items selected for deploy, the request form, an open request,
		 * the drafts selected on the drafts page, one draft's diff, or a session's edits.
		 */
		source:
			| 'selection'
			| 'request_form'
			| 'open_request'
			| 'drafts'
			| 'draft_diff'
			| 'session_edits'
		/** Absent before the request exists: findings are then only shown, for the author to act on. */
		onPost?: (finding: AiReviewFinding) => Promise<void>
		/** The reviewed workspace's AI config, when it is not the tab's (an AI session's). */
		info?: CopilotInfo
		/** The model to start on instead of the review's own pick or the workspace default (an AI session's own). */
		defaultModel?: ReasoningProviderModel
	}

	let { scope, source, onPost, info, defaultModel }: Props = $props()

	let items = $derived(scopeItems(scope))
	let workspaceId = $derived(scopeWorkspace(scope))
	let instructionsWorkspaceId = $derived(instructionsWorkspace(scope))

	let running = $state(false)
	let result = $state<AiReviewResult | undefined>(undefined)
	let error = $state<string | undefined>(undefined)
	let postingId = $state<string | undefined>(undefined)
	let abortController: AbortController | undefined

	// The items can change under a finished or running review (a selection is edited, the
	// comparison refreshes), so the result is tied to the items it actually covered.
	const itemsKey = (ds: { kind: string; path: string }[]) =>
		ds
			.map((d) => `${d.kind}:${d.path}`)
			.sort()
			.join('\n')
	let reviewed = $state<{ key: string; count: number } | undefined>(undefined)
	let stale = $derived(reviewed != undefined && reviewed.key !== itemsKey(items))

	const modelKey = (m: AIProviderModel) => `${m.provider}:${m.model}`
	// Neither follows nor sets the sessions' last pick. Outside a session the pick is remembered for
	// the next review; inside one it stays local to this review.
	let picked = $state<ReasoningProviderModel | undefined>(undefined)
	let aiModels = $derived((info ?? $copilotInfo).aiModels)
	let startModel = $derived(
		defaultModel ?? tryResolveModelFor(info ?? $copilotInfo, $aiReviewModel)
	)
	// A pick the reviewed workspace no longer offers gives way to the model the review started on.
	let model = $derived.by(() => {
		const pick = picked
		return pick && aiModels.some((m) => modelKey(m) === modelKey(pick)) ? pick : startModel
	})

	function pickModel(pick: ReasoningProviderModel) {
		picked = pick
		if (!defaultModel) setAiReviewModelPick(pick)
	}

	async function run() {
		abortController?.abort()
		const controller = new AbortController()
		abortController = controller
		running = true
		error = undefined
		result = undefined
		reviewed = { key: itemsKey(items), count: items.length }
		logFeatureUsage('deployment_request', 'ai_review', { key: source })
		try {
			const review = await reviewChanges(scope, controller, {
				model,
				info
			})
			if (!controller.signal.aborted) result = review
		} catch (e: any) {
			if (!controller.signal.aborted) error = e?.message ?? String(e)
		} finally {
			if (abortController === controller) running = false
		}
	}

	$effect(() => () => abortController?.abort())

	// A review answers for the workspaces it ran in. The same paths in another workspace are
	// other items, so a switch drops the result and any review still running, rather than
	// leaving it to read as current there.
	$effect(() => {
		void workspaceId
		void instructionsWorkspaceId
		return () => {
			abortController?.abort()
			running = false
			result = undefined
			error = undefined
			reviewed = undefined
		}
	})

	function stop() {
		abortController?.abort()
		running = false
	}

	function dismiss(finding: AiReviewFinding) {
		if (result) result.findings = result.findings.filter((f) => f.id !== finding.id)
	}

	async function post(finding: AiReviewFinding): Promise<boolean> {
		if (!onPost) return false
		postingId = finding.id
		try {
			await onPost(finding)
			logFeatureUsage('deployment_request', 'ai_finding_posted', { key: finding.severity })
			dismiss(finding)
			return true
		} catch (e: any) {
			sendUserToast(`Failed to post comment: ${e?.body || e?.message}`, true)
			return false
		} finally {
			postingId = undefined
		}
	}

	let postingAll = $state(false)

	// One at a time, in the listed order, stopping at the first failure: posted findings leave
	// the list, so a retry posts only what is left.
	async function postAll() {
		postingAll = true
		try {
			for (const f of [...(result?.findings ?? [])]) {
				if (!(await post(f))) break
			}
		} finally {
			postingAll = false
		}
	}

	const severityColor = { high: 'red', medium: 'yellow', low: 'gray' } as const

	const SESSION_TARGET_KINDS: string[] = ['script', 'flow', 'raw_app']

	// The session is pinned to the reviewed workspace: the fixes belong there, and a session left
	// to pick its own would start in whatever workspace the user last used.
	function fixSource(findings: AiReviewFinding[]): OpenInSessionSource {
		const lines = findings.map(
			(f) => `- [${f.severity}] ${f.kind && f.path ? `${f.kind} ${f.path}: ` : ''}${f.comment}`
		)
		const one = findings.length === 1 ? findings[0] : undefined
		const common = {
			workspaceId,
			seedPrompt: `${
				scope.kind === 'deployment'
					? `An AI review of this workspace's changes, before deploying them to ${scope.parentWorkspaceId}`
					: "An AI review of this workspace's drafts, before deploying them"
			}, found ${one ? 'this issue' : 'these issues'}. Fix ${one ? 'it' : 'them'} here:\n\n${lines.join('\n')}`,
			// Left in the composer, not sent: the findings are model text about someone else's
			// changes, and sending them makes them the reviewer's own instructions.
			autoSend: false,
			beforeOpen: () =>
				logFeatureUsage('deployment_request', 'ai_fix_in_session', {
					key: one ? 'finding' : 'all'
				})
		}
		if (one && SESSION_TARGET_KINDS.includes(one.kind)) {
			return { ...common, target: { kind: one.kind as SessionTarget['kind'], path: one.path } }
		}
		return {
			...common,
			page: () =>
				buildCompareUrl({
					workspace_id: workspaceId,
					mode: scope.kind === 'deployment' ? 'fork' : 'draft'
				})
		}
	}
</script>

<div class="flex flex-col gap-2">
	<div class="flex items-center gap-2">
		{#if running}
			<Button variant="default" unifiedSize="sm" startIcon={{ icon: X }} onclick={stop}>
				Stop review
			</Button>
			<span class="flex items-center gap-1 text-xs text-secondary">
				<Loader2 size={12} class="animate-spin" />
				Reviewing {reviewed?.count} changed item{reviewed?.count === 1 ? '' : 's'}…
			</span>
		{:else}
			<Button
				variant="default"
				unifiedSize="sm"
				startIcon={{ icon: Sparkles }}
				disabled={items.length === 0}
				onclick={run}
			>
				{result ? 'Review again with AI' : 'Review with AI'}
			</Button>
			{#if model}
				<ProviderModelSelector
					{model}
					onPick={pickModel}
					models={aiModels}
					customAi={(info ?? $copilotInfo).customAiReasoningLevels}
				/>
			{/if}
			{#if items.length === 0}
				<span class="text-xs text-secondary">
					{source === 'selection' || source === 'drafts'
						? 'Select items to review.'
						: 'No changes to review.'}
				</span>
			{/if}
		{/if}
	</div>

	{#if error}
		<Alert type="error" title="AI review failed" size="xs">{error}</Alert>
	{/if}

	{#if result}
		<div class="flex flex-col gap-2 border rounded-md p-2 bg-surface-secondary">
			{#if stale}
				<Alert type="warning" title="Out of date" size="xs">
					The items have changed since this review. Review again to cover the current ones.
				</Alert>
			{/if}
			{#if result.summary}
				<div class="text-xs text-secondary">{result.summary}</div>
			{/if}
			<div class="text-2xs text-secondary">
				{#if result.instructions.length > 0}
					Applied {result.instructions.length} review instruction{result.instructions.length === 1
						? ''
						: 's'} from {instructionsWorkspaceId}: {result.instructions.join(', ')}.
				{:else}
					No review instructions from {instructionsWorkspaceId} applied.
				{/if}
				Only the ai_review_instruction resources you can read in {instructionsWorkspaceId} are used.
			</div>
			{#if result.instructionsUnavailable}
				<Alert type="warning" title="Review instructions unavailable" size="xs">
					Could not list the review instructions of {instructionsWorkspaceId}, so none were applied.
				</Alert>
			{/if}
			{#if result.skippedInstructions.length > 0}
				<Alert type="warning" title="Review instructions skipped" size="xs">
					Could not load: {result.skippedInstructions.join(', ')}
				</Alert>
			{/if}
			{#if result.unreadable.length > 0}
				<Alert type="warning" title="Not reviewed" size="xs">
					Could not load the contents of: {result.unreadable.join(', ')}
				</Alert>
			{/if}
			{#if result.omitted.length > 0}
				<div class="text-2xs text-secondary">
					Reviewed by name only, too large to include: {result.omitted.join(', ')}
				</div>
			{/if}
			{#if result.findings.length > 1}
				<div class="flex gap-2 self-start">
					<OpenInSessionButton
						source={fixSource(result.findings)}
						btnClasses={AIBtnClasses('default')}
						label="Fix all in AI session"
						tooltip="Open an AI session in {workspaceId} and fix every issue listed"
						btnProps={{ iconOnly: false, unifiedSize: 'xs', startIcon: { icon: WandSparkles } }}
					/>
					{#if onPost}
						<Button
							variant="default"
							unifiedSize="xs"
							startIcon={{ icon: MessageSquarePlus }}
							disabled={postingId != undefined || postingAll}
							loading={postingAll}
							onclick={postAll}
						>
							Post all as comments
						</Button>
					{/if}
				</div>
			{/if}
			{#if result.findings.length === 0}
				<div class="text-xs text-secondary">No issues left to review.</div>
			{:else if source === 'request_form'}
				<div class="text-2xs text-secondary">
					Fix these in your fork before sending, or send as is. Reviewers can run their own review.
				</div>
			{/if}
			{#each result.findings as f (f.id)}
				<div class="border rounded-md p-2 flex flex-col gap-1 bg-surface">
					<div class="flex items-center gap-2 flex-wrap text-xs">
						<Badge color={severityColor[f.severity]} size="xs">{f.severity}</Badge>
						{#if f.kind && f.path}
							<Badge color="blue" size="xs">{f.kind}:{f.path}</Badge>
						{/if}
					</div>
					<div class="text-xs text-primary whitespace-pre-wrap">{f.comment}</div>
					<div class="flex gap-2 self-end">
						<OpenInSessionButton
							source={fixSource([f])}
							btnClasses={AIBtnClasses('default')}
							label="Fix in AI session"
							tooltip="Open an AI session in {workspaceId} and fix this issue"
							btnProps={{ iconOnly: false, unifiedSize: 'xs', startIcon: { icon: WandSparkles } }}
						/>
						{#if onPost}
							<Button
								variant="default"
								unifiedSize="xs"
								startIcon={{ icon: MessageSquarePlus }}
								disabled={postingId != undefined || postingAll}
								loading={postingId === f.id}
								onclick={() => post(f)}
							>
								Post as comment
							</Button>
						{/if}
						<Button variant="subtle" unifiedSize="xs" onclick={() => dismiss(f)}>Dismiss</Button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>
