import { STRUCTURED_OUTPUT_CALL } from '$lib/components/aiAgentResult'
import { untrack } from 'svelte'
import type {
	AttachmentUpload,
	Chat,
	ChatMessage,
	ChatState,
	SendMessageOptions
} from 'windmill-chat'
import {
	emptyDraft,
	isBusy,
	turnFailed,
	type ConversationTurns,
	type Draft,
	type DraftSender
} from './conversationTurns'
import type {
	ChatSendRequestOptions,
	ChatViewHost
} from '$lib/components/copilot/chat/chatViewHost'
import type {
	DisplayMessage,
	ToolDisplayMessage,
	WebSearchResult
} from '$lib/components/copilot/chat/shared'
import type { AIAutonomyMode } from '$lib/components/copilot/chat/AIChatManager.svelte'
import type { GroupingTools } from '$lib/components/copilot/chat/toolGroups'
import { AIWorkMode } from '$lib/components/copilot/chat/workMode'
import { isPlanCardTool } from '$lib/components/copilot/chat/planMode'
import { AttachedFilesStore } from '$lib/components/copilot/chat/files/attachedFiles.svelte'
import { SessionArtifactsStore } from '$lib/components/copilot/chat/artifacts/artifactsState.svelte'
import type { AttachedBlob } from '$lib/components/copilot/chat/blobUtils'
import type { AttachedImage } from '$lib/components/copilot/chat/imageUtils'
import type { AttachedTextFile } from '$lib/components/copilot/chat/textFileUtils'
import {
	prefersInstantReveal,
	TypewriterReveal,
	type TypewriterRevealOptions
} from '$lib/components/copilot/chat/typewriterReveal'
import { JobService } from '$lib/gen'
import { sendUserToast } from '$lib/toast'
import { attachmentLanes } from './messageAttachments'
import type { AttachmentsTarget } from './agentAttachmentInput'
import {
	answerAgentRequest,
	type AgentRequest,
	type PendingAgentRequest
} from '$lib/components/agentRequest'

export type FlowChatViewHostOptions = {
	/** The flow inputs sent next to `user_message` with every turn. */
	additionalInputs?: () => Record<string, any> | undefined
	/** The flow input the composer's attachments feed. Undefined where the flow has none:
	 * the chat then takes no attachments at all. */
	attachmentsTarget?: () => AttachmentsTarget | undefined
	/** Why attaching is off despite the flow taking attachments — no object storage, say.
	 * Undefined while the workspace has not answered: an explanation must not be a guess. */
	attachmentsUnavailable?: () => string | undefined
	/** The workspace the transcript's paths resolve against, and a retry reads its run from. */
	workspace?: () => string | undefined
	/** Whether sending is refused right now (a deployment in progress, say). The composer
	 * is disabled on the same condition; this covers the sends the composer does not
	 * make itself: a queued message going out, a retry. */
	sendDisabled?: () => boolean
	/** Flow inputs edited by a control beside the composer, such as the model button. A retry
	 * takes their current value rather than the failed turn's. */
	inputsShownInComposer?: () => string[]
	/** The approval or question the running turn's agent step waits on. */
	agentRequest?: () => PendingAgentRequest | undefined
	/** Injectables for tests: the clock and scheduler behind the typewriter pacing. */
	revealOptions?: Pick<TypewriterRevealOptions, 'instant' | 'now' | 'schedule' | 'cancel'>
}

/** The chat's own signal for a send stopped before it ran; nothing to tell the reader. */
function isAbort(e: unknown): boolean {
	return e instanceof Error && e.name === 'AbortError'
}

/** What the composer attaches to a message, kept in the order it was attached. */
export type ComposerAttachment =
	| { image: AttachedImage }
	| { blob: AttachedBlob }
	| { file: AttachedTextFile }

export function composerDraft(
	text: string,
	images: AttachedImage[] = [],
	blobs: AttachedBlob[] = [],
	files: AttachedTextFile[] = []
): Draft<ComposerAttachment> {
	return {
		text,
		attachments: [
			...images.map((image) => ({ image })),
			...blobs.map((blob) => ({ blob })),
			...files.map((file) => ({ file }))
		]
	}
}

/** This chat forwards files verbatim (`attachmentsAsBlobs`), so the text-file lane stays
 * empty — it is carried anyway, so a chat that decodes them loses nothing. */
function splitAttachments(attachments: readonly ComposerAttachment[]): {
	images: AttachedImage[]
	blobs: AttachedBlob[]
	files: AttachedTextFile[]
} {
	const images: AttachedImage[] = []
	const blobs: AttachedBlob[] = []
	const files: AttachedTextFile[] = []
	for (const attachment of attachments) {
		if ('image' in attachment) images.push(attachment.image)
		else if ('blob' in attachment) blobs.push(attachment.blob)
		else files.push(attachment.file)
	}
	return { images, blobs, files }
}

