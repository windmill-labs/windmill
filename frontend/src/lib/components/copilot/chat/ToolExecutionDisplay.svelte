<script lang="ts">
	import {
		Loader2,
		ChevronRight,
		XCircle,
		ClipboardList,
		Check,
		CircleMinus,
		FileText,
		PanelRight,
		Lock,
		ExternalLink,
		BookOpen,
		Eye
	} from 'lucide-svelte'
	import { imageContentKey } from './files/imageFiles'
	import { truncateRev } from '$lib/utils'
	import {
		EXIT_PLAN_MODE_TOOL,
		isPlanCardTool,
		planCardState,
		planVersionTarget,
		PLAN_CARD_COPY,
		PLAN_MODE_TEXT_COLOR
	} from './planMode'
	import {
		isWorkModeSwitchTool,
		WORK_MODE_SWITCH_CARD_COPY,
		WORK_MODE_SWITCH_TARGET
	} from './workMode'
	import { workModeOption } from './autonomyModes'
	import { Button } from '$lib/components/common'
	import { markdownProse } from '$lib/components/markdownProse'
	import { getChatViewHost } from './chatViewHost'

	const chatHost = getChatViewHost()
	import {
		isActiveApprovalRequest,
		isActiveSecretRequest,
		isActiveUserQuestion,
		webSearchResultOf,
		type ToolDisplayMessage
	} from './shared'
	import SecretRequestCard from './SecretRequestCard.svelte'
	import ApprovalRequestCard from './ApprovalRequestCard.svelte'

	// Only a loaded image: a reloaded chat holds a reference until its bytes come back.
	function toolImageOpener(url: string): (() => void) | undefined {
		const open = chatHost.openImage
		if (!open || !url.startsWith('data:')) return undefined
		return () => open({ kind: 'message', hash: imageContentKey(url) }, 'Screenshot')
	}
	import ChatCollapsibleCard from './ChatCollapsibleCard.svelte'
	import { twMerge } from 'tailwind-merge'
	import { slide } from 'svelte/transition'
	import Markdown from 'svelte-exmarkdown'
	import { gfmPlugin } from 'svelte-exmarkdown/gfm'
	import CodeDisplay from './script/CodeDisplay.svelte'
	import LinkRenderer from './LinkRenderer.svelte'
	import { setLinkCards } from './linkPreview'
	import MarkdownImage from './MarkdownImage.svelte'
	import ToolContentDisplay from './ToolContentDisplay.svelte'
	import ToolConfirmationFooter from './ToolConfirmationFooter.svelte'
	import ToolMessageActions from './ToolMessageActions.svelte'
	import ToolPreviewCard from './ToolPreviewCard.svelte'
	import AskUserQuestionDisplay from './AskUserQuestionDisplay.svelte'
	import RunScriptCard from './RunScriptCard.svelte'
	import ToolDiffCard from './ToolDiffCard.svelte'
	import DeployCard from './DeployCard.svelte'
	import { hasToolCodeDiff } from './toolCodeDiff'
	import { TOOL_CONFIRM_ACTIONS } from './toolConfirmAction'
	import WebSearchSourcesDisplay from './WebSearchSourcesDisplay.svelte'
	import ExpandableImage from '$lib/components/common/image/ExpandableImage.svelte'
	import McpServerIcon from '$lib/components/mcp/McpServerIcon.svelte'
	import OutOfScopeFooter from './OutOfScopeFooter.svelte'
	import { resolveMcpServerMark } from '$lib/components/mcp/serverMark'

	interface Props {
		message: ToolDisplayMessage
		hidePreviewChip?: boolean
	}

	let { message, hidePreviewChip = false }: Props = $props()

	// Recorded by the call itself, from the connected-server list rather than from the
	// model's arguments — which is what lets a reloaded transcript still resolve it, and
	// what keeps a path the model made up from being read as a workspace resource.
	const mcpServer = $derived(message.mcpServer)

	const isPlanReview = $derived(message.toolName === EXIT_PLAN_MODE_TOOL)
	// A switch between Use and Use & build renders as enter_plan_mode's card, with its own copy
	// and the icon of the mode it leads to.
	const switchTool = $derived(isWorkModeSwitchTool(message.toolName) ? message.toolName : undefined)
	const isPlanCard = $derived(isPlanCardTool(message.toolName) || switchTool !== undefined)
	const planCopy = $derived(
		isPlanCardTool(message.toolName)
			? PLAN_CARD_COPY[message.toolName]
			: switchTool && WORK_MODE_SWITCH_CARD_COPY[switchTool]
	)
	const CardIcon = $derived(
		switchTool ? workModeOption(WORK_MODE_SWITCH_TARGET[switchTool]).icon : ClipboardList
	)
	// exit_plan_mode carries the plan, enter_plan_mode the one-line justification.
	const planBody = $derived(isPlanReview ? message.parameters?.summary : message.parameters?.reason)
	const planBodyText = $derived(typeof planBody === 'string' ? planBody : '')
	// Resolved once so the label and the icon cannot disagree about which state this is.
	// Undefined means this call does not read as a plan card at all; it renders as the
	// ordinary tool call below, where its error is the message.
	const planState = $derived(isPlanCard ? planCardState(message) : undefined)
	const planLabel = $derived((planState && planCopy?.[planState]) ?? '')
	const planDoc = $derived(
		message.planArtifactId
			? chatHost.artifacts.artifacts.find((a) => a.id === message.planArtifactId)
			: undefined
	)
	// The version this card wrote, not the document's current one, since later proposals move it on.
	const planCardVersion = $derived(planVersionTarget(planDoc, message.planVersion))
	// Keyed by call id: a bare flag would leak the expansion onto the next message reusing
	// this instance. The plan opens in the preview, so only enter's reason needs expanding.
	let planToggled = $state<{ id: string | undefined; open: boolean } | undefined>(undefined)
	const planExpanded = $derived(
		planToggled?.id === message.tool_call_id
			? planToggled.open
			: isPlanCard && !isPlanReview && Boolean(message.needsConfirmation)
	)

	setLinkCards(() => chatHost.showsLinkCards && !message.isStreamingArguments)
	// The preview pane's renderers, so a model-written link opens in a new tab either way.
	const planPlugins = [
		gfmPlugin(),
		{ renderer: { pre: CodeDisplay, a: LinkRenderer, img: MarkdownImage } }
	]

	const confirmAction = $derived(TOOL_CONFIRM_ACTIONS[message.confirmAction ?? 'confirm'])
	const askedTargets = $derived(message.askedTargets ?? [])

	// A code check names its target in the header. Open straight to the diagnostics.
	const hasParameters = $derived(
		message.parameters !== undefined &&
			Object.keys(message.parameters).length > 0 &&
			!(message.toolName === 'get_lint_errors' && message.result !== undefined)
	)

	const isSuccessful = $derived(
		!message.isLoading &&
			!message.isQueued &&
			!message.error &&
			!message.needsConfirmation &&
			!message.isStreamingArguments
	)
	const autoCollapseDetails = $derived(message.autoCollapseDetails !== false)

	// Executing right now, as opposed to queued behind another tool or waiting on
	// the user — the only state that gets the shimmer.
	const pendingOutOfScope = $derived(
		message.isLoading && message.outOfScope && !message.outOfScope.decision
			? message.outOfScope
			: undefined
	)
	const isRunning = $derived(
		Boolean(message.isLoading && !message.needsConfirmation && !pendingOutOfScope)
	)

	// An errored tool must be expandable even if it never opted into details,
	// otherwise the error set on its status would be invisible.
	const detailsAvailable = $derived(message.showDetails === true || message.error !== undefined)

	// Queued and running calls stay closed: their label already says what they are doing, and
	// opening them would only show empty logs and result. A call opens while its arguments
	// stream, while it waits on the user, and once it has an error or details to keep in view.
	// The user's toggle lives in state keyed by call id: the `message` prop is replaced on every
	// chat update, so an override written onto a derived would be recomputed away. A pending
	// confirmation wins over it, since the confirm/reject footer renders inside the card.
	let toggled = $state<{ id: string | undefined; open: boolean } | undefined>(undefined)
	const isExpanded = $derived(
		Boolean(message.isLoading && message.needsConfirmation) ||
			!!pendingOutOfScope ||
			(toggled?.id === message.tool_call_id
				? toggled.open
				: Boolean(
						(detailsAvailable &&
							(message.error !== undefined || (isSuccessful && !autoCollapseDetails))) ||
							(message.isStreamingArguments && hasParameters)
					))
	)

	const visibleActions = $derived(
		message.actions && !message.isLoading && !message.error && !message.needsConfirmation
			? message.actions
			: []
	)

	const activeUserQuestion = $derived(
		isActiveUserQuestion(message) ? message.userQuestion : undefined
	)

	// The run card owns this call from the form to whatever settled it, cancelling included:
	// the card is the call, and a run the user stopped is not a different kind of thing.
	// A call that inspected a run rather than starting one gets the same card, bound to
	// the job it named — what happened in a run reads the same either way.
	const isRunCard = $derived(Boolean(message.runForm || message.inspectedRun))
	const isDiffCard = $derived(hasToolCodeDiff(message))
	// Only while it waits on the user: once answered, a deploy reads as any other settled call.
	const isDeployCard = $derived(
		message.toolName === 'deploy_workspace_item' &&
			Boolean(message.isLoading && message.needsConfirmation)
	)

	// The preview chip sits on the header row (to the right of the tool-call text);
	// shown once the tool settled, never while loading/erroring/awaiting confirmation.
	const showPreviewChip = $derived(
		Boolean(
			!hidePreviewChip &&
				message.previewCard &&
				!message.isLoading &&
				!message.error &&
				!message.needsConfirmation
		)
	)
	// Shown inside a group too, unlike the preview chip: each grouped read is of its own file.
	const showS3FileChip = $derived(
		Boolean(message.s3File && chatHost.openS3File && !message.isLoading && !message.error)
	)

	// A provider-side search sets `webSearchSources` and words its own header; any other tool
	// gets the same card by returning the web search result shape.
	const searchResult = $derived(
		message.webSearchSources || message.error ? undefined : webSearchResultOf(message.result)
	)
	const sources = $derived(message.webSearchSources ?? searchResult?.sources)
	const label = $derived(
		searchResult?.query !== undefined
			? `${message.content} · "${searchResult.query}"`
			: message.content
	)
