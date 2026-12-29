import { getContext, setContext } from 'svelte'
import type { AIAutonomyMode } from './AIChatManager.svelte'
import type { AIWorkMode } from './workMode'
import type { ReasoningProviderModel } from '../reasoningRegistry'
import type { CopilotInfo } from '$lib/aiStore'
import { getAiChatManager } from './aiChatManagerContext'
import type { ApprovalAnswer, DisplayMessage, SecretSubmission, Tool } from './shared'
import type { ContextElement } from './context'
import type { AttachedBlob } from './blobUtils'
import type { AttachedImage } from './imageUtils'
import type { AttachedTextFile } from './textFileUtils'
import type { PasteAttachment } from './pasteTokens'
import type { ScopeDecision } from './workingScope'
import type { GroupingTools } from './toolGroups'
import type { AttachedFilesStore } from './files/attachedFiles.svelte'
import type { SessionArtifactsStore } from './artifacts/artifactsState.svelte'
import type {
	ArtifactVersionTarget,
	ImageSource,
	S3FileRef
} from '$lib/components/sessions/previewRouter'
import type AIChatInput from './AIChatInput.svelte'

export type ChatSendRequestOptions = {
	instructions?: string
	pastes?: PasteAttachment[]
	images?: AttachedImage[]
	files?: AttachedTextFile[]
	blobs?: AttachedBlob[]
	/** Selected-context snapshot for this turn, in place of the live selection. Set
	 * whenever a send settles its context ahead of the turn, and the sender's to take out
	 * of the live selection, which the send leaves alone. A host with no context
	 * of its own ignores it. */
	contextOverride?: ContextElement[]
}

/**
 * What the chat view components (AIChatDisplay and everything it renders) need
 * from whatever is driving the conversation. AIChatManager implements it for the
 * copilot's own LLM loop; FlowChatViewHost implements it over a flow run's
 * conversation so both chats render through the same components.
 *
 * Each affordance is gated by the field that answers for it — attachments by
 * `supportsMessageAttachments`, the model button by `supportsModelSettings`, and so on —
 * so a host turns on exactly what it can serve, and a new one is a matter of answering
 * these fields rather than of being a copilot. `isCopilot` is the exception, still read
 * directly for chrome that only the copilot has.
 */
export interface ChatViewHost {
	// Transcript
	displayMessages: DisplayMessage[]
	/** API-level messages. Only the count is read (context usage visibility). */
	messages: readonly unknown[]
	contextTokens: number
	/** The workspace a message's paths and jobs resolve against, which a fork session
	 * pins away from the navigated one. */
	readonly operatingWorkspace: string | undefined
	loading: boolean
	/** The turn has answered and waits on work running in the background: still `loading`, so
	 * Stop stays, but nothing is being written. */
	readonly backgroundWait?: boolean
	/** A send waiting for the chat's transcript to be restored; queue behind it. */
	sendPending: boolean
	/** A turn this tab can neither follow nor stop, held by another tab on the same chat. */
	readonly runHeldElsewhere: boolean
	loadingLabel: string | undefined
	compacting: boolean
	currentReply: string
	currentReasoning: string
	currentReasoningActive: boolean
	readonly reasoningHiddenIndicatorLabel: string | undefined
	readonly automaticScroll: boolean
	enableAutomaticScroll: () => void
	disableAutomaticScroll: () => void