/** A tool's arguments or result as the card shows them: parsed where the string is JSON. */
function parseToolPayload(raw: string | undefined): unknown {
	if (raw === undefined || raw === '') return undefined
	try {
		return JSON.parse(raw)
	} catch {
		return raw
	}
}

/**
 * The step name says which AI agent step wrote a message, so it only tells the reader
 * anything once the conversation holds more than one. Counted over the transcript rather
 * than over the flow's steps: a conversation outlives edits to the flow, so it can carry
 * labels from a shape the flow no longer has.
 */
export function showsStepNames(messages: readonly ChatMessage[]): boolean {
	return new Set(messages.map((m) => m.stepName).filter(Boolean)).size > 1
}

/** How much of a streaming message is on screen, per lane, in characters. */
export type Revealed = { content: number; reasoning: number }

/** What a display row can only learn beyond the message itself. Every lookup is optional. */
export type DisplayLookups = {
	/** The workspace an attachment's download link points into. */
	workspace?: string
	/** How much of a pending assistant row the pacing has put on screen. */
	revealed?: (message: ChatMessage) => Revealed | undefined
	/** The approval or question the running turn's agent waits on. */
	request?: AgentRequest
	/** The running turn's agent answered and waits on tools running in the background: the calls
	 *  it shows as running are those. */
	backgroundWait?: boolean
}

/** The row the worker writes when a call goes to the background. Its result is a later row of
 *  the same job, which this call's card shows in its place. */
const BACKGROUND_START =
	/^(?:Started .+ in the background|Moved .+ to the background( after (\d+)s)?)$/

/** How long a call ran before it moved to the background, for its card. */
function movedAfter(content: string): string {
	const secs = BACKGROUND_START.exec(content)?.[2]
	return secs ? ` (took over ${secs}s)` : ''
}

const QUESTION_CALL = /^ask_question(_\d+)?$/

/** The calls a request holds, as the cards the copilot shows for a confirmation or a question.
 * `row` is the streamed card of that call, if any: an agent that does not stream sends none. */
function requestCard(
	request: AgentRequest,
	toolName: string,
	row: ToolDisplayMessage
): ToolDisplayMessage {
	if (request.type === 'question') {
		return {
			...row,
			content: 'Waiting for your answer',
			isLoading: true,
			userQuestion: {
				question: request.question,
				choices: request.choices ?? [],
				multiSelect: request.multi_select
			}
		}
	}
	const call = request.calls.find((c) => c.function_name === toolName)
	const others = request.calls.length - 1
	return {
		...row,
		content:
			`Waiting for approval to run ${toolName}` +
			(others > 0 ? `, answered together with ${others} other call${others > 1 ? 's' : ''}` : ''),
		parameters: row.parameters ?? call?.arguments,
		showDetails: true,
		isLoading: true,
		needsConfirmation: true,
		confirmAction: 'run'
	}
}

function requestKey({ agentJobId, action }: PendingAgentRequest): string {
	return `${agentJobId}:${action.call_id}`
}

function holds(request: AgentRequest, toolName: string | undefined): toolName is string {
	return (
		!!toolName &&
		(request.type === 'question'
			? QUESTION_CALL.test(toolName)
			: request.calls.some((c) => c.function_name === toolName))
	)
}

/**
 * What a failed tool call returned, as the card's error: the card shows the error in place of
 * the result. A job failure is stored as `{ message, name, stack }`; an MCP failure as plain text.
 */
function toolErrorText(result: unknown): string | undefined {
	if (typeof result === 'string') return result || undefined
	if (result && typeof result === 'object') {
		const message = (result as { message?: unknown }).message
		return typeof message === 'string' ? message : JSON.stringify(result, null, 2)
	}
	return undefined
}

/**
 * The provider-side search's row as the web search result shape, or undefined for any other
 * row. The worker words it like a tool named `websearch`, which an agent tool may also be
 * called; what tells them apart is that every agent tool's row stores its arguments, and the
 * search stores none, only the citations it produced.
 */
function builtInWebSearch(message: ChatMessage): WebSearchResult | undefined {
	const tool = message.tool
	if (tool?.name !== 'websearch' || tool.arguments !== undefined || message.pending) {
		return undefined
	}
	const citations = parseToolPayload(tool.result)
	if (citations === undefined) return { sources: [] }
	if (
		!Array.isArray(citations) ||
		!citations.every((c) => c && typeof c === 'object' && typeof c.url === 'string')
	) {
		return undefined
	}
	return {
		sources: citations.map((c: { url: string; title?: unknown }) => ({
			url: c.url,
			title: typeof c.title === 'string' ? c.title : undefined
		}))
	}
}