</script>

{#snippet allowInWorkspace()}
	<Button
		variant="subtle"
		unifiedSize="sm"
		title="Don't ask again for this in any chat in this workspace. Remove it under Permissions in the assistant settings."
		on:click={() => {
			if (message.tool_call_id && askedTargets.length > 0) {
				chatHost.allowTargetInWorkspace?.(message.tool_call_id, askedTargets)
			}
		}}
	>
		Always allow in this workspace
	</Button>
{/snippet}

{#if message.secretRequest && (!message.error || message.secretRequest.canceled)}
	{@const { saveSecret, dismissSecret } = chatHost}
	<SecretRequestCard
		request={message.secretRequest}
		interactive={isActiveSecretRequest(message) && saveSecret !== undefined}
		save={saveSecret ? (submission) => saveSecret(message.tool_call_id, submission) : undefined}
		onDismiss={() => dismissSecret?.(message.tool_call_id)}
	/>
{:else if message.approvalRequest && isActiveApprovalRequest(message)}
	{@const { answerApproval } = chatHost}
	<ApprovalRequestCard
		request={message.approvalRequest}
		answer={answerApproval ? (a) => answerApproval(message.tool_call_id, a) : undefined}
	/>
{:else if activeUserQuestion}
	<AskUserQuestionDisplay toolCallId={message.tool_call_id} userQuestion={activeUserQuestion} />
{:else if message.blockedByPlanMode}
	<!-- Not an error card: the call did what plan mode says it should. One flat row
	     naming the refused tool, so "why can't it edit" is answered where it is asked. -->
	<div class="font-mono text-xs flex items-center gap-2 py-0.5 my-0.5 min-w-0">
		<Lock class="w-3.5 h-3.5 text-tertiary shrink-0" />
		<span class="font-medium text-2xs text-tertiary shrink-0">
			{message.content}
		</span>
		{#if message.toolName}
			<span class="text-2xs text-tertiary truncate">{message.toolName}</span>
		{/if}
	</div>
{:else if message.heldForFolderInstructions}
	<!-- The call never ran: the model gets the folder's instructions and calls it again.
	     A diff or run card here would show a write that did not happen. -->
	<div class="font-mono text-xs flex items-center gap-2 py-0.5 my-0.5 min-w-0">
		<BookOpen class="w-3.5 h-3.5 text-tertiary shrink-0" />
		<span class="font-medium text-2xs text-tertiary shrink-0">
			{message.content}
		</span>
		{#if message.toolName}
			<span class="text-2xs text-tertiary truncate">{message.toolName} held until read</span>
		{/if}
	</div>
{:else if isDeployCard}
	<DeployCard {message} />
{:else if isRunCard}
	<RunScriptCard {message} />
{:else if isDiffCard}
	<ToolDiffCard {message} {hidePreviewChip} />
{:else if planState}
	<!-- Same lean shape as a tool call below: a header row that collapses into the
	     transcript, with everything else in one box under it. -->
	<div
		class={twMerge(
			'font-mono text-xs',
			message.isQueued && !message.error ? 'opacity-60 hover:opacity-100 transition-opacity' : ''
		)}
	>
		<div class="flex items-center justify-between gap-2">
			<button
				class="min-w-0 py-0.5 my-0.5 rounded-md hover:bg-surface-hover transition-colors inline-flex items-center text-left"
				onclick={() => (planToggled = { id: message.tool_call_id, open: !planExpanded })}
				disabled={!planBodyText}
				aria-expanded={planExpanded}
			>
				<div class="flex items-center gap-2 min-w-0">
					{#if message.isLoading && !message.needsConfirmation}
						<Loader2 class="w-3.5 h-3.5 animate-spin text-blue-500 shrink-0" />
					{:else if planState === 'settled'}
						<Check
							class={twMerge(
								'w-3.5 h-3.5 shrink-0',
								switchTool ? 'text-secondary' : PLAN_MODE_TEXT_COLOR
							)}
						/>
					{:else if planState === 'declined'}
						<!-- Muted and not red: declining a plan is an outcome, not a failure, and
						     this state also covers a card resolved by leaving plan mode. -->
						<CircleMinus class="w-3.5 h-3.5 text-tertiary shrink-0" />
					{:else}
						<CardIcon class="w-3.5 h-3.5 text-secondary shrink-0" />
					{/if}
					<span class="text-primary font-medium text-2xs">{planLabel}</span>
					{#if planBodyText}
						<ChevronRight
							class={twMerge(
								'w-3 h-3 text-secondary transition-transform duration-150 shrink-0',
								planExpanded ? 'rotate-90' : ''
							)}
						/>
					{/if}
				</div>
			</button>
			{#if planDoc}
				<Button
					variant="default"
					unifiedSize="2xs"
					wrapperClasses="shrink-0"
					title="Open this plan in the side panel: {planDoc.name}"
					startIcon={{ icon: FileText, classes: PLAN_MODE_TEXT_COLOR }}
					endIcon={{ icon: PanelRight }}
					on:click={() => chatHost.openArtifact?.(planDoc.id, planDoc.name, planCardVersion)}
				>
					<span class="font-main">Plan</span>
				</Button>
			{/if}
		</div>

		{#snippet confirmFooter(extraClass: string)}
			<ToolConfirmationFooter
				toolCallId={message.tool_call_id}
				rejectLabel={planCopy?.reject}
				confirmLabel={planCopy?.confirm ?? ''}
				confirmIcon={isPlanReview ? undefined : CardIcon}
				class={extraClass}
			/>
		{/snippet}

		{#if planExpanded && planBodyText}
			<div
				transition:slide={{ duration: 150 }}
				class="border border-border-light rounded-md bg-surface p-3 space-y-3 font-main"
			>
				{#if isPlanReview}
					<div class={markdownProse.sm}>
						<Markdown md={planBodyText} plugins={planPlugins} />
					</div>
				{:else}
					<div class="text-xs text-secondary leading-snug">{planBodyText}</div>
				{/if}
				{#if message.needsConfirmation}
					{@render confirmFooter('')}
				{/if}
			</div>
			<!-- Collapsed: the buttons stand on their own rather than boxing empty space. -->
		{:else if message.needsConfirmation}
			{@render confirmFooter('py-1')}
		{/if}
	</div>
{:else}
	<!-- Discrete preview chip for an item a tool created/updated, pinned to the
	     right of the header row. Rendered inline (not gated on expand) so it stays
	     visible after the tool collapses. -->
	{#snippet previewChip()}
		{#if message.previewCard}
			<ToolPreviewCard card={message.previewCard} />
		{/if}
	{/snippet}

	{#snippet s3FileChip()}
		{#if message.s3File}
			{@const file = message.s3File}
			<Button
				variant="default"
				unifiedSize="2xs"
				title="Open {file.s3} in the side panel"
				onClick={() => chatHost.openS3File?.(file)}
				endIcon={{ icon: Eye }}
				wrapperClasses="shrink-0"
			>
				{file.s3.split('/').pop()}
			</Button>
		{/if}
	{/snippet}

	{#snippet jobLink()}
		<a
			href="/run/{message.jobId}?workspace={chatHost.operatingWorkspace}"
			target="_blank"
			rel="noopener noreferrer"
			class="shrink-0 inline-flex items-center gap-1 font-main text-2xs text-tertiary hover:text-primary hover:underline"
			title="Open this run"
		>
			<span>job <span class="font-mono">{truncateRev(message.jobId ?? '', 8)}</span></span>
			<ExternalLink size={11} class="shrink-0" />
		</a>
	{/snippet}

	<!-- Which system a call reaches is the first thing to know about it, so an MCP call
	     is marked before its label. Awaited rather than drawn immediately: the MCP logo
	     appearing first and being replaced would flicker on every row. -->
	{#snippet serverMark()}
		{#if mcpServer?.workspace && mcpServer.path}
			{#await resolveMcpServerMark(mcpServer.workspace, mcpServer.path) then mark}
				<McpServerIcon icon={mark.icon} size={14} />
			{/await}
		{/if}
	{/snippet}

	<!-- The shimmer is the only running indicator, so the states have to read off
	     weight alone: queued calls (waiting their turn behind the executing tool)
	     are faded, the running one sweeps, a settled one is plain. -->
	<ChatCollapsibleCard
		{label}
		expanded={isExpanded}
		onToggle={() => (toggled = { id: message.tool_call_id, open: !isExpanded })}
		toggleable={detailsAvailable || message.isStreamingArguments === true}
		shimmer={isRunning}
		settleLabel
		class={message.isQueued && !message.error
			? 'opacity-60 hover:opacity-100 transition-opacity'
			: ''}
		headerClass={message.needsConfirmation || pendingOutOfScope ? 'opacity-80' : ''}
		labelClass="truncate"
		contentClass="space-y-3"
		headerRight={showPreviewChip
			? previewChip
			: showS3FileChip
				? s3FileChip
				: message.jobId
					? jobLink
					: undefined}
		headerLeft={mcpServer?.workspace ? serverMark : undefined}
	>
		<!-- Image a tool produced (e.g. take_screenshot) — shown inline, not gated on expand. -->
		{#snippet belowHeader()}
			{#if message.imageUrl}
				<div class="my-1">
					<ExpandableImage
						src={message.imageUrl}
						alt="Image returned by the tool"
						class="max-h-48 max-w-full rounded border border-border-light"
						onOpen={toolImageOpener(message.imageUrl)}
					/>
				</div>
			{/if}
		{/snippet}

		<!-- Parameters Section - show if we have parameters, or if confirmation is needed (even with empty params) -->
		{#if hasParameters || message.needsConfirmation || pendingOutOfScope}
			<div class={message.needsConfirmation || pendingOutOfScope ? 'opacity-80' : ''}>
				<ToolContentDisplay
					title="Parameters"
					content={message.parameters}
					streaming={message.isStreamingArguments}
					toolName={message.toolName}
					showFade={message.showFade}
				/>
			</div>
		{/if}

		<!-- Confirmation Footer -->
		{#if message.needsConfirmation}
			<ToolConfirmationFooter
				toolCallId={message.tool_call_id}
				rejectIcon={XCircle}
				rejectDestructive
				confirmLabel={confirmAction.label}
				confirmIcon={confirmAction.icon}
				confirmDestructive={confirmAction.destructive}
				leading={askedTargets.length > 0 && chatHost.allowTargetInWorkspace
					? allowInWorkspace
					: undefined}
			/>
		{:else if pendingOutOfScope}
			<OutOfScopeFooter
				toolCallId={message.tool_call_id}
				path={pendingOutOfScope.path}
				root={pendingOutOfScope.root}
				scope={pendingOutOfScope.scope}
				verb={pendingOutOfScope.verb}
			/>

			<!-- Logs and Result - hide while streaming -->
		{:else if !message.isStreamingArguments}
			<ToolContentDisplay
				title="Logs"
				content={message.logs}
				loading={message.isLoading}
				showWhileLoading={false}
				showFade={message.showFade}
			/>

			{#if visibleActions.length > 0}
				<ToolMessageActions actions={visibleActions} />
			{:else if sources?.length && !message.error}
				<WebSearchSourcesDisplay {sources} favicons={message.webSearchSources !== undefined} />
			{:else}
				<ToolContentDisplay
					title="Result"
					content={message.result}
					error={message.error}
					loading={message.isLoading}
					showFade={message.showFade}
				/>
			{/if}
		{/if}
	</ChatCollapsibleCard>
{/if}

<!-- An exception the user made stays on the record: the card itself is gone once answered. -->
{#if message.outOfScope?.decision}
	<p class="font-main text-2xs text-tertiary pl-1 pb-1">
		{message.outOfScope.decision === 'once'
			? `You allowed this ${message.outOfScope.verb} outside ${message.outOfScope.scope}.`
			: `You allowed writes in ${message.outOfScope.root} for this session.`}
	</p>
{/if}