	// Composer
	instructions: string
	readonly sendInFlight: boolean
	/** Resolves to whether the draft was consumed as a turn. */
	sendRequest: (options?: ChatSendRequestOptions) => Promise<boolean | undefined>
	cancel: (reason?: string) => void
	setAiChatInput: (aiChatInput: AIChatInput) => void
	/** Unregisters `aiChatInput` if it is still the registered one. A host's chat can remount
	 * elsewhere (Home hands its session to /sessions), and the new composer may register before
	 * the old one's teardown runs. */
	releaseAiChatInput: (aiChatInput: AIChatInput) => void
	readonly queuedMessage: string
	queuedContext: ContextElement[] | undefined
	readonly queuedImages: AttachedImage[]
	readonly queuedFiles: AttachedTextFile[]
	readonly queuedBlobs: AttachedBlob[]
	queueMessage: (
		text: string,
		images?: AttachedImage[],
		context?: ContextElement[],
		files?: AttachedTextFile[],
		blobs?: AttachedBlob[]
	) => void
	dequeueMessage: () => void
	/** Whether a user stop (Esc, Stop) sends the queued message right away. Where it is
	 * false the stop hands the queue back to the composer, and the queued chip must not
	 * advertise Esc as "send now". */
	readonly stopSendsQueuedMessage: boolean
	/** Whether the queued message can go into the running turn once its running tool calls
	 * finish, instead of after the turn (Ctrl+Enter). Off where the turn runs as one job on
	 * the server, which leaves no point to add a message at. */
	readonly supportsMidTurnMessages: boolean
	/** The queued message is marked to go into the running turn. */
	readonly queuedSendsMidTurn: boolean
	sendQueuedMidTurn: () => void
	setComposerStaged: (key: string, editingIndex: number | null, bytes: number) => void
	/** Whether this composer holds anything unsent (text, pastes, attachments, reads in flight). */
	setComposerHasDraft: (key: string, hasDraft: boolean) => void
	clearComposerStaged: (key: string) => void
	attachmentBytesExcluding: (selfKey: string) => number

	// Per-message actions
	storedImages: (displayMessageIndex: number) => AttachedImage[] | undefined
	retryRequest: (messageIndex: number) => void
	restartGeneration: (
		displayMessageIndex: number,
		newContent?: string,
		pastes?: PasteAttachment[],
		images?: AttachedImage[],
		editedContext?: ContextElement[],
		files?: AttachedTextFile[]
	) => void | Promise<void>
	handleUserQuestionAnswer: (toolId: string, choices: string[]) => boolean
	/** Only a host whose loop can call `request_secret` serves these; the card is inert
	 * elsewhere. `saveSecret` rejects with the server's refusal, leaving the request open. */
	saveSecret?: (toolId: string, submission: SecretSubmission) => Promise<void>
	dismissSecret?: (toolId: string) => void
	/** Only a host whose loop can call `approve_run` serves this; the card is inert elsewhere.
	 * Undefined dismisses the card. */
	answerApproval?: (toolId: string, answer: ApprovalAnswer | undefined) => void
	handleToolConfirmation: (toolId: string, confirmed: boolean) => void
	/** Confirms a card asking to reach an outside party, and allows that party for every chat
	 * in the workspace. Hosts without per-workspace allowances leave it undefined. */
	allowTargetInWorkspace?: (toolId: string, targetKeys: string[]) => void
	handleScopeDecision: (toolId: string, decision: ScopeDecision) => void
	/** A tool is waiting on a run form the user is filling in. Escape belongs to that form
	 * then, not to the turn — see AIChatDisplay's window handler. */
	readonly hasPendingRunForm: boolean
	isRunFormPending: (toolCallId: string) => boolean

	// Copilot-only surfaces. Left undefined/false by hosts that have no LLM loop
	// of their own; the chrome they drive hides itself.
	isCopilot?: boolean
	isSessionChat: boolean
	/** Someone else's transcript, replayed for a reader who did not write it: markup that
	 * would execute or render beyond plain text (mermaid diagrams) stays off. */
	untrustedTranscript?: boolean
	/** Favicons and hover cards on the transcript's links. They send each hostname to Google, so
	 * only text a model writes to its own user turns them on: a flow's output can name internal
	 * services, and disclosing those is the flow author's call. */
	readonly showsLinkCards: boolean
	/** Model + reasoning picker. Off where the model is configured elsewhere. */
	supportsModelSettings: boolean
	/** The model the host's next turn sends, where `supportsModelSettings` is on. */
	readonly currentModel?: ReasoningProviderModel
	/** The AI config `currentModel` is resolved for: a session's own workspace's, never the tab's.
	 * Undefined while a session's is loading. */
	readonly aiInfo?: CopilotInfo