/**
 * `busy`: the latest turn is still running, so a failed tool call is not yet its outcome.
 * `stopped`: ids of the user messages of the turns the reader stopped, as message id or row id.
 * A stopped turn never offers Retry, though Stop leaves its failed tool row or the cancelled
 * flow's failure as its last message.
 */
export function toDisplayMessages(
	messages: readonly ChatMessage[],
	busy = false,
	stopped: ReadonlySet<string> = new Set(),
	lookups: DisplayLookups = {}
): DisplayMessage[] {
	let userIndex = 0
	const stepNames = showsStepNames(messages)
	let latestUser = -1
	for (let i = messages.length - 1; i >= 0 && latestUser < 0; i--) {
		if (messages[i].role === 'user') latestUser = i
	}
	const request = lookups.request
	let requestShown = false
	// A background call's result row, by the index of the row that started it.
	const backgroundResults = new Map<number, number>()
	const backgroundStarts = new Map<string, number>()
	messages.forEach((message, i) => {
		if (message.role !== 'tool' || !message.jobId) return
		const start = backgroundStarts.get(message.jobId)
		if (start !== undefined) backgroundResults.set(start, i)
		else if (BACKGROUND_START.test(message.content)) backgroundStarts.set(message.jobId, i)
	})
	const shownElsewhere = new Set(backgroundResults.values())
	const shown = messages.flatMap((row, i): DisplayMessage[] => {
		// Where results came back, a bubble says why the agent goes on, as the session chat's
		// auto-resume does; the results themselves are on their calls' cards.
		if (shownElsewhere.has(i)) {
			if (shownElsewhere.has(i - 1)) return []
			let count = 1
			while (shownElsewhere.has(i + count)) count++
			return [
				{
					role: 'user',
					index: -1,
					synthetic: true,
					content:
						count === 1
							? 'A background job just finished.'
							: `${count} background jobs just finished.`
				}
			]
		}
		const resultRow = backgroundResults.get(i)
		const started =
			row.role === 'tool' && resultRow === undefined && BACKGROUND_START.test(row.content)
		// Its result streamed in ahead of the row that stores it: shown as that row will be.
		const streamedBack = started && !!row.tool && row.tool.status !== 'running'
		// The result in the call's place, with the thinking that led to the call, stored on the
		// row that started it.
		const message =
			resultRow !== undefined
				? { ...messages[resultRow], id: row.id, reasoning: row.reasoning }
				: streamedBack
					? {
							...row,
							content:
								row.success === false
									? `Error executing ${row.tool!.name}`
									: `Used ${row.tool!.name} tool`
						}
					: row
		// Started in the background, its result not in yet. Once the turn that started it is no
		// longer running, it never will be: its agent was stopped and its job with it. A later turn
		// running does not bring it back.
		const backgroundStart = started && !streamedBack
		const ownTurnRunning = busy && (i > latestUser || !!row.pending)
		const backgroundUnfinished = backgroundStart && !ownTurnRunning
		const inBackground =
			(backgroundStart && ownTurnRunning) ||
			(message.role === 'tool' &&
				!!lookups.backgroundWait &&
				!!message.pending &&
				message.tool?.status === 'running')
		switch (message.role) {
			case 'user': {
				const index = userIndex++
				const settled =
					!(busy && i === latestUser) &&
					!stopped.has(message.id) &&
					!(message.serverId && stopped.has(message.serverId))
				const { images, contextElements } = attachmentLanes(lookups.workspace, message.attachments)
				return [
					{
						role: 'user',
						index,
						content: message.content,
						// Drives the shared Retry button.
						error: (settled && turnFailed(messages, i)) || undefined,
						images: images.length > 0 ? images : undefined,
						contextElements: contextElements.length > 0 ? contextElements : undefined
					}
				]
			}
			case 'tool': {
				const search = builtInWebSearch(message)
				if (search) {
					const found = search.sources.length > 0
					// `autoCollapseDetails: false` opens it on its sources, as the session chat
					// shows a search. A tool that returns the same shape stays collapsed like
					// every other tool row, however many times the agent called it.
					return [
						{
							role: 'tool',
							tool_call_id: message.id,
							content: 'Searched the web',
							toolName: 'web_search',
							webSearchSources: found ? search.sources : undefined,
							showDetails: found,
							autoCollapseDetails: false,
							jobId: message.jobId
						}
					]
				}
				// The model's call and what the tool sent back, as the stream carried them or the
				// worker stored them on the row. A row stored without them shows its name and job.
				const toolName = message.tool?.name
				const parameters = parseToolPayload(message.tool?.arguments)
				// A call started in the background stores, as its result, what the model was told
				// about it; its card shows the real result once it comes back.
				const result = backgroundStart ? undefined : parseToolPayload(message.tool?.result)
				const failed = message.success === false
				// A call the turn finished without, stopped or lost before its row was written. The
				// call a structured answer streams as never gets a result of its own, the answer
				// being the turn's text, so it is not one.
				const unfinished =
					message.tool &&
					!message.pending &&
					(!message.content || backgroundUnfinished) &&
					!STRUCTURED_OUTPUT_CALL.test(message.tool.name)
						? `${message.tool.name} did not finish`
						: undefined
				let call: ToolDisplayMessage = {
					role: 'tool',
					tool_call_id: message.id,
					// The card's header is the row's text, which the server only words once the
					// tool has returned; until then the row says what is running.
					content: inBackground
						? `Running ${toolName ?? 'tool'} in the background${movedAfter(message.content)}`
						: (backgroundUnfinished && unfinished) ||
							message.content ||
							unfinished ||
							(toolName ? `Running ${toolName}` : ''),
					// Withheld for the copilot's two plan-mode names: `toolName` is what makes
					// ToolExecutionDisplay render a plan card, and an agent tool that happened to
					// share one would silently become one.
					toolName: isPlanCardTool(toolName) ? undefined : toolName,
					parameters,
					result,
					showDetails: parameters !== undefined || result !== undefined,
					error: failed ? (toolErrorText(result) ?? message.content) : unfinished,
					isLoading: inBackground || (message.pending && message.tool?.status === 'running'),
					jobId: message.jobId
				}
				if (request && i > latestUser && call.isLoading && holds(request, toolName)) {
					call = requestCard(request, toolName, call)
					requestShown = true
				}
				// The tool card has no thinking section: the thinking that led to the call reads
				// as a card of its own, just before it.
				return message.reasoning
					? [
							{
								role: 'assistant',
								content: '',
								reasoning: message.reasoning,
								stepName: stepNames ? message.stepName : undefined,
								jobId: message.jobId,
								createdAt: message.createdAt
							},
							call
						]
					: [call]
			}
			default: {
				// The pacing's prefix while the message streams; the whole text once it has
				// settled, or the turn was stopped.
				const revealed = message.pending ? lookups.revealed?.(message) : undefined
				return [
					{
						role: 'assistant',
						content: revealed ? message.content.slice(0, revealed.content) : message.content,
						// Only the message a turn is still writing: a finalized reasoning-only
						// message must not look in progress.
						streaming: message.pending || undefined,
						reasoning: revealed
							? message.reasoning?.slice(0, revealed.reasoning)
							: message.reasoning,
						stepName: stepNames ? message.stepName : undefined,
						jobId: message.jobId,
						createdAt: message.createdAt
					}
				]
			}
		}
	})
	if (!request || requestShown) return shown
	// No streamed card to put it on: the agent does not stream, or the page was opened after
	// the call was made.
	const calls =
		request.type === 'question'
			? [{ function_name: 'ask_question', arguments: undefined }]
			: request.calls
	return [
		...shown,
		...calls.map((call, n) =>
			requestCard(request, call.function_name, {
				role: 'tool',
				tool_call_id: `${request.call_id}:${n}`,
				content: '',
				toolName: call.function_name,
				parameters: call.arguments
			})
		)
	]
}