	/** Click a user message to edit and resend it. Needs a host that can rewind
	 * its own transcript, which a host replaying a server-side run cannot. */
	supportsMessageEditing: boolean
	/** Pin a message to keep it in the session's panel. Absent on a host with no such list. */
	readonly supportsPinning?: boolean
	isPinned?(message: DisplayMessage): boolean
	togglePin?(message: DisplayMessage): void
	/** The `+` menu's file entry and drag-and-drop onto the panel. Attachments ride
	 * one message; where they go afterwards is the host's business (see sendRequest). */
	supportsMessageAttachments: boolean
	/**
	 * Why attaching is off right now, when the host would otherwise take attachments. Distinct
	 * from `supportsMessageAttachments` being false, which means this chat never takes them:
	 * here the composer keeps the control and says what is missing, because moving the input
	 * elsewhere would only offer an editor that cannot work either.
	 */
	attachmentsUnavailableReason?: string
	/** The turn needs text: attachments alone cannot be sent. True where the consumer
	 * requires a message of its own — an AI agent step refuses a run with neither a
	 * `user_message` nor manual memory. */
	requiresMessageText: boolean
	/** The `+` menu's folder entries, backed by `attachedFiles`. A linked folder is a
	 * live handle on the user's disk, so only a host reading files in the browser has one. */
	supportsLinkedFolders: boolean
	/** `accept` for the file picker, and the drop filter. A host whose consumer only
	 * understands some formats narrows it so the rest are refused rather than ignored. */
	attachmentAccept: string
	/** How many attachments one turn can carry, when the consumer holds a fixed number —
	 * a flow input that is a single file, say. Undefined means no limit. Enforced at the
	 * picker and on drop, so what the composer shows is what the turn actually sends. */
	maxMessageAttachments?: number
	/** Take non-image attachments verbatim (`blobs`) instead of decoding them to text.
	 * True where the bytes are forwarded somewhere — object storage — rather than read
	 * in the browser. */
	attachmentsAsBlobs: boolean
	/** What this chat's next request carries, the current posture's plan-mode transition
	 * included. A consumer narrows it by tool metadata; assembling its own list from the
	 * sources behind it is how the advertised set and the sent set drift apart. */
	readonly tools: readonly Tool<any>[]
	/** Tools whose rows may fold into a run of lookups, of test runs or of draft writes. Every
	 * tool the transcript's chat could have called, not only `tools`: a row outlives the request
	 * that carried its tool. */
	readonly groupingTools: GroupingTools
	autonomyMode: AIAutonomyMode
	setAutonomyMode: (mode: AIAutonomyMode) => void
	/** Use, Plan or Build: offered by a session chat only. */
	readonly workModesAvailable: boolean
	workMode: AIWorkMode
	setWorkMode: (mode: AIWorkMode) => void
	readonly autoAcceptToolConfirmationsAvailable: boolean
	readonly planModeAvailable: boolean
	attachedFiles: AttachedFilesStore
	artifacts: SessionArtifactsStore
	openArtifact?: (artifactId: string, name: string, version?: ArtifactVersionTarget) => void
	/** Opens a file of the workspace's object storage in the session's side panel; only a
	 * session has one. */
	openS3File?: (file: S3FileRef) => void
	/** Opens an image in a preview panel beside the chat. Undefined where there is none, and
	 * a message image then expands in place. */
	openImage?: (source: ImageSource, label: string) => void
}

const CHAT_VIEW_HOST_CONTEXT_KEY = 'chatViewHost'

export function setChatViewHost(host: ChatViewHost) {
	setContext(CHAT_VIEW_HOST_CONTEXT_KEY, host)
}

/**
 * Resolve the host driving the chat in this subtree. Falls back to the
 * AIChatManager (scoped instance or app-wide singleton) so every existing
 * copilot chat keeps working without setting anything.
 */
export function getChatViewHost(): ChatViewHost {
	return getContext<ChatViewHost>(CHAT_VIEW_HOST_CONTEXT_KEY) ?? getAiChatManager()
}