/** The two paced lanes of one streaming message, and how much of each has been fed in. */
type RevealLanes = {
	content: TypewriterReveal
	reasoning: TypewriterReveal
	fed: Revealed
}

/**
 * Renders a flow run's conversation, as the `windmill-chat` SDK keeps it, through the
 * copilot's chat components. The turn is a flow job rather than an LLM call this host
 * makes, so what it can offer is what the SDK's `Chat` can: a message in, an answer
 * streamed back, Stop. Every copilot-only field is answered with "no" (see ChatViewHost).
 *
 * One host per conversation, living as long as its chat. Its sends go through the
 * conversation's turns, which hold what waits for the running turn; the host builds each
 * send and puts what a turn hands back into the composer showing it.
 */
export class FlowChatViewHost implements ChatViewHost, DraftSender<ComposerAttachment> {
	#chat: Chat
	#turns: ConversationTurns<ComposerAttachment>
	#options: FlowChatViewHostOptions
	#state = $state.raw<ChatState>() as ChatState
	#queued = $state.raw<Draft<ComposerAttachment>>(emptyDraft())
	#queuedLanes = $derived(splitAttachments(this.#queued.attachments))
	#unsubscribe: () => void

	constructor(turns: ConversationTurns<ComposerAttachment>, options: FlowChatViewHostOptions = {}) {
		this.#turns = turns
		this.#chat = turns.chat
		this.#options = options
		this.#state = this.#chat.getState()
		const unsubscribeChat = this.#chat.subscribe((state) => this.#onState(state))
		const unsubscribeTurns = turns.subscribe(() => {
			this.#queued = turns.queued
			this.#takeReturned()
		})
		this.#unsubscribe = () => {
			unsubscribeChat()
			unsubscribeTurns()
		}
	}

	/** Set by the panel showing this conversation; a message queued here is sent with what
	 * the last panel to show it read. */
	setOptions(options: FlowChatViewHostOptions) {
		this.#options = options
	}

	#disposed = false
	dispose() {
		this.#disposed = true
		this.#unsubscribe()
		for (const id of Object.keys(this.#reveals)) this.#dropReveal(id)
	}

	/** The latest `ChatState`, for what the interface reads beyond the seam (paging, loading). */
	get state(): ChatState {
		return this.#state
	}

	#onState(state: ChatState) {
		const previous = this.#state
		this.#state = state
		this.#paceReveals(state.messages)
		const landed = state.messages.filter(
			(m) => m.serverId && this.#stoppedTurns.has(m.id) && !this.#stoppedTurns.has(m.serverId)
		)
		if (landed.length > 0) {
			this.#stoppedTurns = new Set([...this.#stoppedTurns, ...landed.map((m) => m.serverId!)])
		}
		if (previous.conversationId !== state.conversationId) {
			// A conversation opens at its end, whatever the reader was doing in the last one.
			this.#automaticScroll = true
			return
		}
		if (!isBusy(previous.status) && isBusy(state.status)) this.#turnsStarted++
	}

	// Smooth streaming. The chat appends each delta to the pending assistant message as it
	// arrives, in the coarse bursts the provider sends; what is shown is a prefix that a
	// typewriter advances per lane, so the bursts read as continuous typing. Plain fields
	// for the pacers, reactive counts for what they have put on screen.
	#reveals: Record<string, RevealLanes> = {}
	#revealed = $state<Record<string, Revealed>>({})

	#paceReveals(messages: readonly ChatMessage[]) {
		const pending = new Set<string>()
		for (let i = 0; i < messages.length; i++) {
			const message = messages[i]
			if (message.role !== 'assistant' || !message.pending) continue
			pending.add(message.id)
			const lanes = (this.#reveals[message.id] ??= this.#newLanes(message.id))
			const content = message.content.slice(lanes.fed.content)
			const reasoning = (message.reasoning ?? '').slice(lanes.fed.reasoning)
			lanes.fed = { content: message.content.length, reasoning: (message.reasoning ?? '').length }
			lanes.content.push(content)
			lanes.reasoning.push(reasoning)
			// A row the turn has moved past — a tool card now follows it — is shown whole:
			// what the pacing still holds belongs above that card, not trickling in under it.
			if (i < messages.length - 1) {
				lanes.content.flush()
				lanes.reasoning.flush()
			}
		}
		for (const id of Object.keys(this.#reveals)) {
			if (!pending.has(id)) this.#dropReveal(id)
		}
	}

	#newLanes(id: string): RevealLanes {
		const options = this.#options.revealOptions ?? {}
		const instant = options.instant ?? prefersInstantReveal()
		const lane = (kind: keyof Revealed) =>
			new TypewriterReveal({
				...options,
				instant,
				onReveal: (chunk) => {
					const current = this.#revealed[id] ?? { content: 0, reasoning: 0 }
					this.#revealed[id] = { ...current, [kind]: current[kind] + chunk.length }
				}
			})
		this.#revealed[id] = { content: 0, reasoning: 0 }
		return {
			content: lane('content'),
			reasoning: lane('reasoning'),
			fed: { content: 0, reasoning: 0 }
		}
	}

	#dropReveal(id: string) {
		this.#reveals[id]?.content.reset()
		this.#reveals[id]?.reasoning.reset()
		delete this.#reveals[id]
		delete this.#revealed[id]
	}

	// Transcript
	displayMessages = $derived.by(() =>
		toDisplayMessages(this.#state.messages, isBusy(this.#state.status), this.#stoppedTurns, {
			workspace: this.#options.workspace?.(),
			revealed: (message) => this.#revealed[message.id],
			request: this.#agentRequest?.action,
			backgroundWait: this.backgroundWait
		})
	)

	/** The request answered here, by agent job and call id: its cards drop their buttons until
	 * the flow's status catches up. */
	#answeredRequest = $state<string | undefined>(undefined)
	get #agentRequest(): PendingAgentRequest | undefined {
		const request = this.#options.agentRequest?.()
		return request && requestKey(request) === this.#answeredRequest ? undefined : request
	}

	#answer(approved: boolean, answer?: string | string[]): boolean {
		const request = this.#agentRequest
		const workspace = this.#options.workspace?.()
		if (!request || !workspace) return false
		this.#answeredRequest = requestKey(request)
		answerAgentRequest(workspace, request, approved, answer).catch((e: any) => {
			this.#answeredRequest = undefined
			sendUserToast(e?.body ?? e?.message ?? 'Failed to answer the request', true)
		})
		return true
	}
	/** The user message of each turn stopped in this view, by message id and, once the chat has
	 * read its row, row id: a reopened conversation or an older page rebuilds messages from rows,
	 * so a turn left before its row was read is not recognised there. Only this session knows;
	 * a reload shows the stopped turn as its rows left it. */
	#stoppedTurns = $state.raw<ReadonlySet<string>>(new Set())
	get messages(): readonly unknown[] {
		return this.#state.messages
	}
	contextTokens = 0
	get operatingWorkspace(): string | undefined {
		return this.#options.workspace?.()
	}
	get loading(): boolean {
		return isBusy(this.#state.status)
	}
	get backgroundWait(): boolean {
		return isBusy(this.#state.status) && !!this.#state.waitingOnBackground
	}
	// No transcript restore to wait for: a flow chat renders from its rows.
	sendPending = false
	runHeldElsewhere = false
	loadingLabel = undefined
	compacting = false
	// The answer streams into the message list itself, so the live lanes stay empty.
	currentReply = ''
	currentReasoning = ''
	currentReasoningActive = false
	reasoningHiddenIndicatorLabel = undefined
	#automaticScroll = $state(true)
	get automaticScroll(): boolean {
		return this.#automaticScroll
	}
	enableAutomaticScroll = () => {
		this.#automaticScroll = true
	}
	disableAutomaticScroll = () => {
		this.#automaticScroll = false
	}

	// Composer
	instructions = ''
	// The user message lands in the transcript before `sendMessage` awaits anything.
	sendInFlight = false
	sendRequest = async (options: ChatSendRequestOptions = {}): Promise<boolean> =>
		this.#turns.send(composerDraft(options.instructions ?? '', options.images, options.blobs))
	/** Puts text in the composer, now or once one shows this conversation. */
	prefill = (text: string) => this.#turns.adopt(composerDraft(text))

	/**
	 * `replayInputs` are a failed turn's own run arguments, read back from its job. They
	 * stand in for the composer's current inputs, so a retry runs the turn that failed
	 * rather than a new one wearing its text.
	 */
	prepareSend(
		draft: Draft<ComposerAttachment>,
		replayInputs?: Record<string, unknown>
	): SendMessageOptions | undefined {
		// Refused, not dropped: the draft waits in the composer for sending to reopen.
		if (this.#options.sendDisabled?.()) return undefined
		let { images, blobs } = splitAttachments(draft.attachments)
		const target = this.#options.attachmentsTarget?.()
		// The inputs modal does not ask for this input, so a required one is enforced here. A
		// replay carries the files its run already has, in `replayInputs`, and attaches none.
		if (!replayInputs && target?.required && images.length === 0 && blobs.length === 0) {
			sendUserToast('This chat needs a file with each message. Attach one to send.', true)
			return undefined
		}
		// A replay sends the arguments its run had, attachment references included.
		const inputs = replayInputs ?? { ...(this.#options.additionalInputs?.() ?? {}) }
		// The attachments are this input's only editor: a value stored for it in the inputs
		// modal would otherwise ride along on every message.
		if (target && !replayInputs) delete inputs[target.name]
		// The composer caps files as they are attached, but a queue merged over several turns
		// arrives here as one send, and the chat refuses more than a single-file input holds.
		const cap = this.maxMessageAttachments
		if (cap !== undefined && images.length + blobs.length > cap) {
			const dropped = images.length + blobs.length - cap
			images = images.slice(0, cap)
			blobs = blobs.slice(0, Math.max(0, cap - images.length))
			sendUserToast(
				cap === 1
					? `This chat sends one attachment per message; ${dropped} file(s) were not sent.`
					: `This chat sends up to ${cap} attachments per message; ${dropped} file(s) were not sent.`,
				true
			)
		}
		const attachments: AttachmentUpload[] = target
			? [...images, ...blobs].map((attachment, index) => ({
					name: attachment.name ?? `attachment-${index + 1}`,
					data: attachment.dataUrl,
					mediaType: attachment.mediaType
				}))
			: []
		this.#automaticScroll = true
		return {
			inputs: replayInputs ?? (this.#options.additionalInputs?.() ? inputs : undefined),
			attachments,
			attachmentsInput: target
		}
	}

	sendFailed(error: unknown, draft: Draft<ComposerAttachment>): void {
		const uploaded = draft.attachments.length > 0 && this.#options.attachmentsTarget?.()
		if (uploaded && !isAbort(error)) {
			sendUserToast(
				`Could not upload the attachments: ${error instanceof Error ? error.message : String(error)}`,
				true
			)
		}
	}

	awaitsAnswer(): boolean {
		return this.#agentRequest !== undefined
	}

	cancel = () => {
		const { messages, status } = this.#state
		const turn = isBusy(status) ? [...messages].reverse().find((m) => m.role === 'user') : undefined
		if (turn) {
			this.#stoppedTurns = new Set(
				[...this.#stoppedTurns, turn.id, turn.serverId].filter((id) => id !== undefined)
			)
		}
		this.#turns.stop()
	}
	// Typed off the interface: a Svelte component's own type resolves differently
	// across import specifiers, and the two would then not be assignable.
	#aiChatInput: Parameters<ChatViewHost['setAiChatInput']>[0] | null = null
	setAiChatInput: ChatViewHost['setAiChatInput'] = (aiChatInput) =>
		// Called from the composer's mount effect, and taking what a turn handed back reads the
		// draft it writes: tracked, that would rerun the effect and hand it back again.
		untrack(() => {
			this.#aiChatInput = aiChatInput
			this.#takeReturned()
		})
	releaseAiChatInput: ChatViewHost['releaseAiChatInput'] = (aiChatInput) => {
		if (this.#aiChatInput === aiChatInput) this.#aiChatInput = null
	}

	/** Whether a composer showing this conversation holds something not sent — text, an
	 * attachment, a file still being read. Its panel stays mounted for as long as one does:
	 * nothing else holds that draft. */
	holdsDraft(): boolean {
		return this.#composersWithDraft.size > 0
	}

	/** Puts what a turn handed back into the composer, when one shows this conversation;
	 * until then the conversation's turns hold it. */
	#takeReturned() {
		if (!this.#aiChatInput || this.#disposed) return
		const { text, attachments } = this.#turns.takeReturned()
		if (!text && attachments.length === 0) return
		const { images, blobs, files } = splitAttachments(attachments)
		this.#aiChatInput.prependText(text, images, files, blobs)
	}

	get queuedMessage(): string {
		return this.#queued.text
	}
	queuedContext = undefined
	get queuedImages(): AttachedImage[] {
		return this.#queuedLanes.images
	}
	get queuedFiles(): AttachedTextFile[] {
		return this.#queuedLanes.files
	}
	get queuedBlobs(): AttachedBlob[] {
		return this.#queuedLanes.blobs
	}
	queueMessage = (
		text: string,
		images: AttachedImage[] = [],
		_context?: unknown,
		files: AttachedTextFile[] = [],
		blobs: AttachedBlob[] = []
	) => {
		const draft = composerDraft(text, images, blobs, files)
		// Offered to the server first, which takes it over a parked turn; one it refuses is queued.
		if (draft.attachments.length > 0) this.#turns.queue(draft)
		else void this.#turns.send(draft)
	}
	/** Put the queued draft back in the composer, attachments included. */
	dequeueMessage = () => {
		this.#turns.dequeue()
	}
	readonly stopSendsQueuedMessage = false
	readonly supportsMidTurnMessages = false
	readonly queuedSendsMidTurn = false
	sendQueuedMidTurn = () => {}
	setComposerStaged = () => {}
	/** Plain, not `$state`: read by the pool deciding what to release, never rendered. */
	readonly #composersWithDraft = new Set<string>()
	setComposerHasDraft = (key: string, hasDraft: boolean) => {
		if (hasDraft) this.#composersWithDraft.add(key)
		else this.#composersWithDraft.delete(key)
	}
	clearComposerStaged = (key: string) => {
		this.#composersWithDraft.delete(key)
	}
	attachmentBytesExcluding = () => 0

	// Per-message actions
	storedImages = () => undefined
	/** A retry reading back the turn it is about to replay. Deliberately not part of
	 * `loading`, which renders Stop: there is no run yet to stop. */
	#readingReplayArgs = false
	/** Turns this chat has started, so a retry can tell whether one ran while it read the
	 * arguments, whether or not it is still running. */
	#turnsStarted = 0
	/**
	 * Run the turn at this position again with the arguments its job ran with, not the
	 * composer's current inputs (`inputsShownInComposer` aside). The position is in
	 * `displayMessages`, which holds more entries than the chat's messages. A purged job falls
	 * back to the current inputs.
	 */
	retryRequest = async (messageIndex: number) => {
		const shown = this.displayMessages[messageIndex]
		if (!shown || shown.role !== 'user' || this.loading || this.#readingReplayArgs) return
		const message = this.#state.messages.filter((m) => m.role === 'user')[shown.index]
		if (!message) return
		const conversationId = this.#state.conversationId
		const turnsStarted = this.#turnsStarted
		const workspace = this.#options.workspace?.()
		let replayInputs: Record<string, any> | undefined
		if (message.jobId && workspace) {
			this.#readingReplayArgs = true
			try {
				const original = (await JobService.getJobArgs({ workspace, id: message.jobId })) as
					| Record<string, any>
					| undefined
				// `user_message` is the message itself, passed as the instructions below.
				const { user_message: _sent, ...rest } = original ?? {}
				const current = this.#options.additionalInputs?.() ?? {}
				for (const name of this.#options.inputsShownInComposer?.() ?? []) {
					if (name in current) rest[name] = current[name]
					else delete rest[name]
				}
				replayInputs = rest
			} catch (error) {
				// Only a job that is gone justifies running with other inputs; after a blip or
				// a 500 that would silently run a different turn.
				if ((error as { status?: number })?.status !== 404) {
					sendUserToast('Could not read what that turn ran with. Try again.', true)
					return
				}
			} finally {
				this.#readingReplayArgs = false
			}
		}
		// The reader may have moved on while the arguments were read: to another conversation,
		// where this turn does not belong, or by sending. Any turn started since counts, settled
		// or not: they wrote the chat's latest message, and running this one now would answer
		// something they have moved past.
		if (this.#disposed || this.#state.conversationId !== conversationId) return
		if (this.#turnsStarted !== turnsStarted) {
			sendUserToast('That chat started another turn. Retry once it finishes.', true)
			return
		}
		void this.#turns.send(composerDraft(message.content), replayInputs)
	}
	restartGeneration = () => {}
	handleUserQuestionAnswer = (_toolId: string, choices: string[]) =>
		this.#answer(
			true,
			this.#agentRequest?.action.type === 'question' && this.#agentRequest.action.multi_select
				? choices
				: choices[0]
		)
	handleToolConfirmation = (_toolId: string, confirmed: boolean) => {
		this.#answer(confirmed)
	}
	handleScopeDecision = () => {}
	hasPendingRunForm = false
	isRunFormPending = () => false

	// Copilot-only surfaces
	mode = undefined
	isSessionChat = false
	supportsModelSettings = false
	supportsMessageEditing = false
	showsLinkCards = false
	// The input's shape alone: whether this chat takes attachments at all is a fact about the
	// flow, not about the workspace. Object storage decides whether it can right now, which is
	// `attachmentsUnavailableReason` — a state on the control rather than a reason to move the
	// input to the modal, where a file picker would be just as unable to upload.
	get supportsMessageAttachments(): boolean {
		return !!this.#options.attachmentsTarget?.()
	}
	get attachmentsUnavailableReason(): string | undefined {
		return this.#options.attachmentsUnavailable?.()
	}
	// An AI agent step refuses a run with no `user_message`.
	requiresMessageText = true
	// Attachments go to object storage for the worker to read, so a linked folder — a live
	// handle on the user's own disk — has no meaning here.
	supportsLinkedFolders = false
	attachmentsAsBlobs = true
	// A single-file flow input takes one attachment per message.
	get maxMessageAttachments(): number | undefined {
		return this.#options.attachmentsTarget?.()?.multiple === false ? 1 : undefined
	}
	// What a provider actually takes. Anthropic's document block accepts base64
	// `application/pdf` and nothing else, so the wider set `is_document_mime`
	// (windmill-ai/src/ai_types.rs) claims — csv, html, plain, docx, xlsx — is rejected with a
	// 400 rather than read. Widen this only alongside a worker that inlines text as text.
	attachmentAccept = 'image/*,application/pdf,.pdf'
	tools = []
	// The agent's tools are the flow author's, named as they chose: a name that matches a
	// copilot lookup, test run or draft write says nothing about what the tool does.
	groupingTools: GroupingTools = { lookups: new Set(), testRuns: new Map(), draftWrites: new Map() }
	// The enum's value, written out so this module never imports the copilot manager at
	// runtime: its unit test would otherwise load the manager and the editor it pulls in.
	autonomyMode = 'default' as AIAutonomyMode.DEFAULT
	setAutonomyMode = () => {}
	workModesAvailable = false
	workMode = AIWorkMode.BUILD
	setWorkMode = () => {}
	autoAcceptEditsActive = false
	autoAcceptEditsAvailable = false
	autoAcceptToolConfirmationsAvailable = false
	planModeAvailable = false
	attachedFiles = new AttachedFilesStore()
	artifacts = new SessionArtifactsStore()
}
