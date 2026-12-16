import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest'
import { writable } from 'svelte/store'
import type { FlowAIChatHelpers } from './flow/core'
import type { PipelineAIChatHelpers } from './pipeline/core'
import type { CurrentEditor } from '$lib/components/flows/types'
import type { ReviewChangesOpts } from './monaco-adapter'
import type { ChatCompletionMessageParam } from 'openai/resources/chat/completions.mjs'
import type { DisplayMessage } from './shared'
import type { AttachedImage } from './imageUtils'
import { AIChatManager, AIMode, AIAutonomyMode, aiChatManager } from './AIChatManager.svelte'
import { AIWorkMode, USE_MODE_WITHDRAWN } from './workMode'
import { createAppDomSelectorElement, createCodeSelection } from './context'
import { makePasteToken } from './pasteTokens'
import { PLAN_MODE_MESSAGES } from './planModeMessages'
import { runChatLoop } from './chatLoop'
import { clearWorkspaceRoleCache } from '$lib/user'

// This suite forces esm-env BROWSER=true (below). That makes @sveltejs/kit's
// client runtime (pulled transitively via $lib/navigation) evaluate browser-only
// globals at import time and throw "location is not defined" under the node test
// env. Stub the two $app modules $lib/navigation needs so kit's client runtime is
// never loaded. File-local: no other suite is affected.
vi.mock('$app/navigation', () => ({
	goto: vi.fn(),
	afterNavigate: vi.fn(),
	beforeNavigate: vi.fn()
}))

const mocks = vi.hoisted(() => ({
	getCurrentModel: vi.fn(),
	tryGetCurrentModel: vi.fn(),
	isWebSearchEnabledForProvider: vi.fn(),
	sendUserToast: vi.fn(),
	getOpenaiClient: vi.fn(),
	getAnthropicClient: vi.fn(),
	getStreamedCompletionText: vi.fn(),
	runChatLoop: vi.fn(),
	listResource: vi.fn(),
	getJob: vi.fn(),
	getJobUpdates: vi.fn(),
	whoami: vi.fn(),
	saveSecretRequest: vi.fn(),
	checkSubmission: vi.fn(),
	workspace: 'test_workspace' as string | undefined,
	// The workspace being browsed, which a session chat's own workspace need not be.
	navWorkspace: undefined as string | undefined,
	userWorkspaces: [] as unknown[]
}))

vi.mock('monaco-editor', () => ({
	Selection: class Selection {}
}))

vi.mock('$lib/utils/featureUsage', () => ({ logFeatureUsage: vi.fn() }))

vi.mock('$lib/gen', () => ({
	WorkspaceService: {
		listProtectionRules: vi.fn(async () => [])
	},
	ResourceService: {
		listResource: mocks.listResource,
		listResourceTypeNames: vi.fn(async () => [])
	},
	ScriptService: {},
	FlowService: {},
	UserService: {
		whoami: mocks.whoami
	},
	JobService: {
		getJob: mocks.getJob,
		getJobUpdates: mocks.getJobUpdates
	}
}))

// Autonomy mode is now namespaced by the logged-in user's email (see
// userScopedStorage); the mock emits one so scopedKey() resolves.
const TEST_EMAIL = 'admin@test'

vi.mock('$lib/stores', () => {
	// A minimal readable store: get(store) reads this value synchronously. Defined
	// inside the factory since vi.mock is hoisted above module-scope declarations.
	const readable = <T>(value: T) => ({
		subscribe: (run: (v: T) => void) => {
			run(value)
			return () => undefined
		}
	})
	return {
		workspaceStore: {
			subscribe: (run: (value: string | undefined) => void) => {
				run(mocks.workspace)
				return () => undefined
			}
		},
		// `workspace_id` is the workspace being browsed; consumers compare it against the
		// workspace they are asked about and fetch `whoami` for the latter on a mismatch.
		userStore: {
			subscribe: (run: (value: unknown) => void) => {
				run({
					username: 'admin',
					email: 'admin@test',
					is_admin: true,
					workspace_id: mocks.navWorkspace ?? mocks.workspace
				})
				return () => undefined
			}
		},
		// Read eagerly at module load by the open_page tool's restrictedOpenPages /
		// allowedTriggerKinds / allowsAllWorkspacesRuns (global/core.ts) as the manager's
		// tools are built.
		superadmin: readable(false),
		devopsRole: readable(false),
		userWorkspaces: {
			subscribe: (run: (value: unknown[]) => void) => {
				run(mocks.userWorkspaces)
				return () => undefined
			}
		},
		// Read by roleForWorkspace (global/core.ts), which may only settle a
		// non-membership once this has resolved.
		usersWorkspaceStore: readable({ workspaces: [] as unknown[] }),
		NON_MEMBER_USERNAME: 'superadmin',
		enterpriseLicense: readable(undefined),
		// The admin above holds every role capability.
		roleCapabilities: readable({
			code: true,
			flows: 'full',
			apps: 'full',
			manage_schedules: true,
			manage_triggers: true,
			visibility: {}
		})
	}
})

vi.mock('$lib/toast', () => ({
	sendUserToast: mocks.sendUserToast
}))

vi.mock('$lib/aiStore', () => ({
	// `sendRequest` reads it before anything else, so a test that goes through a real turn
	// rather than driving the manager directly needs it present and enabled.
	copilotInfo: writable({ enabled: true, workspaceDisabled: false, aiModels: [] }),
	copilotSessionModel: writable(undefined),
	getCurrentModel: mocks.getCurrentModel,
	tryGetCurrentModel: mocks.tryGetCurrentModel,
	// A session reads its own workspace's config; here every workspace has the same one.
	getWorkspaceCopilotInfo: () => ({ enabled: true, workspaceDisabled: false, aiModels: [] }),
	loadWorkspaceCopilotInfo: async () => ({ enabled: true, workspaceDisabled: false, aiModels: [] }),
	resolveModelFor: mocks.getCurrentModel,
	tryResolveModelFor: mocks.tryGetCurrentModel,
	getCombinedCustomPrompt: () => '',
	getCustomPromptParts: () => ({}),
	getUserCustomPrompts: () => ({}),
	setUserCustomPrompts: () => {},
	isWebSearchEnabledForProvider: mocks.isWebSearchEnabledForProvider
}))

vi.mock('../lib', () => ({
	workspaceAIClients: {
		subscribe: () => () => undefined,
		getOpenaiClient: mocks.getOpenaiClient,
		getAnthropicClient: mocks.getAnthropicClient
	},
	getStreamedCompletionText: mocks.getStreamedCompletionText,
	modelSupportsWebSearch: (provider: string) => provider === 'openai' || provider === 'anthropic'
}))

vi.mock('./api/apiTools', () => ({
	loadApiTools: vi.fn()
}))

vi.mock('./secretRequest', async (importOriginal) => ({
	...(await importOriginal<typeof import('./secretRequest')>()),
	saveSecretRequest: mocks.saveSecretRequest,
	checkSubmission: mocks.checkSubmission
}))

vi.mock('$lib/components/resourceConnectionTest', () => ({
	canTestUnsaved: vi.fn(),
	testUnsavedResource: vi.fn()
}))

// Mock only runChatLoop; keep the real truncateToToolPairedPrefix (pure) that
// the manager uses to commit partial output.
vi.mock('./chatLoop', async (importOriginal) => ({
	...(await importOriginal<typeof import('./chatLoop')>()),
	runChatLoop: mocks.runChatLoop
}))

// Force BROWSER=true so localStorage-backed autonomy persistence is exercised
// (the vitest "server" env reports BROWSER=false, which would short-circuit it).
vi.mock('esm-env', async (importOriginal) => ({
	...(await importOriginal<typeof import('esm-env')>()),
	BROWSER: true
}))

beforeEach(() => {
	vi.clearAllMocks()
	mocks.getCurrentModel.mockReturnValue(undefined)
	mocks.tryGetCurrentModel.mockReturnValue(undefined)
	mocks.isWebSearchEnabledForProvider.mockReturnValue(true)
	mocks.getOpenaiClient.mockReturnValue({})
	mocks.getAnthropicClient.mockReturnValue({})
	mocks.listResource.mockResolvedValue([])
	// Re-seeded here rather than in the factory: clearAllMocks keeps implementations, so a
	// test that makes the updates endpoint fail would otherwise leave it failing for the rest
	// of the file. Neutral by default — completion is getJob's answer.
	mocks.getJobUpdates.mockResolvedValue({ completed: false, running: true })
	mocks.workspace = 'test_workspace'
	mocks.runChatLoop.mockResolvedValue({
		addedMessages: [],
		tokenUsage: { prompt: 0, completion: 0, total: 0 },
		hitMaxIterations: false
	})
})

function createFlowHelpers({
	hasPendingChanges = () => false,
	acceptAllModuleActions = vi.fn(),
	testFlow = vi.fn(),
	storagePath = 'u/admin/live_flow'
}: {
	hasPendingChanges?: () => boolean
	acceptAllModuleActions?: () => void
	testFlow?: FlowAIChatHelpers['testFlow']
	storagePath?: string
} = {}): FlowAIChatHelpers {
	return {
		getStoragePath: () => storagePath,
		getFlowAndSelectedId: vi.fn(),
		getRootModules: vi.fn(),
		inlineScriptSession: { get: vi.fn(), set: vi.fn(), clear: vi.fn() },
		setSnapshot: vi.fn(),
		revertToSnapshot: vi.fn(),
		setCode: vi.fn(),
		setFlowJson: vi.fn(),
		getFlowInputsSchema: vi.fn(),
		canEditFlowInputs: () => true,
		updateExprsToSet: vi.fn(),
		acceptAllModuleActions,
		rejectAllModuleActions: vi.fn(),
		hasPendingChanges,
		selectStep: vi.fn(),
		testFlow,
		getLintErrors: vi.fn()
	} as unknown as FlowAIChatHelpers
}

describe('AIChatManager unmounted-chat guard', () => {
	// Nothing renders the shared manager's chat, so an entry point that still drives it
	// would otherwise stream and apply tool calls off-screen.
	it('drops a turn on the shared manager, not on a session chat', async () => {
		aiChatManager.instructions = 'do a thing'
		await aiChatManager.sendRequest()
		expect(mocks.runChatLoop).not.toHaveBeenCalled()

		const session = new AIChatManager()
		session.isSessionChat = true
		session.instructions = 'do a thing'
		await session.sendRequest()
		expect(mocks.runChatLoop).toHaveBeenCalled()
	})
})

describe('AIChatManager run form', () => {
	// A transcript can be persisted mid-turn (a background job's status write) and
	// restored into a fresh manager, which has none of the turn's callbacks. Cancel is
	// then the card's only exit, and until it settles pendingUserAction keeps the whole
	// session reading as needs-confirmation.
	// A save that fires mid-turn (jobs tray, review dock) stores a transcript nothing
	// will resume. Storing a card still pending brings back a form whose Run resolves
	// no callback.
	it('stores loading cards settled when a mid-turn save fires', async () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_r',
				content: 'Waiting for you to confirm the arguments of "f/a/b"',
				isLoading: true,
				runForm: { path: 'f/a/b', schema: {}, args: {} }
			}
		]
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		manager.markJobsReviewed([])
		manager.dismissJob('nope')
		await Promise.resolve()

		const { isActiveRunForm } = await import('./shared')
		const stored = saveChat.mock.calls.at(-1)?.[0]?.[0]
		expect(stored?.runForm?.canceled).toBe(true)
		// What every mid-turn save has to hold: no stored card renders a live form. A
		// save path added without settling would restore a Run that resolves nothing.
		expect(isActiveRunForm(stored!)).toBe(false)
		// The live card is untouched — the turn is still parked on it.
		expect(manager.displayMessages[0].isLoading).toBe(true)
	})

	// Only the rendered form reads the schema, and a settled card renders none. Kept, it
	// would sit in history for the life of the chat with the script's own password and
	// file defaults inside it.
	it('drops the schema from a card that has stopped showing a form', () => {
		const manager = new AIChatManager()
		const runForm = { path: 'f/a/b', schema: { properties: { tok: { password: true } } }, args: {} }
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'call_r', content: '', isLoading: true, runForm }
		]

		manager.handleRunFormCancel('call_r')

		expect(manager.displayMessages[0].runForm?.schema).toBeUndefined()
		expect(manager.displayMessages[0].runForm?.canceled).toBe(true)
	})

	// A run writes what it ran onto the card; a cancelled one never gets there, so without
	// this its Inputs tab still names the proposal the card was published on — a secret the
	// mounted field had already replaced with a reference.
	it('settles a cancelled card on what the form held, not on the proposal', async () => {
		const manager = new AIChatManager()
		const schema = {
			properties: { token: { password: true }, spare: { password: true }, note: {} }
		}
		const runForm = {
			path: 'f/a/b',
			schema,
			args: { token: 'hunter2', spare: 'untouched', note: 'hello' }
		}
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_r',
				content: '',
				isLoading: true,
				parameters: { ...runForm.args },
				runForm
			}
		]

		void manager.requestRunArgs('call_r', runForm)
		const draft = manager.runFormDraft('call_r', runForm)
		draft.args.token = '$var:u/admin/secret_arg/AbC'
		draft.args.note = 'goodbye'

		manager.handleRunFormCancel('call_r')

		expect(manager.displayMessages[0].parameters).toEqual({
			token: '$var:u/admin/secret_arg/AbC',
			// Never minted, so still the secret itself.
			spare: '<hidden>',
			note: 'goodbye'
		})
	})

	// Only a deployed item has a page with a form to confirm on: a test run executes the
	// draft being written, and a chat-enabled flow's page is a conversation. Routing either
	// there would park the call on a page that can never answer it.
	it('hands a deployed run to a page already open, and nothing else', async () => {
		const manager = new AIChatManager()
		const routed: any[] = []
		manager.openRunOnDeployedPage = (a) => {
			routed.push(a)
			return true
		}

		void manager.requestRunArgs('call_run', {
			path: 'f/a/b',
			kind: 'run',
			runnableKind: 'flow',
			summary: 'Plain flow',
			schema: {},
			args: {}
		})
		void manager.requestRunArgs('call_test', {
			path: 'f/a/b',
			kind: 'test',
			schema: {},
			args: {}
		})
		void manager.requestRunArgs('call_chat', {
			path: 'f/a/c',
			kind: 'run',
			conversational: true,
			schema: {},
			args: {}
		})

		expect(routed).toEqual([
			{
				toolCallId: 'call_run',
				kind: 'flow',
				path: 'f/a/b',
				summary: 'Plain flow',
				carries: true,
				// Never opens a tab of its own: the reader did not ask for one here.
				onlyIfAlreadyOpen: true
			}
		])
		// Routed after the form is installed, so the page finds the call the moment it mounts.
		expect(manager.isRunFormPending('call_run')).toBe(true)
	})

	// Stopping the turn is the form's other way out, and it settles cards through
	// settledToolDisplay rather than through #settleRunForm.
	it('settles a stopped form on what it held too', () => {
		const manager = new AIChatManager()
		const schema = { properties: { token: { password: true }, note: {} } }
		const runForm = { path: 'f/a/b', schema, args: { token: 'hunter2', note: 'hello' } }
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_r',
				content: '',
				isLoading: true,
				parameters: { ...runForm.args },
				runForm
			}
		]

		void manager.requestRunArgs('call_r', runForm)
		const draft = manager.runFormDraft('call_r', runForm)
		draft.args.token = '$var:u/admin/secret_arg/AbC'
		draft.args.note = 'goodbye'

		manager.cancel()

		expect(manager.displayMessages[0].parameters).toEqual({
			token: '$var:u/admin/secret_arg/AbC',
			note: 'goodbye'
		})
	})

	// The tool reads the deployed schema before it asks for arguments. A stop during that
	// read drains the callbacks and settles the card, so a waiter installed afterwards was
	// one no rendered form could resolve: the turn stayed loading until a second stop.
	it('installs no run-form waiter once the turn is stopped', async () => {
		const manager = new AIChatManager()
		// The turn the tool is running under; cancel aborts it.
		manager.abortController = new AbortController()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_late',
				content: 'Executing...',
				isLoading: true
			}
		]

		manager.cancel()

		await expect(
			manager.requestRunArgs('call_late', { path: 'f/a/b', schema: {}, args: {} })
		).resolves.toBeUndefined()
		expect(manager.isRunFormPending('call_late')).toBe(false)
	})

	// The stop lands while the tool is still reading the deployed schema, so the form is
	// attached after the card was settled. Nothing settles it a second time — the card
	// stops loading without the form ever rendering — so the schema would otherwise stay
	// in the transcript with the script's own password default inside it.
	it('drops the schema from a form attached after the turn was stopped', async () => {
		const manager = new AIChatManager()
		manager.abortController = new AbortController()
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'call_x', content: 'Executing...', isLoading: true }
		]
		manager.cancel()

		const runForm = {
			path: 'f/a/b',
			schema: { properties: { tok: { password: true, default: 'hunter2' } } },
			args: {}
		}
		manager.applyToolStatus('call_x', { content: 'Waiting for you...', runForm, isLoading: true })

		await expect(manager.requestRunArgs('call_x', runForm)).resolves.toBeUndefined()
		expect(manager.displayMessages[0].runForm?.schema).toBeUndefined()
		expect(JSON.stringify(manager.displayMessages[0])).not.toContain('hunter2')
	})

	// Stop ends the turn, not the job: the deployed script is already running with all
	// its side effects, so the transcript must not record it as cancelled.
	it('does not mark a started run cancelled when the turn is stopped', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_s',
				content: 'Running "f/a/b"...',
				isLoading: true,
				runForm: { path: 'f/a/b', schema: {}, args: {}, submitted: true, started: true }
			}
		]

		manager.cancelLoadingTools()

		const settled = manager.displayMessages[0]
		expect(settled.runForm?.canceled).toBe(false)
		expect(settled.error).toBe(undefined)
		expect(settled.isLoading).toBe(false)
	})

	// Run flips `submitted` a round trip before the job id arrives, and nothing threads
	// the stop into that request — so the card claims neither outcome for that window.
	it('claims neither outcome for a run stopped while its job was starting', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_s',
				content: 'Running "f/a/b"...',
				isLoading: true,
				runForm: { path: 'f/a/b', schema: {}, args: {}, submitted: true }
			}
		]

		manager.cancelLoadingTools()

		const settled = manager.displayMessages[0]
		expect(settled.runForm?.canceled).toBe(false)
		expect(settled.error).toBe(undefined)
		expect(settled.content).toBe(
			'Run f/a/b — Canceled while starting, check the runs page for a job'
		)
	})

	// Only a form the user never submitted was cancelled outright.
	it('marks an unsubmitted run cancelled when the turn is stopped', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_u',
				content: 'Waiting for you to confirm the arguments of "f/a/b"',
				isLoading: true,
				runForm: { path: 'f/a/b', schema: {}, args: {} }
			}
		]

		manager.cancelLoadingTools()

		const settled = manager.displayMessages[0]
		expect(settled.runForm?.canceled).toBe(true)
		expect(settled.content).toBe('Run f/a/b — Canceled')
	})
})

// Stop cannot withdraw a save already sent, so the card must end on what the save did.
describe('AIChatManager secret request', () => {
	it('ends the turn at stop, and settles the card on a save that lands after it', async () => {
		const manager = new AIChatManager()
		const request = { workspace: 'test_workspace', path: 'u/a/key', label: 'API key' }
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'call_s', content: '', isLoading: true, secretRequest: request }
		]
		let land!: (outcome: { path: string; replaced: boolean; variables: string[] }) => void
		mocks.saveSecretRequest.mockReturnValueOnce(new Promise((resolve) => (land = resolve)))

		const toolResult = manager.requestSecret('call_s', request)
		const saved = manager.saveSecret('call_s', {
			path: 'u/a/key',
			replace: false,
			secrets: { '': 'sk-1' }
		})
		manager.cancel()
		expect(await toolResult).toBeUndefined()

		// Opening another chat first would settle this card in that one, so it waits.
		const loadPast = vi.spyOn(manager.historyManager, 'loadPastChat').mockResolvedValue(undefined)
		const switched = manager.loadPastChat('other')
		await Promise.resolve()
		expect(loadPast).not.toHaveBeenCalled()

		// A follow-up sent while it waits keeps its conversation.
		manager.loading = true
		land({ path: 'u/a/key', replaced: false, variables: ['u/a/key'] })
		await saved
		await switched
		expect(loadPast).not.toHaveBeenCalled()
		const card = manager.displayMessages[0]
		expect(card.role === 'tool' && card.secretRequest).toMatchObject({
			saved: { path: 'u/a/key' },
			saving: false
		})
	})

	it('records the drafts and tells the model of a failed check when the save lands after stop', async () => {
		const manager = new AIChatManager()
		manager.initModifiedItemsTracking()
		const note = vi.spyOn(manager, 'queueModelNote').mockResolvedValue(undefined)
		const request = {
			workspace: 'test_workspace',
			path: 'u/a/s3',
			label: 'S3',
			resource: {
				type: 's3',
				value: {},
				secretFields: [{ field: 'secretKey', label: 'Secret key' }]
			}
		}
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'call_l', content: '', isLoading: true, secretRequest: request }
		]
		let land!: (outcome: { path: string; replaced: boolean; variables: string[] }) => void
		mocks.saveSecretRequest.mockReturnValueOnce(new Promise((resolve) => (land = resolve)))
		mocks.checkSubmission.mockResolvedValueOnce({ ok: false, error: 'InvalidAccessKeyId' })

		void manager.requestSecret('call_l', request)
		const saved = manager.saveSecret('call_l', { path: 'u/a/s3', replace: false, secrets: {} })
		manager.cancel()
		land({ path: 'u/a/s3', replaced: false, variables: ['u/a/s3'] })
		await saved

		expect([...(manager.modifiedItems ?? [])].sort()).toEqual([
			'resource:u/a/s3',
			'variable:u/a/s3'
		])
		expect(note).toHaveBeenCalledWith(expect.stringContaining('InvalidAccessKeyId'))
	})
})

// The resource exists once saved, so a failed check must never read as dismissed.
describe('AIChatManager secret connection check', () => {
	it('keeps the card open on a failed check, and settles it as saved when the user keeps it', async () => {
		const manager = new AIChatManager()
		const request = {
			workspace: 'test_workspace',
			path: 'u/a/db',
			label: 'Postgres',
			resource: {
				type: 'postgresql',
				value: {},
				secretFields: [{ field: 'password', label: 'Password' }]
			}
		}
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'call_c', content: '', isLoading: true, secretRequest: request }
		]
		mocks.saveSecretRequest.mockResolvedValueOnce({
			path: 'u/a/db',
			replaced: false,
			variables: ['u/a/db']
		})
		mocks.checkSubmission.mockResolvedValueOnce({ ok: false, error: 'Network is unreachable' })

		const toolResult = manager.requestSecret('call_c', request)
		await expect(
			manager.saveSecret('call_c', { path: 'u/a/db', replace: false, secrets: { password: 'x' } })
		).rejects.toThrow('Network is unreachable')
		const open = manager.displayMessages[0]
		expect(open.role === 'tool' && open.secretRequest?.saved).toBeFalsy()

		manager.dismissSecret('call_c')
		expect(await toolResult).toMatchObject({
			path: 'u/a/db',
			check: { ok: false, error: 'Network is unreachable' }
		})
	})
})

describe('AIChatManager.sendOrQueue', () => {
	// The programmatic senders (an editor's "AI Fix", an arriving hand-off) have no
	// composer to enforce the composer's rule for them: a second loop on one manager
	// shares its abort controller and transcript.
	it('queues instead of starting a second turn while one is streaming', () => {
		const manager = new AIChatManager()
		manager.loading = true
		manager.sendOrQueue('fix the failing run')
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.queuedMessage).toBe('fix the failing run')
	})

	it('sends straight away when idle', async () => {
		const manager = new AIChatManager()
		manager.sendOrQueue('fix the failing run')
		await vi.waitFor(() => expect(mocks.runChatLoop).toHaveBeenCalled())
		expect(manager.queuedMessage).toBe('')
	})

	// `loading` only rises after a send's attachment upkeep, so gating on it alone
	// leaves a window where a second programmatic send slips through.
	it('queues during a send that has not reached loading yet', async () => {
		const manager = new AIChatManager()
		let releaseUpkeep: (() => void) | undefined
		vi.spyOn(manager.attachedFiles, 'refreshFolders').mockImplementation(
			() => new Promise<void>((resolve) => (releaseUpkeep = resolve))
		)
		manager.instructions = 'first turn'
		const sending = manager.sendRequest()
		await vi.waitFor(() => expect(manager.sendInFlight).toBe(true))
		expect(manager.loading).toBe(false)

		manager.sendOrQueue('fix the failing run')
		expect(manager.queuedMessage).toBe('fix the failing run')

		// Drain before leaving: a send still in flight would run its epilogue
		// (queue flush included) inside whichever test happens to be next.
		releaseUpkeep?.()
		await sending
	})

	// A session's chat is restored after its manager is handed out, so the first
	// send waits on that restore — before `sendInFlight`, which the restore reads
	// to decide whether to bail.
	it('queues while a send waits on the chat restore gate', async () => {
		const manager = new AIChatManager()
		let openGate: (() => void) | undefined
		manager.setReadyGate(new Promise<void>((resolve) => (openGate = resolve)))
		manager.instructions = 'first turn'
		const sending = manager.sendRequest()
		await vi.waitFor(() => expect(manager.sendPending).toBe(true))
		expect(manager.sendInFlight).toBe(false)

		manager.sendOrQueue('fix the failing run')
		expect(manager.queuedMessage).toBe('fix the failing run')

		openGate?.()
		await sending
	})
})

describe('AIChatManager request errors', () => {
	const openaiModel = { provider: 'openai', model: 'gpt-4o' }

	beforeEach(() => {
		localStorage.clear()
		mocks.getCurrentModel.mockReturnValue(openaiModel)
		mocks.tryGetCurrentModel.mockReturnValue(openaiModel)
	})

	const failedMessage = (manager: AIChatManager) =>
		manager.displayMessages.findLast((m) => m.role === 'user') as
			| { error?: boolean; errorDetail?: { text: string; hint?: string } }
			| undefined
	const errorToasts = () => mocks.sendUserToast.mock.calls.filter((c: unknown[]) => c[1] === true)

	it('shows the error under the message, without a web-search hint or a toast', async () => {
		const manager = new AIChatManager()
		manager.instructions = 'Search for recent docs'
		mocks.isWebSearchEnabledForProvider.mockReturnValue(true)
		mocks.sendUserToast.mockClear()
		mocks.runChatLoop.mockRejectedValueOnce(new Error('provider quota exceeded'))

		await manager.sendRequest()

		expect(failedMessage(manager)?.error).toBe(true)
		expect(failedMessage(manager)?.errorDetail?.text).toBe('provider quota exceeded')
		expect(failedMessage(manager)?.errorDetail?.hint).toBeUndefined()
		expect(errorToasts()).toEqual([])
	})

	it('adds the web-search hint when fallback happened and the request still fails', async () => {
		const manager = new AIChatManager()
		manager.instructions = 'Search for recent docs'
		mocks.isWebSearchEnabledForProvider.mockReturnValue(true)
		mocks.runChatLoop.mockImplementationOnce(async (config) => {
			config.onWebSearchUnavailable?.()
			throw new Error('provider quota exceeded')
		})

		await manager.sendRequest()

		expect(failedMessage(manager)?.errorDetail?.hint).toBe(
			'Web search is unavailable for this provider/model/key. Disable web search in workspace settings and try again.'
		)
	})
})

describe('AIChatManager provider tools', () => {
	it('lists web search exactly when a turn would attach it', () => {
		const manager = new AIChatManager()
		const withModel = (provider: string) =>
			mocks.tryGetCurrentModel.mockReturnValue({ provider, model: 'm' })

		withModel('anthropic')
		mocks.isWebSearchEnabledForProvider.mockReturnValue(true)
		expect(manager.providerTools.map((t) => t.name)).toEqual(['Web search'])
		// Never mixed into what the request path dispatches.
		expect(manager.availableTools.map((t) => t.def.function.name)).not.toContain('web_search')

		mocks.isWebSearchEnabledForProvider.mockReturnValue(false)
		expect(manager.providerTools).toEqual([])

		mocks.isWebSearchEnabledForProvider.mockReturnValue(true)
		withModel('mistral')
		expect(manager.providerTools).toEqual([])
	})
})

describe('AIChatManager global skills', () => {
	const model = { provider: 'openai', model: 'gpt-4o' }

	beforeEach(() => {
		localStorage.clear()
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// Every readable skill reaches the prompt; only the paths someone decided about
	// are stored, keyed by workspace and account (see skills/enabledSkills.ts).
	function turnOffSkills(workspace: string, ...paths: string[]) {
		const stored = JSON.parse(localStorage.getItem('wm_skills_enabled') ?? '{}')
		stored[`${workspace}:${TEST_EMAIL}`] = Object.fromEntries(paths.map((p) => [p, false]))
		localStorage.setItem('wm_skills_enabled', JSON.stringify(stored))
	}

	it('loads skills after beforeSend commits the session workspace', async () => {
		let resolveParentSkills: ((skills: unknown[]) => void) | undefined
		const parentSkills = new Promise<unknown[]>((resolve) => {
			resolveParentSkills = resolve
		})
		mocks.workspace = 'parent'
		mocks.listResource.mockImplementation(({ workspace }: { workspace: string }) => {
			if (workspace === 'parent') {
				return parentSkills
			}
			return Promise.resolve([
				{ path: 'f/skills/child-skill', description: 'child workspace skill' }
			])
		})
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			expect(config.workspace).toBe('child')
			expect(config.systemMessage.content).toContain('child-skill')
			expect(config.systemMessage.content).not.toContain('parent-skill')
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.beforeSend = () => {
			mocks.workspace = 'child'
		}

		await manager.sendRequest({ instructions: 'first', mode: AIMode.GLOBAL })
		resolveParentSkills?.([
			{ path: 'f/skills/parent-skill', description: 'parent workspace skill' }
		])
		await Promise.resolve()

		expect(mocks.listResource).toHaveBeenCalledWith(
			expect.objectContaining({ workspace: 'parent', resourceType: 'ai_skill' })
		)
		expect(mocks.listResource).toHaveBeenCalledWith(
			expect.objectContaining({ workspace: 'child', resourceType: 'ai_skill' })
		)
		expect(manager.systemMessage.content).toContain('child-skill')
		expect(manager.systemMessage.content).not.toContain('parent-skill')
	})

	it('leaves a skill turned off out of the prompt', async () => {
		mocks.listResource.mockResolvedValue([
			{ path: 'f/skills/selected', description: 'left on, like every skill starts' },
			{ path: 'f/skills/unselected', description: 'the one turned off' }
		])
		turnOffSkills('test_workspace', 'f/skills/unselected')

		const manager = new AIChatManager()
		manager.isSessionChat = true
		await manager.refreshGlobalSkills('test_workspace')
		await manager.changeMode(AIMode.GLOBAL)

		expect(manager.systemMessage.content).toContain('f/skills/selected')
		expect(manager.systemMessage.content).not.toContain('f/skills/unselected')
	})

	it('expands a leading slash skill command for the model while preserving the displayed text', async () => {
		mocks.listResource.mockResolvedValue([
			{ path: 'u/admin/review-code', description: 'review code for bugs' }
		])
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const userMessage = config.messages[config.messages.length - 1]
			expect(userMessage.content).toContain('Use the skill at "u/admin/review-code". find bugs')
			expect(userMessage.content).not.toContain('/review-code find bugs')
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		const manager = new AIChatManager()
		manager.isSessionChat = true

		await manager.sendRequest({ instructions: '/review-code find bugs', mode: AIMode.GLOBAL })

		expect(manager.displayMessages[0]?.content).toBe('/review-code find bugs')
	})

	it('does not expand a slash command two folders both answer to', async () => {
		mocks.listResource.mockResolvedValue([
			{ path: 'u/admin/deploy', description: 'personal deploy steps' },
			{ path: 'f/team/deploy', description: 'the team deploy steps' }
		])
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			// Picking either one would silently apply instructions the user did not
			// choose, so the text is left alone for the model to ask about.
			const userMessage = config.messages[config.messages.length - 1]
			expect(userMessage.content).toContain('/deploy ship it')
			expect(userMessage.content).not.toContain('Use the skill at')
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		const manager = new AIChatManager()
		manager.isSessionChat = true

		await manager.sendRequest({ instructions: '/deploy ship it', mode: AIMode.GLOBAL })
	})
})

describe('AIChatManager global prompt identity', () => {
	const model = { provider: 'openai', model: 'gpt-4o' }

	beforeEach(() => {
		localStorage.clear()
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
		mocks.listResource.mockResolvedValue([])
	})

	afterEach(() => {
		mocks.navWorkspace = undefined
		mocks.userWorkspaces = []
		clearWorkspaceRoleCache()
	})

	// The identity must be settled before the first request, not after the model has
	// already been told to write to a `u/<username>/...` that does not exist there.
	it('resolves the identity for the workspace beforeSend commits, not the browsed one', async () => {
		mocks.workspace = 'parent'
		mocks.navWorkspace = 'parent'
		mocks.userWorkspaces = [{ id: 'parent' }, { id: 'child' }]
		mocks.whoami.mockImplementation(async ({ workspace }: { workspace: string }) => ({
			username: `${workspace}_user`,
			email: 'admin@test',
			is_admin: false,
			operator: false,
			groups: [],
			folders: [`${workspace}_folder`],
			folders_read: [`${workspace}_folder`]
		}))
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			expect(config.systemMessage.content).toContain('workspace username is "child_user"')
			expect(config.systemMessage.content).toContain('`f/child_folder`')
			expect(config.systemMessage.content).not.toContain('parent_folder')
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.beforeSend = () => {
			mocks.workspace = 'child'
		}

		await manager.sendRequest({ instructions: 'first', mode: AIMode.GLOBAL })

		expect(mocks.whoami).toHaveBeenCalledWith({ workspace: 'child' })
		expect(manager.systemMessage.content).toContain('workspace username is "child_user"')
	})
})

describe('AIChatManager autonomy mode', () => {
	beforeEach(() => {
		localStorage.clear()
		// These tests exercise the transition into auto-accept, so start from the
		// ask-permission baseline rather than the new auto-accept-edits default.
		localStorage.setItem(`ai-chat-autonomy-mode::${TEST_EMAIL}`, AIAutonomyMode.DEFAULT)
		vi.clearAllMocks()
	})

	it('accepts pending flow edits when auto-accept is enabled from script mode', async () => {
		const manager = new AIChatManager()
		const acceptAllModuleActions = vi.fn()

		manager.mode = AIMode.SCRIPT
		manager.setFlowHelpers(
			createFlowHelpers({
				hasPendingChanges: () => true,
				acceptAllModuleActions
			})
		)

		manager.setAutonomyMode(AIAutonomyMode.ACCEPT_EDIT)

		expect(acceptAllModuleActions).toHaveBeenCalledTimes(1)
	})

	it('accepts pending flow edits when helpers register while auto-accept is already enabled', async () => {
		const manager = new AIChatManager()
		const acceptAllModuleActions = vi.fn()

		manager.mode = AIMode.SCRIPT
		manager.setAutonomyMode(AIAutonomyMode.ACCEPT_EDIT)
		manager.setFlowHelpers(
			createFlowHelpers({
				hasPendingChanges: () => true,
				acceptAllModuleActions
			})
		)

		expect(acceptAllModuleActions).toHaveBeenCalledTimes(1)
	})

	it('waits for flow step editor review before resolving applyScriptEditorCode', async () => {
		const manager = new AIChatManager()
		let finishReview: (() => void) | undefined
		const reviewPromise = new Promise<void>((resolve) => {
			finishReview = resolve
		})
		const hideDiffMode = vi.fn()
		const reviewAndApplyCode = vi.fn(() => reviewPromise)
		const opts = { mode: 'apply' } satisfies ReviewChangesOpts

		manager.listenForCurrentEditorChanges({
			type: 'script',
			stepId: 'step-a',
			editor: {
				reviewAndApplyCode,
				getLintErrors: vi.fn()
			},
			showDiffMode: vi.fn(),
			hideDiffMode,
			diffMode: false,
			lastDeployedCode: undefined
		} as unknown as CurrentEditor)

		let applied = false
		const applyPromise = manager
			.applyScriptEditorCode('export async function main() {}', opts)
			.then(() => {
				applied = true
			})

		await Promise.resolve()

		expect(hideDiffMode).toHaveBeenCalledTimes(1)
		expect(reviewAndApplyCode).toHaveBeenCalledWith('export async function main() {}', opts)
		expect(applied).toBe(false)

		finishReview?.()
		await applyPromise

		expect(applied).toBe(true)
	})

	it('does not pass the AI session id as a flow test conversation id in global mode', async () => {
		const manager = new AIChatManager()
		const testFlow = vi.fn(async () => 'job-flow-preview')

		manager.isSessionChat = true
		manager.sessionId = 'htc1xouxd96dcyo6ruqo39'
		manager.setFlowHelpers(createFlowHelpers({ testFlow }))

		manager.changeMode(AIMode.GLOBAL)
		const jobId = await manager.helpers.testActiveFlow('u/admin/live_flow', { name: 'Ada' })

		expect(jobId).toBe('job-flow-preview')
		// Second argument is the chat-mode memory id, which only `test_run_flow`'s
		// own `memory_id` supplies — never the session id.
		expect(testFlow).toHaveBeenCalledWith({ name: 'Ada' }, undefined)
		// A session chat resolves an editor by its storage path, so it never names one.
		expect(manager.flowAiChatHelpers).toBeUndefined()
	})

	// Session tabs keep every open flow editor mounted, so the last one to register is routinely
	// a different flow than the one being tested.
	it('tests the flow editor mounted on the storage path, not the last one registered', async () => {
		const manager = new AIChatManager()
		const testTarget = vi.fn(async () => 'job-target-flow')
		const testLast = vi.fn(async () => 'job-last-flow')

		manager.setFlowHelpers(
			createFlowHelpers({ testFlow: testTarget, storagePath: 'u/admin/live_flow' })
		)
		manager.setFlowHelpers(
			createFlowHelpers({ testFlow: testLast, storagePath: 'u/admin/other_flow' })
		)

		manager.changeMode(AIMode.GLOBAL)
		const jobId = await manager.helpers.testActiveFlow('u/admin/live_flow', { name: 'Ada' })

		expect(jobId).toBe('job-target-flow')
		expect(testLast).not.toHaveBeenCalled()
	})
})

// The posture's own behaviour lives in planModeController.test.ts. What is left here is the
// wiring only the manager owns: which pending confirmation cards a change of work mode or of
// autonomy mode answers, and with what.
describe('AIChatManager plan mode posture', () => {
	beforeEach(() => {
		localStorage.clear()
		localStorage.setItem(`ai-chat-autonomy-mode::${TEST_EMAIL}`, AIAutonomyMode.DEFAULT)
		vi.clearAllMocks()
	})

	const sessionManager = (mode = AIAutonomyMode.DEFAULT) => {
		const manager = new AIChatManager()
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		manager.setAutonomyMode(mode)
		return manager
	}

	it('enters plan mode through the tool and leaves the confirmations setting alone', async () => {
		const manager = sessionManager(AIAutonomyMode.ACCEPT_EDIT)

		await manager.planMode.enterTool.fn({
			args: { reason: 'research the change first' },
			workspace: 'test-workspace',
			helpers: {},
			toolCallbacks: { setToolStatus: vi.fn(), removeToolStatus: vi.fn() },
			toolId: 'call_enter'
		})

		expect(manager.planModeActive).toBe(true)
		expect(manager.autonomyMode).toBe(AIAutonomyMode.ACCEPT_EDIT)
	})

	it('refuses to move a session chat out of GLOBAL, so the gate cannot lift under it', () => {
		const manager = sessionManager(AIAutonomyMode.ACCEPT_EDIT)
		manager.setWorkMode(AIWorkMode.PLAN)
		expect(manager.planModeActive).toBe(true)
		// Without a configured model changeMode returns early on SCRIPT, and the case would pass
		// against the very guard it is meant to pin.
		mocks.getCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
		const logged = vi.spyOn(console, 'error').mockImplementation(() => {})

		manager.changeMode(AIMode.SCRIPT)

		expect(manager.mode).toBe(AIMode.GLOBAL)
		expect(manager.planModeActive).toBe(true)
		// A switch that silently does nothing gives its caller no way to learn why.
		expect(logged).toHaveBeenCalled()
		logged.mockRestore()
	})

	it('never auto-accepts an enter_plan_mode card, whichever side of the switch it lands on', async () => {
		// Switching to YOLO answers every pending confirmation — except this one. "Run it
		// without asking" must not be answered by forcing the user into a read-only posture.
		const before = sessionManager()
		const enterPending = before.requestConfirmation('call_enter', 'enter_plan_mode')
		const writePending = before.requestConfirmation('call_write', 'write_script')
		before.setAutonomyMode(AIAutonomyMode.YOLO)
		expect(await enterPending).toBe(false)
		expect(await writePending).toBe(true)
	})

	it('leaves a card kept for the user open through YOLO, before and after the switch', async () => {
		const manager = sessionManager()
		let before: boolean | undefined
		void manager
			.requestConfirmation('call_a', 'update_user_instructions', { everyPosture: true })
			.then((v) => (before = v))
		manager.setAutonomyMode(AIAutonomyMode.YOLO)
		let after: boolean | undefined
		void manager
			.requestConfirmation('call_b', 'update_user_instructions', { everyPosture: true })
			.then((v) => (after = v))
		await Promise.resolve()
		expect(before).toBeUndefined()
		expect(after).toBeUndefined()
		manager.handleToolConfirmation('call_a', true)
		manager.handleToolConfirmation('call_b', false)
		await Promise.resolve()
		expect(before).toBe(true)
		expect(after).toBe(false)
	})

	it('declines an enter_plan_mode that arrives after the switch to YOLO', async () => {
		// The tool set is snapshotted per iteration, so a call can still arrive once the user
		// has moved to YOLO. Driven through processToolCall rather than requestConfirmation
		// directly: an auto-accepting posture skips the confirmation wait entirely, so asserting
		// against the wait would pass on a build that never reaches it.
		const { processToolCall } = await import('./shared')
		const manager = sessionManager(AIAutonomyMode.YOLO)

		const result = await processToolCall({
			tools: [manager.planMode.enterTool] as any,
			toolCall: {
				id: 'call_enter',
				type: 'function',
				function: { name: 'enter_plan_mode', arguments: JSON.stringify({ reason: 'research' }) }
			} as any,
			helpers: {},
			workspace: 'test-workspace',
			toolCallbacks: {
				setToolStatus: vi.fn(),
				removeToolStatus: vi.fn(),
				requestConfirmation: manager.requestConfirmation,
				shouldAutoAcceptToolConfirmations: manager.shouldAutoAcceptTool
			} as any
		})

		expect(result.content).toBe(PLAN_MODE_MESSAGES.enterDeclined)
		expect(manager.autonomyMode).toBe(AIAutonomyMode.YOLO)
		expect(manager.planModeActive).toBe(false)
	})

	it('answers a pending plan card the way the picker was moved', async () => {
		const entering = sessionManager()
		const enterPending = entering.requestConfirmation('call_enter', 'enter_plan_mode')
		entering.setWorkMode(AIWorkMode.PLAN)
		expect(await enterPending).toBe(true)

		// Leaving plan mode any other way is not a sign-off on the plan on the card.
		const leaving = sessionManager()
		leaving.setWorkMode(AIWorkMode.PLAN)
		const exitPending = leaving.requestConfirmation('call_exit', 'exit_plan_mode')
		leaving.setWorkMode(AIWorkMode.BUILD)
		expect(await exitPending).toBe(false)

		// Building under YOLO does mean "run it".
		const yolo = sessionManager(AIAutonomyMode.YOLO)
		yolo.setWorkMode(AIWorkMode.PLAN)
		const yoloPending = yolo.requestConfirmation('call_exit', 'exit_plan_mode')
		yolo.setWorkMode(AIWorkMode.BUILD)
		expect(await yoloPending).toBe(true)
	})

	it('waits for the user on a plan card while planning under YOLO', async () => {
		// YOLO is the posture an approved plan is carried out in; the approval itself is not its
		// to give, or a plan no card ever showed would be run.
		const manager = sessionManager()
		manager.setWorkMode(AIWorkMode.PLAN)
		manager.setAutonomyMode(AIAutonomyMode.YOLO)
		let settled = false
		void manager.requestConfirmation('call_exit', 'exit_plan_mode').then(() => (settled = true))
		await Promise.resolve()
		expect(settled).toBe(false)
		expect(manager.planMode.tools.map((t) => t.def.function.name)).toEqual(['exit_plan_mode'])
	})

	// The call was made with Build's tools; approving its card after the switch to Use must not
	// run the write the session no longer ships.
	it('does not run a write approved after the session switched to Use', async () => {
		const { processToolCall } = await import('./shared')
		const manager = sessionManager()
		await manager.refreshSessionAccess()
		manager.configureGlobalMode()
		const write = manager.availableTools.find((t) => t.def.function.name === 'write_script')!
		const fn = vi.fn(async () => 'written')
		let asked = false
		const result = processToolCall({
			tools: [{ ...write, fn, requiresConfirmation: true }] as any,
			toolCall: {
				id: 'call_write',
				type: 'function',
				function: { name: 'write_script', arguments: '{}' }
			} as any,
			helpers: {},
			workspace: 'test-workspace',
			toolCallbacks: {
				setToolStatus: vi.fn(),
				removeToolStatus: vi.fn(),
				requestConfirmation: (id: string, name?: string) => {
					asked = true
					return manager.requestConfirmation(id, name)
				},
				shouldAutoAcceptToolConfirmations: manager.shouldAutoAcceptTool,
				isToolWithdrawn: manager.isToolWithdrawn
			} as any
		})
		await vi.waitFor(() => expect(asked).toBe(true))

		manager.setWorkMode(AIWorkMode.USE)
		manager.handleToolConfirmation('call_write', true)

		expect((await result).content).toBe(USE_MODE_WITHDRAWN.result)
		expect(fn).not.toHaveBeenCalled()
	})
})

describe('AIChatManager persisted autonomy default', () => {
	// Mirrors the private storage keys in AIChatManager.svelte.ts, namespaced by
	// the logged-in user's email (see userScopedStorage).
	const AUTONOMY_KEY = `ai-chat-autonomy-mode::${TEST_EMAIL}`
	const LEGACY_YOLO_KEY = `ai-chat-yolo-mode::${TEST_EMAIL}`

	beforeEach(() => {
		localStorage.clear()
		vi.clearAllMocks()
	})

	it('defaults to auto-accept edits when no preference is stored', () => {
		expect(new AIChatManager().autonomyMode).toBe(AIAutonomyMode.ACCEPT_EDIT)
	})

	it('maps the legacy auto-accept-tool-confirmations flag to YOLO', () => {
		localStorage.setItem(LEGACY_YOLO_KEY, 'true')
		expect(new AIChatManager().autonomyMode).toBe(AIAutonomyMode.YOLO)
	})

	it('restores an explicitly persisted autonomy mode', () => {
		localStorage.setItem(AUTONOMY_KEY, AIAutonomyMode.DEFAULT)
		expect(new AIChatManager().autonomyMode).toBe(AIAutonomyMode.DEFAULT)
	})
})

describe('AIChatManager user questions', () => {
	// The composer holds the only copy of a typed answer and clears it on a true,
	// so a card whose resolver is gone (restored from history, its promise left
	// with the old page) must report the answer as undelivered.
	it('reports whether the answer reached a waiting resolver', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'tool',
				tool_call_id: 'call_ask',
				content: 'asking',
				isLoading: true,
				userQuestion: { question: 'Pick one', choices: ['a', 'b'] }
			}
		]

		expect(manager.handleUserQuestionAnswer('call_ask', ['a'])).toBe(false)

		const answered = manager.requestUserQuestion('call_ask', {
			question: 'Pick one',
			choices: ['a', 'b']
		})
		expect(manager.handleUserQuestionAnswer('call_ask', ['a'])).toBe(true)
		return expect(answered).resolves.toEqual(['a'])
	})
})

function pick(content: string, line = 1) {
	return createCodeSelection(
		{ kind: 'script', path: 'f/a/b' },
		{ content, startLine: line, endLine: line, lang: 'bun' }
	)
}

function element(selector: string) {
	return createAppDomSelectorElement({ selector, appPath: 'f/app', tagName: 'div' })
}

describe('AIChatManager queued messages', () => {
	const model = { provider: 'openai', model: 'gpt-4o' }

	// The turn-outcome handling rolls back turns with no usable output, so a
	// "successful" send must produce a reply to take the clean-commit path
	// (which is what gates the queued-message auto-send).
	const replyWith = (reply: string) =>
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: reply }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

	beforeEach(() => {
		localStorage.clear()
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// The real composer reports whether it took the restore (an occupied one declines);
	// default to an empty composer, which always takes it.
	function createInputMock() {
		return {
			prependText: vi.fn().mockReturnValue(false),
			restoreInstructions: vi.fn().mockReturnValue(true),
			focusInput: vi.fn()
		}
	}

	function createManager(input?: ReturnType<typeof createInputMock>) {
		const manager = new AIChatManager()
		manager.mode = AIMode.NAVIGATOR
		if (input) {
			manager.setAiChatInput(input as unknown as Parameters<typeof manager.setAiChatInput>[0])
		}
		return manager
	}

	it('queues a single trimmed message and ignores blank input', () => {
		const manager = createManager()
		manager.queueMessage('  first  ')
		manager.queueMessage('   ')
		expect(manager.queuedMessage).toBe('first')
	})

	it('appends additional lines to the single queued message', () => {
		const manager = createManager()
		manager.queueMessage('first line')
		manager.queueMessage('second line')
		expect(manager.queuedMessage).toBe('first line\nsecond line')
	})

	it('dequeues the message and restores it into the input', () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.queuedMessage = 'line one\nline two'

		manager.dequeueMessage()

		expect(manager.queuedMessage).toBe('')
		expect(input.prependText).toHaveBeenCalledWith('line one\nline two', [], [])
	})

	// Taken into the running turn, the message must not go out again as the next turn, and
	// its bubble must point at its place in the stored history (editing it rewinds there).
	it('sends a message marked to go without stopping into the running turn, once', async () => {
		let taken: unknown
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			manager.queueMessage('use Postgres instead')
			manager.sendQueuedMidTurn()
			config.addedMessages.push(
				{
					role: 'assistant',
					content: '',
					tool_calls: [{ id: 'call_1', type: 'function', function: { name: 'x', arguments: '{}' } }]
				},
				{ role: 'tool', tool_call_id: 'call_1', content: 'ok' }
			)
			taken = config.takeMidTurnMessage()
			config.addedMessages.push(taken, { role: 'assistant', content: 'done' })
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})
		const manager = createManager(createInputMock())

		await manager.sendRequest({ instructions: 'build it' })

		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		expect(manager.queuedMessage).toBe('')
		expect(JSON.stringify(taken)).toContain('use Postgres instead')
		const bubble = manager.displayMessages.find(
			(m) => m.role === 'user' && m.content === 'use Postgres instead'
		) as { index: number } | undefined
		expect(manager.messages[bubble!.index]).toEqual(taken)
	})

	// A failed turn keeps the queue; its mark must not carry the message into the next turn.
	it('drops the mark of a turn that fails, keeping the message queued', async () => {
		const manager = createManager(createInputMock())
		mocks.runChatLoop.mockImplementationOnce(async () => {
			manager.queueMessage('use Postgres instead')
			manager.sendQueuedMidTurn()
			throw new Error('provider down')
		})
		let taken: unknown = 'not called'
		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			config.addedMessages.push(
				{
					role: 'assistant',
					content: '',
					tool_calls: [{ id: 'call_1', type: 'function', function: { name: 'x', arguments: '{}' } }]
				},
				{ role: 'tool', tool_call_id: 'call_1', content: 'ok' }
			)
			taken = config.takeMidTurnMessage()
			throw new Error('provider down')
		})

		await manager.sendRequest({ instructions: 'build it' })
		expect(manager.queuedMessage).toBe('use Postgres instead')
		expect(manager.queuedSendsMidTurn).toBe(false)

		await manager.sendRequest({ instructions: 'try again' })
		expect(taken).toBeUndefined()
		expect(manager.queuedMessage).toBe('use Postgres instead')
	})

	it('holds a marked message after the user rejects a tool call, sending it after the turn', async () => {
		const manager = createManager(createInputMock())
		let taken: unknown = 'not called'
		let markedAfter: boolean | undefined
		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			config.addedMessages.push(
				{
					role: 'assistant',
					content: '',
					tool_calls: [{ id: 'call_1', type: 'function', function: { name: 'x', arguments: '{}' } }]
				},
				{ role: 'tool', tool_call_id: 'call_1', content: 'Tool execution was cancelled by user' }
			)
			manager.applyToolStatus('call_1', { declinedByUser: true })
			manager.queueMessage('also tell me the capital of Peru')
			manager.sendQueuedMidTurn()
			taken = config.takeMidTurnMessage()
			markedAfter = manager.queuedSendsMidTurn
			return { addedMessages: config.addedMessages }
		})
		replyWith('Lima')

		await manager.sendRequest({ instructions: 'deploy it' })
		expect(taken).toBeUndefined()
		expect(markedAfter).toBe(false)
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(2)
		expect(
			manager.displayMessages.some(
				(m) => m.role === 'user' && m.content === 'also tell me the capital of Peru'
			)
		).toBe(true)
	})

	const img = (n: string): AttachedImage => ({
		dataUrl: `data:image/png;base64,${n}`,
		mediaType: 'image/png',
		name: n
	})

	it('carries queued images through to the auto-send', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL // sendRequest only assembles images in GLOBAL
		manager.queueMessage('look at this', [img('a')])

		await manager.sendRequest({ instructions: 'first' })

		// The auto-sent turn must carry the whole submitted message — queueing must
		// not send the text alone and drop its images.
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(2)
		const autoSent = manager.displayMessages.find(
			(m) => m.role === 'user' && m.content === 'look at this'
		)
		expect(autoSent && 'images' in autoSent ? autoSent.images : undefined).toEqual([img('a')])
		expect(manager.queuedImages).toEqual([])
	})

	it('does not mark a queued image for a model that cannot read it', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'groq', model: 'llama-3.3-70b-versatile' })
		let marked: boolean | undefined
		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			manager.queueMessage('what is in it', [img('a')])
			manager.sendQueuedMidTurn()
			marked = manager.queuedSendsMidTurn
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages.push(message)
			return { addedMessages: [message] }
		})
		replyWith('ok')

		await manager.sendRequest({ instructions: 'work' })
		expect(marked).toBe(false)
	})

	// Attaching is refused on a text-only model, but the model can be switched
	// after attaching (or a screenshot buffered), and sending the image then fails
	// the whole turn. The send path re-checks rather than trusting the attach gate.
	it('drops images when the model in use cannot read them', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		// a real bundled default, so this exercises the actual gate rather than a mock
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'groq', model: 'llama-3.3-70b-versatile' })

		await manager.sendRequest({ instructions: 'look', images: [img('a')] })

		const bubble = manager.displayMessages.find((m) => m.role === 'user')
		expect(bubble && 'images' in bubble ? bubble.images : undefined).toBeUndefined()
		expect(mocks.sendUserToast).toHaveBeenCalledWith(
			expect.stringContaining("can't read images"),
			true
		)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// displayMessages hold a 384px transcript copy; retrying must resend the
	// model's own 1568px image, not a thumbnail of its previous input.
	it('resends the model-resolution image on retry, not the transcript thumbnail', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.messages = [
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'look' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,FULLRES' } }
				] as any
			},
			{ role: 'assistant', content: 'bad answer' }
		]
		manager.displayMessages = [
			{
				role: 'user',
				content: 'look',
				index: 0,
				images: [{ dataUrl: 'data:image/png;base64,THUMB', mediaType: 'image/png' }]
			},
			{ role: 'assistant', content: 'bad answer' }
		]

		manager.restartGeneration(0)
		await vi.waitFor(() => expect(mocks.runChatLoop).toHaveBeenCalled())

		const resent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		const urls = (resent.content as any[])
			.filter((p) => p.type === 'image_url')
			.map((p) => p.image_url.url)
		expect(urls).toEqual(['data:image/png;base64,FULLRES'])
	})

	it('an edit resends the edited context, a bare retry the original', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const cm = manager.contextManager
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		const chipA = cm.getSelectedContext()[0]
		cm.setSelectedDomElement({ selector: 'div.b', appPath: 'f/app', tagName: 'div' })
		const chipB = cm.getSelectedContext()[0]
		cm.clearSelectedDomElements()

		const seed = () => {
			manager.displayMessages = [
				{ role: 'user', content: 'style it', index: 0, contextElements: [chipA] },
				{ role: 'assistant', content: 'ok' }
			]
			manager.messages = [
				{ role: 'user', content: 'style it' },
				{ role: 'assistant', content: 'ok' }
			]
		}
		const sentChipSelectors = () =>
			(manager.displayMessages.find((m) => m.role === 'user')?.contextElements ?? [])
				.filter((c) => c.type === 'app_dom_selector')
				.map((c) => c.selector)

		// Edit swapped the chip A → B in the edit box: the resend carries B, not A.
		seed()
		manager.restartGeneration(0, 'style it', undefined, undefined, [chipB])
		await vi.waitFor(() => expect(sentChipSelectors()).toEqual(['div.b']))

		// A bare retry passes no edited context and falls back to the original A.
		seed()
		manager.restartGeneration(0)
		await vi.waitFor(() => expect(sentChipSelectors()).toEqual(['div.a']))

		// An edit/retry replays context that was consumed on its original send, so it
		// must not touch the composer's own live selection — even when it holds the
		// very same chip.
		seed()
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		manager.restartGeneration(0)
		await vi.waitFor(() => expect(sentChipSelectors()).toEqual(['div.a']))
		expect(
			cm
				.getSelectedContext()
				.filter((c) => c.type === 'app_dom_selector')
				.map((c) => c.selector)
		).toEqual(['div.a'])

		// Nor when the message was stored without context.
		seed()
		delete (manager.displayMessages[0] as any).contextElements
		manager.restartGeneration(0)
		await vi.waitFor(() => expect(manager.displayMessages[0]).toHaveProperty('contextElements'))
		expect(sentChipSelectors()).toEqual([])
		expect(cm.getSelectedContext()).toEqual([chipA])
	})

	// The loop, not the send, owns the vision strip: it re-applies it per iteration
	// for whatever model that iteration runs on, so a mid-loop switch in either
	// direction sees the right view. A copy stripped at send time could never be
	// un-stripped when the user switches text-only → vision during the turn.
	it('passes the full history to the loop even on a text-only model', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.messages = [
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'earlier turn' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,OLD' } }
				] as any
			},
			{ role: 'assistant', content: 'ok' }
		]
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'groq', model: 'llama-3.3-70b-versatile' })

		await manager.sendRequest({ instructions: 'plain text follow-up' })

		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		const anyImage = sent.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(anyImage).toBe(true)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	it('starts a new chat rather than send a conversation held in another workspace', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.displayMessages = [
			{ role: 'user', content: 'earlier turn', index: 0, workspace: 'other' },
			{ role: 'assistant', content: 'ok' }
		]
		manager.messages = [
			{ role: 'user', content: 'earlier turn' },
			{ role: 'assistant', content: 'ok' }
		]

		await manager.sendRequest({ instructions: 'follow-up' })

		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(JSON.stringify(sent)).not.toContain('earlier turn')
		expect(manager.displayMessages.find((m) => m.role === 'user')).toMatchObject({
			content: 'follow-up',
			workspace: mocks.workspace
		})
	})

	// Empty instructions are a valid image-only send; they must override, not
	// keep, text a failed or cancelled earlier turn left in this.instructions.
	it('does not attach stale instructions to an image-only send', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.instructions = 'text from a failed earlier turn'

		await manager.sendRequest({ instructions: '', images: [img('a')] })

		const sent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		const text = Array.isArray(sent.content)
			? sent.content
					.filter((p: any) => p.type === 'text')
					.map((p: any) => p.text)
					.join('\n')
			: sent.content
		expect(text).not.toContain('text from a failed earlier turn')
	})

	// The failing request may have used the model selected at send time, not the
	// currently selected one — a mid-flight switch must not stop its id being
	// excluded from the rejection match.
	it('does not strip images when the error echoes the send-time model after a mid-flight switch', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.tryGetCurrentModel.mockReturnValue({
			provider: 'openrouter',
			model: 'meta-llama/llama-3.2-90b-vision-instruct'
		})
		mocks.runChatLoop.mockImplementation(async () => {
			// the user switches models while the request is in flight...
			mocks.tryGetCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
			// ...and the in-flight model fails with an unrelated error echoing its id
			throw new Error('429 Rate limit reached for meta-llama/llama-3.2-90b-vision-instruct')
		})

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(true)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// Queuing clears the composer, so its own counter resets; the cap has to hold
	// on the queue or repeated sends stack an unbounded batch into one message.
	it('caps images accumulated across repeated queued sends', () => {
		const manager = createManager()
		for (let i = 0; i < 4; i++) {
			manager.queueMessage(`msg ${i}`, [img(`a${i}`), img(`b${i}`), img(`c${i}`)])
		}
		expect(manager.queuedImages.length).toBe(8)
	})

	// A rejected image stays in history, so every later turn resends it and fails
	// the same way — the conversation wedges with no way out but editing or /clear.
	it('removes the image from history when the provider rejects it', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.runChatLoop.mockImplementation(async () => {
			throw new Error('400 Invalid image content')
		})

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(false)
		// the prompt itself survives, so a follow-up still has the text as context
		expect(manager.messages.length).toBeGreaterThan(0)
		expect(mocks.sendUserToast).toHaveBeenCalledWith(
			expect.stringContaining('could not read the attached image'),
			true
		)
	})

	// An unrelated failure must not strip a perfectly good image.
	it('keeps the image when the failure is unrelated', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.runChatLoop.mockImplementation(async () => {
			throw new Error('429 rate limit exceeded')
		})

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(true)
	})

	// Vision model ids often contain the rejection subject words themselves, and
	// providers echo the id in unrelated errors. A rate limit must not read as an
	// image rejection just because the model is called "...-vision-instruct" —
	// the strip it would trigger is permanent (retry refuses the transcript copy).
	it('keeps the image when a transient error merely echoes a vision model id', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.tryGetCurrentModel.mockReturnValue({
			provider: 'openrouter',
			model: 'meta-llama/llama-3.2-90b-vision-instruct'
		})
		mocks.runChatLoop.mockImplementation(async () => {
			throw new Error('429 Rate limit reached for model meta-llama/llama-3.2-90b-vision-instruct')
		})

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(true)
	})

	// The refused image is not always this turn's attachment: an unlisted
	// text-only model receives the full history, so a screenshot follow-up or an
	// earlier upload can be the part it chokes on. Without the strip, every later
	// send resubmits it and fails identically — a wedge with no self-correction.
	it('removes historical images from history when the provider rejects them on a text turn', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		// e.g. a take_screenshot follow-up from an earlier turn
		manager.messages = [
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'Screenshot of the app preview:' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,SHOT' } }
				] as any
			},
			{ role: 'assistant', content: 'looks good' }
		]
		mocks.runChatLoop.mockImplementation(async () => {
			throw new Error('400 this model does not support image input')
		})

		await manager.sendRequest({ instructions: 'plain text follow-up' })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(false)
		expect(mocks.sendUserToast).toHaveBeenCalledWith(
			expect.stringContaining('could not read the attached image'),
			true
		)
	})

	// The rejection fallback strips the image from history but leaves the bubble's
	// thumbnail. Retry must not resurrect it, or the retried turn fails identically
	// and the conversation is wedged after all.
	it('does not resend an image the fallback already stripped', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		// post-rejection shape: history stripped to text, transcript still shows it
		manager.messages = [{ role: 'user', content: 'look at this\n[image omitted]' }]
		manager.displayMessages = [
			{ role: 'user', content: 'look at this', index: 0, images: [img('thumb')] }
		]

		manager.restartGeneration(0)
		await vi.waitFor(() => expect(mocks.runChatLoop).toHaveBeenCalled())

		const resent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		const hasImage =
			Array.isArray(resent.content) && resent.content.some((p: any) => p.type === 'image_url')
		expect(hasImage).toBe(false)
	})

	// The wire format has no filename; a retried/edited image must recover it
	// from the bubble's entry — an unnamed resend would downgrade an image-only
	// chat's filename-derived history title to the generic fallback.
	it('storedImages recovers attachment names from the transcript bubble', () => {
		const manager = createManager()
		manager.messages = [
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'look' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,FULL' } }
				] as any
			}
		]
		manager.displayMessages = [
			{
				role: 'user',
				content: 'look',
				index: 0,
				images: [
					{ dataUrl: 'data:image/png;base64,FULL', mediaType: 'image/png', name: 'mockup.png' }
				]
			} as any
		]

		expect(manager.storedImages(0)).toEqual([
			{ dataUrl: 'data:image/png;base64,FULL', mediaType: 'image/png', name: 'mockup.png' }
		])
	})

	// Drop-oldest removes the API counterpart but the transcript keeps the bubble.
	// Its restart index must not alias to a surviving message, or retrying/editing
	// the dropped prompt would silently attach that other turn's images.
	it("does not serve another turn's images for a message dropped by drop-oldest compaction", () => {
		const manager = createManager()
		manager.messages = [
			{ role: 'user', content: 'old prompt' },
			{ role: 'assistant', content: 'old answer' },
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'new prompt' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,NEW' } }
				] as any
			},
			{ role: 'assistant', content: 'new answer' }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'old prompt', index: 0 },
			{ role: 'assistant', content: 'old answer' },
			{ role: 'user', content: 'new prompt', index: 2, images: [img('thumb')] },
			{ role: 'assistant', content: 'new answer' }
		]

		// frees the first turn (user + assistant), keeps the image-bearing one
		manager.compactOldestMessages(1)

		expect(manager.messages.length).toBe(2)
		// the dropped message resolves no images...
		expect(manager.storedImages(0)).toBeUndefined()
		// ...while the surviving one still resolves its own
		expect(manager.storedImages(3)?.[0]?.dataUrl).toBe('data:image/png;base64,NEW')
	})

	// Enter with an image but no text must send, not silently discard the image
	// (the input clears itself optimistically, so a bail on empty text loses it).
	it('sends an image-only message in GLOBAL mode', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL

		await manager.sendRequest({ instructions: '', images: [img('a')] })

		expect(mocks.runChatLoop).toHaveBeenCalled()
		const sent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		const hasImage =
			Array.isArray(sent.content) && sent.content.some((p: any) => p.type === 'image_url')
		expect(hasImage).toBe(true)
	})

	// A text-free GLOBAL send carrying context chips is a real turn — the
	// transcript renders just the chips (no bubble), and the model-facing text
	// carries an explicit marker instead of a dangling INSTRUCTIONS header the
	// model would echo back.
	it('sends a context-only GLOBAL draft as a turn with an empty-message marker', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL

		await manager.sendRequest({
			instructions: '',
			contextOverride: [{ type: 'code', content: 'x', title: 'snippet', lang: 'bun' }]
		})

		expect(mocks.runChatLoop).toHaveBeenCalled()
		const sent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		expect(sent.content).toContain('(the user sent an empty message)')
		// The stored message keeps what the user typed — nothing — so the
		// transcript renders chips only, and edit/retry restores an empty draft.
		expect(manager.displayMessages.find((m) => m.role === 'user')?.content).toBe('')
	})

	// With nothing riding the draft at all — no text, images, or context — the
	// send is dropped in every mode; a bare accidental Enter must not burn a turn.
	it('ignores an empty send with no context in GLOBAL mode', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL

		await manager.sendRequest({ instructions: '' })

		expect(mocks.runChatLoop).not.toHaveBeenCalled()
	})

	// A context-only draft queued mid-stream must be retained — the queue guard
	// previously dropped anything with no text and no images, silently eating
	// the draft the idle path would have sent.
	it('queues a context-only draft while streaming', () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const a = { type: 'code' as const, content: 'x', title: 'snippet', lang: 'bun' as const }
		const b = { type: 'code' as const, content: 'y', title: 'other', lang: 'bun' as const }

		manager.queueMessage('', [], [a])
		// A second queued prompt pins its own selection; the union must keep the
		// earlier prompt's chip and not duplicate re-selected ones.
		manager.queueMessage('', [], [b, a])

		expect(manager.queuedContext).toEqual([a, b])
		// A fully empty queue attempt still leaves nothing behind.
		manager.dequeueMessage()
		manager.queueMessage('', [], [])
		expect(manager.queuedContext).toBeUndefined()
	})

	it('still ignores an empty send outside GLOBAL mode', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.NAVIGATOR

		await manager.sendRequest({ instructions: '' })

		expect(mocks.runChatLoop).not.toHaveBeenCalled()
	})

	// With no text, dropping the images leaves nothing to send — they must go back
	// to the composer (which already cleared itself optimistically), not vanish.
	it('restores the images when an image-only send meets a text-only model', async () => {
		replyWith('done')
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		mocks.tryGetCurrentModel.mockReturnValue({
			provider: 'groq',
			model: 'llama-3.3-70b-versatile'
		})

		await manager.sendRequest({ instructions: '', images: [img('a')] })

		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(input.prependText).toHaveBeenCalledWith('', [img('a')], [])
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// A refused queued draft is the caller's to restore (it re-queues on false) —
	// a composer restore on top would leave the same attachment in both places.
	it('does not double-restore a queued image-only draft refused by a text-only model', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		mocks.tryGetCurrentModel.mockReturnValue({
			provider: 'groq',
			model: 'llama-3.3-70b-versatile'
		})

		const accepted = await manager.sendRequest({
			instructions: '',
			images: [img('a')],
			queued: true
		})

		expect(accepted).toBe(false)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(input.prependText).not.toHaveBeenCalled()
		expect(input.restoreInstructions).not.toHaveBeenCalled()
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// A→B→C: the loop can run an iteration on a model that is neither the
	// send-time one (A) nor the currently-selected one (C) by the time the
	// failure is classified. The failing iteration's id (B) must be excluded
	// from the rejection match too.
	it('does not strip images when the error echoes an intermediate model (A→B→C)', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const a = { provider: 'openai', model: 'gpt-4o' }
		const b = { provider: 'openrouter', model: 'meta-llama/llama-3.2-90b-vision-instruct' }
		const c = { provider: 'anthropic', model: 'claude-sonnet-4-6' }
		mocks.getCurrentModel.mockReturnValue(a)
		mocks.tryGetCurrentModel.mockReturnValue(a)
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			// an iteration starts on B...
			await config.onBeforeIteration?.(b)
			// ...the user switches to C while B's request is in flight...
			mocks.getCurrentModel.mockReturnValue(c)
			mocks.tryGetCurrentModel.mockReturnValue(c)
			// ...and B fails with an unrelated error echoing its id
			throw new Error('429 Rate limit reached for meta-llama/llama-3.2-90b-vision-instruct')
		})

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(true)
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// The Responses converter sends images as input_image parts, and '_' is a
	// word character — the whole-word regex must still catch that spelling.
	it('recovers when the provider rejects the input_image content part', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.runChatLoop.mockRejectedValue(
			new Error("400 Invalid value: content part type 'input_image' is not supported")
		)

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(false)
	})

	// The composer stays mounted across a mode switch, so chips attached in
	// GLOBAL can ride a send in any mode — they must be restored, not dropped.
	it('refuses and restores an image-bearing send outside GLOBAL mode', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.NAVIGATOR

		const pending = manager.sendRequest({ instructions: 'find it', images: [img('a')] })
		// The composer clears itself synchronously right after calling sendRequest:
		// a restore issued before that point would be wiped by the clear.
		expect(input.restoreInstructions).not.toHaveBeenCalled()
		const accepted = await pending

		expect(accepted).toBe(false)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(input.restoreInstructions).toHaveBeenCalledWith('find it', [], [img('a')], [])
	})

	// A refused queued draft is the caller's to restore (it re-queues on false) —
	// a composer restore on top would duplicate it.
	it('does not double-restore a queued image draft refused outside GLOBAL mode', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.NAVIGATOR

		const accepted = await manager.sendRequest({
			instructions: 'queued one',
			images: [img('a')],
			queued: true
		})

		expect(accepted).toBe(false)
		expect(input.restoreInstructions).not.toHaveBeenCalled()
		expect(input.prependText).not.toHaveBeenCalled()
	})

	// "provisioning"/"provisioned" contain the word "vision" — a transient
	// capacity error must not be classified as an image rejection.
	it('does not strip images on a provisioning error', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		mocks.runChatLoop.mockRejectedValue(
			new Error('503 model provisioning failed, please retry later')
		)

		await manager.sendRequest({ instructions: 'look at this', images: [img('a')] })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(true)
	})

	// A turn can start on a known text-only model (send-time flag says "no images
	// go out") and switch mid-loop to an UNLISTED blind model whose iteration does
	// carry the history's images. When that model rejects them, recovery must fire
	// — the send-time flag alone would skip it and wedge every later send.
	it('recovers when a turn starts text-only but an unlisted blind model rejects mid-loop', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.messages = [
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'earlier' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,OLD' } }
				] as any
			},
			{ role: 'assistant', content: 'ok' }
		]
		const knownBlind = { provider: 'groq', model: 'llama-3.3-70b-versatile' }
		const unlistedBlind = { provider: 'customai', model: 'my-internal-llm' }
		mocks.getCurrentModel.mockReturnValue(knownBlind)
		mocks.tryGetCurrentModel.mockReturnValue(knownBlind)
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			// mid-loop switch to a model the deny-list doesn't know...
			mocks.getCurrentModel.mockReturnValue(unlistedBlind)
			mocks.tryGetCurrentModel.mockReturnValue(unlistedBlind)
			await config.onBeforeIteration?.(unlistedBlind)
			// ...its request carries the images and the provider rejects them
			throw new Error('400 this model does not support image input')
		})

		await manager.sendRequest({ instructions: 'plain follow-up' })

		const stillThere = manager.messages.some(
			(m: any) => Array.isArray(m.content) && m.content.some((p: any) => p.type === 'image_url')
		)
		expect(stillThere).toBe(false)
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
	})

	// Images evicted from requests by the byte bound must not keep their full
	// data URLs in stored history: provider-reported usage excludes them, so
	// compaction would never prune them and every save re-clones the payload.
	// The bubble and the API message must share the exact same data URL — the
	// history's blob store dedups them to a single record on save, so a
	// transcript-side copy (e.g. a downscale) would double the stored bytes.
	it('sends and displays the same image copy', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL

		await manager.sendRequest({ instructions: 'look', images: [img('a')] })

		const bubble = manager.displayMessages.find((m) => m.role === 'user') as any
		const sent = mocks.runChatLoop.mock.calls[0][0].messages.at(-1)
		const sentUrl = sent.content.find((p: any) => p.type === 'image_url').image_url.url
		expect(bubble.images[0].dataUrl).toBe(sentUrl)
	})

	it('queues an image-only message and restores it on dequeue', () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.queueMessage('', [img('a')])

		expect(manager.queuedMessage).toBe('')
		expect(manager.queuedImages).toEqual([img('a')])

		manager.dequeueMessage()

		expect(manager.queuedImages).toEqual([])
		expect(input.prependText).toHaveBeenCalledWith('', [img('a')], [])
	})

	it('queues a file-only message and restores it on dequeue', () => {
		const input = createInputMock()
		const manager = createManager(input)
		const file = { name: 'notes.md', content: 'hello' }
		manager.queueMessage('', [], undefined, [file])

		expect(manager.queuedMessage).toBe('')
		expect(manager.queuedFiles).toMatchObject([file])
		const queued = manager.queuedFiles

		manager.dequeueMessage()

		expect(manager.queuedFiles).toEqual([])
		expect(input.prependText).toHaveBeenCalledWith('', [], queued)
	})

	it('normalizes files aggregated into one queued message', () => {
		// Repeated submissions during a stream fold into one queued message, so the
		// queue applies the same commit normalization as the composer: identical
		// re-attaches dedupe (no wasted slot), same-name clashes get the courtesy
		// rename, distinct files survive.
		const input = createInputMock()
		const manager = createManager(input)
		manager.queueMessage('', [], undefined, [{ name: 'notes.md', content: 'alpha' }])
		manager.queueMessage('', [], undefined, [
			{ name: 'notes.md', content: 'alpha' },
			{ name: 'notes.md', content: 'bravo' }
		])

		expect(manager.queuedFiles.map((f) => f.name)).toEqual(['notes.md', 'notes (2).md'])
		expect(manager.queuedFiles.map((f) => f.content)).toEqual(['alpha', 'bravo'])
	})

	// While editing an earlier message the bottom composer and the edit box are
	// both mounted. Each enforces MAX_CONVERSATION_FILE_BYTES at attach time, so
	// each must see the other's stage or two attaches could each spend the full
	// budget and overflow the persisted transcript.
	it('counts every other live composer stage in the attachment budget', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{ role: 'user', content: 'edited', files: [{ name: 'a.md', content: 'X'.repeat(300) }] },
			{ role: 'user', content: 'kept', files: [{ name: 'b.md', content: 'Y'.repeat(500) }] }
		] as any

		// Bottom composer staged 4MB; edit box (editing message 0) staged 900KB.
		manager.setComposerStaged('main', null, 4_000_000)
		manager.setComposerStaged('edit', 0, 900_000)

		// From the bottom composer: message 0 is skipped (its editor's stage stands
		// in for it), message 1 counts, and the edit box's 900KB is visible.
		expect(manager.attachmentBytesExcluding('main')).toBe(500 + 900_000)
		// From the edit box: message 0 skipped, message 1 counts, bottom's 4MB visible.
		expect(manager.attachmentBytesExcluding('edit')).toBe(500 + 4_000_000)

		manager.clearComposerStaged('edit')
		expect(manager.attachmentBytesExcluding('main')).toBe(300 + 500)
	})

	// The edit box unmounts (dropping its stage) the instant the user submits, but
	// restartGeneration then awaits registry sync + upkeep before the resent bubble
	// lands in the transcript. During that gap the resent files must stay reserved,
	// or the bottom composer could attach into the temporary headroom and overflow.
	it('reserves resent files across the restartGeneration gap', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const fileRow = { name: 'a.md', content: 'X'.repeat(3000) }
		manager.displayMessages = [{ role: 'user', content: 'orig', files: [fileRow], index: 0 }] as any
		manager.messages = [{ role: 'user', content: 'orig' }] as any

		// refreshFolders runs inside sendRequest AFTER the edited message was sliced
		// out but BEFORE the resent bubble is installed — the one moment the gap is
		// open. The reservation must cover the resent bytes there.
		let observed: number | undefined
		vi.spyOn(manager.attachedFiles, 'refreshFolders').mockImplementation(async () => {
			observed = manager.attachmentBytesExcluding('probe')
		})

		await manager.restartGeneration(0)
		// Drain the resend turn fully (its runChatLoop resolves immediately) so no
		// async work bleeds into a later test's shared-mock call counts.
		for (let i = 0; i < 50; i++) await new Promise((r) => setTimeout(r, 0))

		expect(observed).toBe(3000)
		// Once the turn installs the bubble, the reservation is released — the
		// transcript now accounts those bytes on its own.
		expect(manager.attachmentBytesExcluding('probe')).toBe(3000)
	})

	// A normal send clears the composer's files immediately, but sendRequest awaits
	// attachment upkeep (regrant/refresh) before installing the bubble. The outgoing
	// bytes must stay reserved across that gap or a fresh drop could overflow the cap.
	it('reserves a normal send outgoing files across the preflight gap', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL

		let observed: number | undefined
		vi.spyOn(manager.attachedFiles, 'refreshFolders').mockImplementation(async () => {
			observed = manager.attachmentBytesExcluding('probe')
		})

		await manager.sendRequest({
			instructions: 'hi',
			files: [{ name: 'a.md', content: 'X'.repeat(2500) }]
		})
		for (let i = 0; i < 50; i++) await new Promise((r) => setTimeout(r, 0))

		// Reserved during upkeep (before the bubble lands), then accounted by the
		// installed transcript once the reservation is released.
		expect(observed).toBe(2500)
		expect(manager.attachmentBytesExcluding('probe')).toBe(2500)
	})

	// A local command (/clear, /compact) consumes the send and returns before a
	// bubble installs, so an edit resolved to one must not strand its reservation.
	it('releases the resend reservation when an edit resolves to a local command', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		vi.spyOn(manager, 'compactManually').mockResolvedValue()
		const fileRow = { name: 'a.md', content: 'X'.repeat(2000) }
		manager.displayMessages = [{ role: 'user', content: 'orig', files: [fileRow], index: 0 }] as any
		manager.messages = [{ role: 'user', content: 'orig' }] as any

		await manager.restartGeneration(0, '/compact')
		for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0))

		// No stranded reservation: the abandoned resend charges nothing.
		expect(manager.attachmentBytesExcluding('probe')).toBe(0)
	})

	// The reservation is keyed per resend, so a normal (or concurrent) send that
	// carries no token must never release a resend reservation it doesn't own.
	it('a normal send does not release another send resend reservation', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		// An in-flight resend owns this reservation.
		manager.setComposerStaged('resend:other', null, 4000)

		// A normal send that bails early (empty draft) carries no reservation key.
		await manager.sendRequest({ instructions: '   ' })

		expect(manager.attachmentBytesExcluding('probe')).toBe(4000)
	})

	// Drop-oldest compaction (summary fallback) removes API messages without a
	// summary, so a folded message's `## ATTACHED FILES` reference no longer reaches
	// the model. Its file (index < 0) must be advertised through the roster instead.
	it('flags message files whose referencing message was dropped by compaction', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{ role: 'user', content: 'a', index: -1, files: [{ name: 'dropped.md', content: 'x' }] },
			{ role: 'user', content: 'b', index: 0, files: [{ name: 'live.md', content: 'y' }] },
			// Referenced by BOTH a dropped and a surviving message → still visible, not orphaned.
			{ role: 'user', content: 'c', index: -1, files: [{ name: 'shared.md', content: 'z' }] },
			{ role: 'user', content: 'd', index: 1, files: [{ name: 'shared.md', content: 'z' }] }
		] as any

		expect([...manager.orphanedMessageFileIds()]).toEqual(['dropped.md'])
	})

	// A summary carries its folded files' reference on its own API message; if a
	// later drop-oldest (summary fallback) removes that message, the reference is
	// gone and the files must move to the roster like any other orphan.
	it('orphans summary-carried files when drop-oldest removes the summary', () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'summary api message' },
			{ role: 'user', content: 'tail' }
		] as any
		manager.displayMessages = [
			{ role: 'summary', content: 's', index: 0, files: [{ name: 'folded.md', content: 'x' }] },
			{ role: 'user', content: 'tail', index: 1 }
		] as any

		// Summary API message present → its files are still referenced.
		expect([...manager.orphanedMessageFileIds()]).toEqual([])

		// Drop-oldest removes the summary's API message and re-bases indices.
		manager.compactOldestMessages(1)

		expect([...manager.orphanedMessageFileIds()]).toEqual(['folded.md'])
	})

	it('a stale restart index fails before touching the transcript or the budget', async () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{
				role: 'user',
				content: 'old',
				index: 5,
				files: [{ name: 'a.md', content: 'X'.repeat(100) }]
			},
			{ role: 'assistant', content: 'reply' }
		] as any
		manager.messages = [{ role: 'user', content: 'old' }] as any // index 5 is stale

		await expect(manager.restartGeneration(0)).rejects.toThrow(
			'No actual user message found to restart from'
		)
		// Nothing was mutated and no resend reservation lingers: the budget still
		// counts only the transcript's 100 bytes.
		expect(manager.displayMessages).toHaveLength(2)
		expect(manager.messages).toHaveLength(1)
		expect(manager.attachmentBytesExcluding('probe')).toBe(100)
	})

	// An edit is not committed until send, so cancelling it returns the message's
	// persisted attachments. Charging only the (possibly emptied) edit stage would
	// hand the bottom composer headroom that vanishes on cancel — remove the files
	// in the editor, fill the bottom draft, cancel, and the transcript overflows.
	it('charges an edited message at its persisted size until the edit commits', () => {
		const manager = new AIChatManager()
		manager.displayMessages = [
			{ role: 'user', content: 'big', files: [{ name: 'a.md', content: 'X'.repeat(4000) }] }
		] as any

		// Edit box mounted on message 0 with its attachment removed (stage 0):
		// the bottom composer must still see the 4000 persisted bytes.
		manager.setComposerStaged('edit', 0, 0)
		expect(manager.attachmentBytesExcluding('main')).toBe(4000)

		// Once the editor stages more than the original, the larger figure wins.
		manager.setComposerStaged('edit', 0, 9000)
		expect(manager.attachmentBytesExcluding('main')).toBe(9000)
	})

	it('drops queued images when the conversation is switched away', async () => {
		const manager = createManager(createInputMock())
		manager.queueMessage('stale', [img('a')])

		await manager.saveAndClear()

		// images must not survive into the next conversation
		expect(manager.queuedMessage).toBe('')
		expect(manager.queuedImages).toEqual([])
	})

	it('re-queues instead of dropping when the input is unmounted', () => {
		const manager = createManager()
		manager.queuedMessage = 'keep me'

		manager.dequeueMessage()

		// no input to restore into → the message stays queued
		expect(manager.queuedMessage).toBe('keep me')
	})

	it('auto-sends the queued message on a clean completion', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'first' })

		expect(mocks.runChatLoop).toHaveBeenCalledTimes(2)
		expect(manager.queuedMessage).toBe('')
		const userMessages = manager.displayMessages
			.filter((m) => m.role === 'user')
			.map((m) => m.content)
		expect(userMessages).toEqual(['first', 'followup'])
	})

	it('keeps the queued message as a card (not flushed to input) when the turn errors', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		mocks.runChatLoop.mockRejectedValue(new Error('provider down'))

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'first' })

		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		// stays a card, nothing flushed into the input
		expect(manager.queuedMessage).toBe('followup')
		expect(input.prependText).not.toHaveBeenCalled()
	})

	it('auto-sends the queued message when the user cancels the turn (Esc/Stop)', async () => {
		const manager = createManager(createInputMock())
		// the followup turn completes cleanly...
		replyWith('done')
		// ...but the first turn is cancelled by the user
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'first' })

		// cancel sends the queued message automatically
		expect(manager.queuedMessage).toBe('')
		const userMessages = manager.displayMessages
			.filter((m) => m.role === 'user')
			.map((m) => m.content)
		expect(userMessages).toContain('followup')
	})

	it('does NOT auto-send on a programmatic cancel (e.g. save-and-clear / teardown)', async () => {
		const manager = createManager(createInputMock())
		replyWith('done')
		// the turn is aborted programmatically, not by the user pressing Esc/Stop
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			abortController.abort('saveAndClear')
			throw new Error('aborted')
		})

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'first' })

		// a non-user abort must not fire the queued message; it stays a card
		expect(manager.queuedMessage).toBe('followup')
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
	})

	it('does not restore the cancelled prompt to the input when a queued message takes over', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		replyWith('done')
		// cancel before any usable output → the rollback path
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'the long cancelled prompt' })

		// clean handoff: queued message sent, cancelled prompt NOT shoved back in
		expect(manager.queuedMessage).toBe('')
		expect(input.restoreInstructions).not.toHaveBeenCalled()
	})

	// This suite runs under the node env, so stand up the minimum document the
	// manager needs to hear the page going away. Returns the registered listeners
	// so a test can play the user leaving.
	function stubHidingPage() {
		const leavePage = new Set<() => void>()
		vi.stubGlobal('document', {
			visibilityState: 'hidden',
			addEventListener: (_: string, fn: () => void) => leavePage.add(fn),
			removeEventListener: (_: string, fn: () => void) => leavePage.delete(fn)
		})
		return leavePage
	}

	// Every checkpoint test installs a fake document; leaking one would make a
	// single failure cascade through every later test in the file.
	afterEach(() => {
		vi.unstubAllGlobals()
		vi.useRealTimers()
	})

	it('keeps re-checkpointing a streamed answer as it grows', async () => {
		vi.useFakeTimers({ shouldAdvanceTime: true })
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)
		// One poll interval, per CHECKPOINT_INTERVAL_MS in AIChatManager.
		const pastOnePoll = 2100

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// A text-only answer: nothing lands in addedMessages and no card appears,
			// so the growing reply is the only thing that can drive the poll.
			for (const text of ['the first part', 'the first part and more', 'the whole answer']) {
				manager.currentReply = text
				await vi.advanceTimersByTimeAsync(pastOnePoll)
			}
			const message = { role: 'assistant' as const, content: manager.currentReply }
			config.addedMessages.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'write me something long' })

		// A fingerprint blind to the reply would freeze at whatever the first tick
		// captured, so each tick must persist strictly more of the answer.
		const persisted = saveChat.mock.calls
			.map(([, messages]) => messages as ChatCompletionMessageParam[])
			.map((messages) => messages[messages.length - 1])
			.filter((m) => m?.role === 'assistant' && typeof m.content === 'string')
			.map((m) => String(m.content))
			.filter((c) => c.startsWith('the first part'))
		expect(persisted).toEqual(['the first part', 'the first part and more'])
	})

	it('carries a completed screenshot into a checkpoint of the batch it came from', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// take_screenshot finished and buffered its image, but the batch it belongs
			// to has another call still pending — so the loop has not yet turned the
			// buffer into a message.
			config.addedMessages.push(
				{
					role: 'assistant' as const,
					content: '',
					tool_calls: [
						{
							id: 'shot',
							type: 'function' as const,
							function: { name: 'take_screenshot', arguments: '{}' }
						},
						{
							id: 'next',
							type: 'function' as const,
							function: { name: 'do_thing', arguments: '{}' }
						}
					]
				},
				{ role: 'tool' as const, tool_call_id: 'shot', content: 'Screenshot attached below' }
			)
			config.callbacks.attachToolImage('shot', {
				image: { dataUrl: 'data:image/png;base64,iVBORw0KGgo=', name: 'shot.png' },
				caption: 'Screenshot(s) of the app preview:'
			})
			leavePage.forEach((fn) => fn())
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'look at the app' })

		const [, actual] = saveChat.mock.calls.find(
			([, messages]) => messages.length > 1
		) as unknown as [DisplayMessage[], ChatCompletionMessageParam[]]
		// Without the image the restored history announces a screenshot the model
		// cannot see, so the next turn cannot answer anything about it.
		const imageParts = actual.flatMap((m) =>
			Array.isArray(m.content) ? m.content.filter((p: any) => p.type === 'image_url') : []
		)
		expect(imageParts).toHaveLength(1)
		// And it sits after the batch that produced it, where the live path puts it.
		const imageIdx = actual.findIndex((m) => Array.isArray(m.content))
		const resultIdx = actual.findIndex((m) => m.role === 'tool' && m.tool_call_id === 'shot')
		expect(imageIdx).toBeGreaterThan(resultIdx)
	})

	it('does not repeat a preamble the parser has already pushed', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)
		const preamble = 'Let me look that up.'

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// A text-then-tool-call turn in parser order: the preamble is flushed when
			// the tool call starts, pushed when the message completes, and only then
			// do the tools run — the long window a checkpoint is most likely to land in.
			manager.currentReply = preamble
			config.callbacks.onMessageEnd()
			config.addedMessages.push(
				{ role: 'assistant' as const, content: preamble },
				{
					role: 'assistant' as const,
					content: '',
					tool_calls: [
						{ id: 't1', type: 'function' as const, function: { name: 'do_thing', arguments: '{}' } }
					]
				},
				{ role: 'tool' as const, tool_call_id: 't1', content: 'ok' }
			)
			leavePage.forEach((fn) => fn())
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'look something up' })

		const [, actual] = saveChat.mock.calls.find(
			([, messages]) => messages.length > 1
		) as unknown as [DisplayMessage[], ChatCompletionMessageParam[]]
		// Reading flushed text back would show the preamble twice on reload; the
		// transcript already holds it, so the checkpoint must take it from there.
		expect(actual.filter((m) => m.content === preamble)).toHaveLength(1)
	})

	it('checkpoints a live reply that repeats an earlier segment verbatim', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)
		const repeated = 'Let me check that.'

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// The model said the same sentence before its tool call as it is saying
			// after it — the staleness heuristic must not read the second one as a
			// duplicate of the first and drop it.
			config.addedMessages.push(
				{
					role: 'assistant' as const,
					content: repeated,
					tool_calls: [
						{ id: 't1', type: 'function' as const, function: { name: 'do_thing', arguments: '{}' } }
					]
				},
				{ role: 'tool' as const, tool_call_id: 't1', content: 'ok' }
			)
			manager.currentReply = repeated
			leavePage.forEach((fn) => fn())
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'check the thing' })

		const [display, actual] = saveChat.mock.calls.find(
			([, messages]) => messages.length > 1
		) as unknown as [DisplayMessage[], ChatCompletionMessageParam[]]
		expect(actual[actual.length - 1]).toMatchObject({ role: 'assistant', content: repeated })
		expect(display[display.length - 1]).toMatchObject({ role: 'assistant', content: repeated })
	})

	it('checkpoints a turn to history when the page is hidden mid-generation', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)
		const toolCall = (id: string, name: string) => ({
			role: 'assistant' as const,
			content: '',
			tool_calls: [{ id, type: 'function' as const, function: { name, arguments: '{}' } }]
		})

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// One completed round-trip, then a call still waiting on the user.
			config.addedMessages.push(
				toolCall('t1', 'write_script'),
				{ role: 'tool', tool_call_id: 't1', content: 'created' },
				toolCall('t2', 'test_run_script')
			)
			config.callbacks.setToolStatus('t2', {
				content: 'Waiting for confirmation...',
				isLoading: true,
				needsConfirmation: true
			})
			leavePage.forEach((fn) => fn())
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages.push({ role: 'tool', tool_call_id: 't2', content: 'ran' }, message)
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'write and run a script' })

		const [display, actual] = saveChat.mock.calls.find(
			([, messages]) => messages.length > 1
		) as unknown as [DisplayMessage[], ChatCompletionMessageParam[]]
		// Both steps are kept, and the unfinished t2 call gets a synthesized result:
		// leaving it dangling would make the next request 400, dropping it would lose
		// the step the reader can still see on the card below.
		expect(actual.map((m) => m.role)).toEqual(['user', 'assistant', 'tool', 'assistant', 'tool'])
		expect(actual[actual.length - 1]).toMatchObject({
			tool_call_id: 't2',
			content: expect.stringContaining('Interrupted')
		})
		// Its card is kept but settled, so reopening the chat doesn't restore a
		// confirmation prompt with nothing behind it.
		expect(display.find((m) => m.role === 'tool' && m.tool_call_id === 't2')).toMatchObject({
			isLoading: false,
			needsConfirmation: false,
			error: 'Interrupted'
		})
		// The turn itself is untouched by the checkpoint and still commits in full.
		expect(manager.messages.map((m) => m.role)).toEqual([
			'user',
			'assistant',
			'tool',
			'assistant',
			'tool',
			'assistant'
		])
	})

	// A checkpoint that leaves a card loading is betting the poller resolves it after
	// the reload, and the poller only knows the jobs stored in the same record —
	// registering one does not write it.
	it('stores the job behind a card the checkpoint leaves loading', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			config.addedMessages.push({
				role: 'assistant' as const,
				content: '',
				tool_calls: [
					{ id: 't1', type: 'function' as const, function: { name: 'run_script', arguments: '{}' } }
				]
			})
			// Inside the inline wait: the job is registered and still running, so no
			// persist path has run for it yet.
			manager.registerJob({
				jobId: 'job-1',
				toolCallId: 't1',
				kind: 'script',
				label: 'f/a/b',
				workspace: 'ws'
			})
			config.callbacks.setToolStatus('t1', { content: 'Running...', isLoading: true })
			leavePage.forEach((fn) => fn())
			// The wait ends normally, so the only save that stored this card loading is
			// the checkpoint that landed inside it.
			config.callbacks.setToolStatus('t1', { content: 'Ran', isLoading: false })
			manager.updateJob('job-1', { status: 'success' })
			config.addedMessages.push({ role: 'tool' as const, tool_call_id: 't1', content: 'ran' })
			return {
				addedMessages: config.addedMessages,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'run it' })

		const checkpoint = saveChat.mock.calls.find(([display]) =>
			(display as DisplayMessage[]).some(
				(m) => m.role === 'tool' && m.tool_call_id === 't1' && m.isLoading
			)
		)
		expect(checkpoint).toBeDefined()
		expect(checkpoint?.[4]).toEqual([expect.objectContaining({ jobId: 'job-1' })])
	})

	it('stops checkpointing once the turn commits, so the transcript is never doubled', async () => {
		const leavePage = stubHidingPage()
		const manager = createManager()
		// The turn-end save is where the race lives: the outcome branch has already
		// merged the turn into `manager.messages` and is awaiting this call, so a
		// checkpoint landing here would append the same messages a second time.
		let leaveDuringFinalSave: () => void = () => {}
		const saveChat = vi
			.spyOn(manager.historyManager, 'saveChat')
			.mockImplementation(async () => leaveDuringFinalSave())

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			const collected = [
				{
					role: 'assistant' as const,
					content: '',
					tool_calls: [
						{
							id: 't1',
							type: 'function' as const,
							function: { name: 'write_script', arguments: '{}' }
						}
					]
				},
				{ role: 'tool' as const, tool_call_id: 't1', content: 'created' },
				{ role: 'assistant' as const, content: 'done' }
			]
			config.addedMessages.push(...collected)
			leaveDuringFinalSave = () => leavePage.forEach((fn) => fn())
			return {
				addedMessages: collected,
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'write a script' })
		await Promise.resolve()

		// A duplicated transcript repeats t1, which providers reject outright — so
		// no persisted call may carry the same tool_call_id twice.
		for (const [, messages] of saveChat.mock.calls as unknown as [
			unknown,
			ChatCompletionMessageParam[]
		][]) {
			const toolCallIds = messages.flatMap((m: any) => m.tool_calls?.map((c: any) => c.id) ?? [])
			expect(toolCallIds).toEqual([...new Set(toolCallIds)])
		}
		expect(manager.messages.map((m) => m.role)).toEqual(['user', 'assistant', 'tool', 'assistant'])
	})

	it('restores consumed DOM selector chips when a turn is cancelled before output', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.contextManager.setSelectedDomElement({
			selector: 'div.card',
			appPath: 'f/app',
			tagName: 'div'
		})
		// The chip is consumed on send; while the turn streams the user selects a
		// different element, then cancels before any usable output (rollback path).
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			manager.contextManager.addSelectedDomElement({
				selector: 'div.other',
				appPath: 'f/app',
				tagName: 'div'
			})
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		await manager.sendRequest({ instructions: 'make it red' })

		// Rollback restores THIS turn's chip and replaces the chip selected mid-stream,
		// so the restored draft stays coherent (its instruction targets div.card only).
		const chips = manager.contextManager
			.getSelectedContext()
			.filter((c) => c.type === 'app_dom_selector')
		expect(chips.map((c) => c.selector)).toEqual(['div.card'])
	})

	// The composer consumes an `@` mention on send, so a send that never became a
	// turn has to give it back — otherwise the restored text keeps its `@` token
	// with nothing behind it.
	it('restores a cancelled GLOBAL send’s @ mentions', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const cm = manager.contextManager
		const mention = {
			type: 'workspace_script' as const,
			path: 'f/etl/sync',
			title: 'f/etl/sync'
		}
		// What the composer does at submit: pin what it carries, then consume.
		const carried = [mention]
		cm.setSelectedContext([])
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		await manager.sendRequest({
			instructions: 'why does this retry',
			contextOverride: carried
		})

		expect(cm.getSelectedContext()).toEqual([mention])
	})

	// The mode switcher stays live while a turn streams, so the restore is keyed
	// to the mode the send was submitted in. Reading the mode at rollback time
	// would strand the mention behind a `@` token that resolves to nothing.
	it('restores a GLOBAL send’s @ mentions after a mid-turn switch to SCRIPT', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const cm = manager.contextManager
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		cm.setSelectedContext([])
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			// The user navigates to a script editor while the turn is streaming.
			manager.mode = AIMode.SCRIPT
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		await manager.sendRequest({
			instructions: 'why does this retry',
			contextOverride: [mention]
		})

		expect(cm.getSelectedContext()).toEqual([mention])
	})

	// Attachments are refused outside GLOBAL, and the refusal sits past the
	// preflight awaits — so it is reached exactly when a GLOBAL submit's mode
	// changed underneath it, and owes that send its mentions back.
	it('restores mentions when a GLOBAL send is refused for switching modes with attachments', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const cm = manager.contextManager
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		cm.setSelectedContext([])

		const pending = manager.sendRequest({
			instructions: 'describe this image',
			images: [{ id: 'img-1', dataUrl: 'data:image/png;base64,AAAA' } as any],
			contextOverride: [mention]
		})
		manager.mode = AIMode.SCRIPT
		await pending

		expect(cm.getSelectedContext()).toEqual([mention])
	})

	// The editor modes show mentions as chips the user deletes by hand, so the
	// restore must never re-add one they removed.
	it('leaves an editor mode’s context alone when a queued draft comes back', () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.SCRIPT
		const cm = manager.contextManager
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		manager.queueMessage('fix this', [], [mention])
		// The user deletes the chip while the turn streams.
		cm.setSelectedContext([])

		manager.dequeueMessage()

		expect(cm.getSelectedContext()).toEqual([])
	})

	it('restores a dequeued inline prompt’s pinned DOM context, replacing the live selection', () => {
		const manager = createManager(createInputMock())
		const cm = manager.contextManager
		// Prompt A was queued with its own element pinned.
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		manager.queueMessage('style A', [], [...cm.getSelectedContext()])
		// The user then selects B in the live preview.
		cm.setSelectedDomElement({ selector: 'div.b', appPath: 'f/app', tagName: 'div' })

		// Returning the queued draft to the composer must restore A's context, not
		// leave B's live selection (which would retarget the restored prompt).
		manager.dequeueMessage()

		const chips = cm.getSelectedContext().filter((c) => c.type === 'app_dom_selector')
		expect(chips.map((c) => c.selector)).toEqual(['div.a'])
	})

	it('carries code attached in a session on its next message, and only there', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		const selection = pick('return 1', 2)
		manager.listenForContextChange({}, 'parent')
		manager.attachCodeSelection(selection)
		// The composer's context is rebuilt whenever the page's workspace or its schemas change.
		manager.listenForContextChange({}, 'parent')
		manager.listenForContextChange({}, 'fork')
		expect(manager.mode).toBe(AIMode.GLOBAL)

		await manager.sendRequest({ instructions: 'make it 2' })

		const { messages } = mocks.runChatLoop.mock.calls.at(-1)![0] as any
		expect(messages.at(-1).content).toContain('path: f/a/b, lines 2-2:\n```bun\nreturn 1\n```')
		expect(manager.contextManager.getSelectedContext()).toEqual([])
	})

	it('sends a queued message with its own picks and leaves the next one its own', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		manager.queueMessage('first', [], [pick('before')])
		// The lines change and are queued again, then picked once more as they were at first.
		manager.queueMessage('second', [], [pick('after')])
		manager.attachCodeSelection(pick('before'))

		await manager.sendRequest({ instructions: 'running', contextOverride: [] })

		const { messages } = mocks.runChatLoop.mock.calls.at(-1)![0] as any
		expect(messages.at(-1).content).toContain('before')
		expect(messages.at(-1).content).toContain('after')
		expect(manager.contextManager.getSelectedContext()).toEqual([pick('before')])
	})

	it('leaves what is attached for the next message out of one queued without it', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const selection = pick('return 1', 2)
		manager.queueMessage('queued')
		manager.attachCodeSelection(selection)

		await manager.sendRequest({ instructions: 'running', contextOverride: [] })

		const { messages } = mocks.runChatLoop.mock.calls.at(-1)![0] as any
		expect(messages.at(-1).content).toContain('queued')
		expect(messages.at(-1).content).not.toContain('SELECTED CODE')
		expect(manager.contextManager.getSelectedContext()).toEqual([selection])
	})

	it('leaves code attached in the composer there when a prompt sent past it comes back', () => {
		const manager = createManager(createInputMock())
		manager.attachCodeSelection(pick('for the composer'))
		manager.loading = true
		manager.sendOrQueue('make it red', [element('div.prompt')])

		manager.dequeueMessage()

		expect(manager.contextManager.getSelectedContext()).toEqual([
			element('div.prompt'),
			pick('for the composer')
		])
	})

	// Restoration is only coherent when the text it belongs to actually lands in the
	// composer. Both cases below leave another draft sitting there, so replacing its
	// chips would silently retarget an instruction the user is still writing.
	it('leaves an occupied composer’s DOM context alone when it declines a cancelled prompt', async () => {
		const input = createInputMock()
		// The user typed a B-scoped draft during the stream, so the composer keeps it
		// and declines the cancelled prompt's text.
		input.restoreInstructions.mockReturnValue(false)
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		const cm = manager.contextManager
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		mocks.runChatLoop.mockImplementationOnce(async ({ abortController }: any) => {
			cm.addSelectedDomElement({ selector: 'div.b', appPath: 'f/app', tagName: 'div' })
			abortController.abort('user_cancelled')
			throw new Error('aborted')
		})

		await manager.sendRequest({ instructions: 'style A' })

		const chips = cm.getSelectedContext().filter((c) => c.type === 'app_dom_selector')
		expect(chips.map((c) => c.selector)).toEqual(['div.b'])
	})

	it('keeps both drafts’ chips when a dequeued prompt is prepended onto an existing draft', () => {
		const input = createInputMock()
		// prependText merged the queued text on top of a draft already in the composer.
		input.prependText.mockReturnValue(true)
		const manager = createManager(input)
		const cm = manager.contextManager
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		manager.queueMessage('style A', [], [...cm.getSelectedContext()])
		cm.setSelectedDomElement({ selector: 'div.b', appPath: 'f/app', tagName: 'div' })

		manager.dequeueMessage()

		// Both instructions now share one composer, so both elements stay in scope.
		const chips = cm.getSelectedContext().filter((c) => c.type === 'app_dom_selector')
		expect(chips.map((c) => c.selector).sort()).toEqual(['div.a', 'div.b'])
	})

	it('merges a follow-up queued during a failed auto-send instead of clobbering it', async () => {
		replyWith('done')
		const manager = createManager(createInputMock())
		const chipA = { type: 'app_dom_selector', selector: '#a', appPath: 'p' } as any
		const chipB = { type: 'app_dom_selector', selector: '#b', appPath: 'p' } as any
		manager.beforeSend = vi
			.fn()
			.mockResolvedValueOnce(undefined)
			.mockImplementationOnce(async () => {
				// A follow-up arrives while the queued auto-send is in preflight; the
				// failed send's restore must merge on top of it, not replace it.
				manager.queueMessage('typed during preflight', [], [chipB])
				throw new Error('workspace commit failed')
			})

		manager.queueMessage('first queued', [], [chipA])
		await manager.sendRequest({ instructions: 'first' })

		expect(manager.queuedMessage).toBe('first queued\n\ntyped during preflight')
		// Both entries' pinned contexts survive the restore, older first.
		expect(manager.queuedContext?.map((c: any) => c.selector)).toEqual(['#a', '#b'])
	})

	it('re-queues the message when its auto-send is rejected by beforeSend', async () => {
		replyWith('done')
		const input = createInputMock()
		const manager = createManager(input)
		// first turn goes through, the queued auto-send is rejected
		manager.beforeSend = vi
			.fn()
			.mockResolvedValueOnce(undefined)
			.mockRejectedValueOnce(new Error('workspace commit failed'))

		manager.queuedMessage = 'followup'
		await manager.sendRequest({ instructions: 'first' })

		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		// the rejected message stays a card rather than being lost or moved to input
		expect(manager.queuedMessage).toBe('followup')
		expect(input.prependText).not.toHaveBeenCalled()
	})

	// The composer clears itself optimistically on send, so a preflight failure
	// must put the whole draft back — images can't just be re-dropped from memory.
	it('restores text and images to the composer when beforeSend rejects a direct send', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		manager.beforeSend = vi.fn().mockRejectedValue(new Error('workspace fork failed'))

		const accepted = await manager.sendRequest({ instructions: 'look', images: [img('a')] })

		expect(accepted).toBe(false)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(input.restoreInstructions).toHaveBeenCalledWith('look', [], [img('a')], [])
		// the optimistic bubble is rolled back
		expect(manager.displayMessages).toHaveLength(0)
	})

	// The composer consumes mentions before calling in, so a send that never left
	// the preflight has to give them back with the text. GLOBAL renders no chip for
	// them, so a mention lost here is invisible: the restored `@` token silently
	// resolves to nothing, and a mention-only draft comes back empty.
	it('restores consumed mentions when beforeSend rejects a GLOBAL send', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		manager.contextManager.setSelectedContext([])
		manager.beforeSend = vi.fn().mockRejectedValue(new Error('workspace fork failed'))

		const accepted = await manager.sendRequest({
			instructions: '@f/etl/sync fix this',
			contextOverride: [mention]
		})

		expect(accepted).toBe(false)
		expect(manager.contextManager.getSelectedContext()).toEqual([mention])
	})

	it('restores consumed mentions when a GLOBAL send is cancelled during the preflight', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		manager.contextManager.setSelectedContext([])
		// Stop/Escape while "Creating workspace fork..." is showing.
		manager.beforeSend = vi.fn().mockImplementation(async () => {
			manager.cancel('user_cancelled')
		})

		await manager.sendRequest({
			instructions: '@f/etl/sync fix this',
			contextOverride: [mention]
		})

		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.contextManager.getSelectedContext()).toEqual([mention])
	})

	// A hand-off's chip only ever lived in contextOverride, never in the selection.
	it('restores a DOM chip carried only by contextOverride when the preflight is cancelled', async () => {
		const manager = createManager(createInputMock())
		manager.mode = AIMode.GLOBAL
		const chip = {
			type: 'app_dom_selector' as const,
			selector: 'h1',
			appPath: 'f/app',
			tagName: 'h1'
		}
		manager.contextManager.setSelectedContext([])
		manager.beforeSend = vi.fn().mockImplementation(async () => {
			manager.cancel('user_cancelled')
		})

		await manager.sendRequest({ instructions: 'make this bigger', contextOverride: [chip] })

		expect(manager.contextManager.getSelectedContext()).toMatchObject([{ selector: 'h1' }])
	})

	// The gate, and the reason the restore is not unconditional: an occupied
	// composer declines the dead draft's text, and its mentions would then ride the
	// draft the user is writing now and every turn after it.
	it('does not restore mentions into a draft the composer kept', async () => {
		const input = createInputMock()
		input.restoreInstructions.mockReturnValue(false)
		const manager = createManager(input)
		manager.mode = AIMode.GLOBAL
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		manager.contextManager.setSelectedContext([])
		manager.beforeSend = vi.fn().mockRejectedValue(new Error('workspace fork failed'))

		await manager.sendRequest({
			instructions: '@f/etl/sync fix this',
			contextOverride: [mention]
		})

		expect(manager.contextManager.getSelectedContext()).toEqual([])
	})

	// The bit-identity tripwire: an editor mode reaches these same bailouts with a
	// contextOverride (a replay, a queued flush) and must come out of them with the
	// selection main would have left.
	it('leaves an editor mode’s selection untouched through the same bailout', async () => {
		const input = createInputMock()
		const manager = createManager(input)
		manager.mode = AIMode.SCRIPT
		const mention = { type: 'workspace_script' as const, path: 'f/etl/sync', title: 'f/etl/sync' }
		manager.contextManager.setSelectedContext([])
		manager.beforeSend = vi.fn().mockRejectedValue(new Error('workspace fork failed'))

		await manager.sendRequest({
			instructions: 'fix this',
			contextOverride: [mention]
		})

		expect(manager.contextManager.getSelectedContext()).toEqual([])
	})

	it('drops the queued message when switching conversations (no cross-chat leak)', async () => {
		const manager = createManager(createInputMock())

		manager.queuedMessage = 'meant for chat A'
		await manager.saveAndClear()
		expect(manager.queuedMessage).toBe('')

		manager.queuedMessage = 'still meant for chat A'
		vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'chat-b',
			title: 'Chat B',
			displayMessages: [],
			actualMessages: [],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		await manager.loadPastChat('chat-b')
		expect(manager.queuedMessage).toBe('')
	})

	it('refuses to switch conversation while a turn is running', async () => {
		const manager = createManager(createInputMock())
		const loadStored = vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'chat-b',
			title: 'Chat B',
			displayMessages: [{ role: 'user', content: 'belongs to chat B', index: 0 }],
			actualMessages: [{ role: 'user', content: 'belongs to chat B' }],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		mocks.runChatLoop.mockImplementationOnce(async (config: any) => {
			// The user opens History mid-turn. Swapping the transcript in underneath
			// the turn makes the commit below land on a foreign one — and when the
			// loaded chat is this one, on top of its own checkpoint.
			await manager.loadPastChat('chat-b')
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		await manager.sendRequest({ instructions: 'belongs to chat A' })

		expect(loadStored).not.toHaveBeenCalled()
		expect(manager.messages.map((m) => m.content)).toEqual(['belongs to chat A', 'done'])
	})

	it('refuses to switch conversation before `loading` has risen', async () => {
		const manager = createManager(createInputMock())
		const loadStored = vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'chat-b',
			title: 'Chat B',
			displayMessages: [{ role: 'user', content: 'belongs to chat B', index: 0 }],
			actualMessages: [{ role: 'user', content: 'belongs to chat B' }],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)
		replyWith('done')

		const sent = manager.sendRequest({ instructions: 'belongs to chat A' })
		// The send is registered but its attachment upkeep hasn't finished, so
		// `loading` is still false — the window `sendOrQueue` also guards.
		expect(manager.loading).toBe(false)
		expect(manager.sendInFlight).toBe(true)
		await manager.loadPastChat('chat-b')
		await sent

		expect(loadStored).not.toHaveBeenCalled()
		expect(manager.messages.map((m) => m.content)).toEqual(['belongs to chat A', 'done'])
	})

	it('clears attachments on New chat / load past chat (non-session), keeps them in a session', async () => {
		const txt = (n: string) => new File(['hello\n'], n, { type: 'text/plain' })

		// Non-session global chat: New chat must clear the previous conversation's attachments.
		const manager = createManager(createInputMock())
		await manager.attachedFiles.addFiles([txt('a.txt')])
		expect(manager.attachedFiles.count).toBe(1)
		await manager.saveAndClear()
		expect(manager.attachedFiles.count).toBe(0)

		// ...and loading a past chat clears them too.
		vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'chat-c',
			title: 'Chat C',
			displayMessages: [],
			actualMessages: [],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		await manager.attachedFiles.addFiles([txt('c.txt')])
		expect(manager.attachedFiles.count).toBe(1)
		await manager.loadPastChat('chat-c')
		expect(manager.attachedFiles.count).toBe(0)

		// Session chat: attachments are session-scoped — they survive New chat.
		const session = createManager(createInputMock())
		session.isSessionChat = true
		await session.attachedFiles.addFiles([txt('b.txt')])
		await session.saveAndClear()
		expect(session.attachedFiles.count).toBe(1)
	})

	it('tracks (empty mask) a session chat loaded with no stored modified-items', async () => {
		// A legacy session chat has no persisted mask. It must NOT stay untracked
		// (undefined) — that makes the Edits surface fall back to showing every
		// draft in the (possibly forked) workspace. Seed an empty tracked set so the
		// session only ever surfaces what it actually edited.
		const manager = createManager(createInputMock())
		manager.isSessionChat = true
		vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'legacy-session-chat',
			title: 'Legacy',
			displayMessages: [],
			actualMessages: [],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		vi.spyOn(manager.historyManager, 'getModifiedItems').mockReturnValue(undefined)

		await manager.loadPastChat('legacy-session-chat')

		expect(manager.modifiedItems).toBeInstanceOf(Set)
		expect(manager.modifiedItems?.size).toBe(0)
	})

	// Reloading resolves no card on its own. Only the poller can, and only for the jobs
	// that came back with the transcript — so a stored card without one must arrive
	// settled, whichever build wrote it.
	it('settles a restored loading card that no job came back to resolve', async () => {
		const manager = createManager(createInputMock())
		mocks.getJob.mockResolvedValue({ type: 'QueuedJob', id: 'job-1' })
		vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'reloaded',
			title: 'Reloaded',
			displayMessages: [
				{ role: 'tool', tool_call_id: 'orphan', content: 'Running...', isLoading: true },
				{ role: 'tool', tool_call_id: 'polled', content: 'Running...', isLoading: true }
			],
			actualMessages: [],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		vi.spyOn(manager.historyManager, 'getBackgroundJobs').mockReturnValue([
			{ jobId: 'job-1', toolCallId: 'polled', status: 'running' }
		] as any)

		await manager.loadPastChat('reloaded')

		const card = (id: string) => manager.displayMessages.find((m) => m.tool_call_id === id) as any
		expect(card('orphan')).toMatchObject({ isLoading: false, error: 'Interrupted' })
		expect(card('polled').isLoading).toBe(true)
	})

	it('seeds a session chat mask from its stored modified-items', async () => {
		const manager = createManager(createInputMock())
		manager.isSessionChat = true
		vi.spyOn(manager.historyManager, 'loadPastChat').mockReturnValue({
			id: 'tracked-session-chat',
			title: 'Tracked',
			displayMessages: [],
			actualMessages: [],
			lastModified: 0
		} as unknown as ReturnType<typeof manager.historyManager.loadPastChat>)
		vi.spyOn(manager.historyManager, 'getModifiedItems').mockReturnValue([
			'script:u/admin/hello_world'
		])

		await manager.loadPastChat('tracked-session-chat')

		expect([...(manager.modifiedItems ?? [])]).toEqual(['script:u/admin/hello_world'])
	})
})

describe('AIChatManager context compaction', () => {
	// claude-sonnet-4-6 resolves to a known 1M window (modelConfig is
	// unmocked): compaction triggers at a projected 800k and drops head
	// messages until ~700k.
	const anthropicModel = { provider: 'anthropic', model: 'claude-sonnet-4-6' }

	// The turn-outcome handling rolls back turns with no usable output, so every
	// sendRequest here must produce a reply to take the clean-commit path.
	const replyWith = (
		reply: string,
		lastIterationUsage: { prompt: number; completion: number; total: number } | null = null
	) =>
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: reply }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: lastIterationUsage ?? { prompt: 0, completion: 0, total: 0 },
				lastIterationUsage,
				hitMaxIterations: false
			}
		})

	beforeEach(() => {
		localStorage.clear()
		vi.clearAllMocks()
		mocks.getCurrentModel.mockReturnValue(anthropicModel)
		mocks.tryGetCurrentModel.mockReturnValue(anthropicModel)
		replyWith('done')
	})

	it('compacts the stored history before sending once reported usage projects over the trigger', async () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(1_200_000) }, // ~300k estimated tokens
			{ role: 'assistant', content: 'b'.repeat(1_200_000) }, // ~300k
			{ role: 'user', content: 'c'.repeat(400) },
			{ role: 'assistant', content: 'd'.repeat(400) }
		]
		// Provider fact: 850k used. Projected past the 800k trigger, so ~350k
		// must be freed to come back to the 500k target — the first user +
		// assistant pair (~600k estimated).
		manager.contextUsage = 850_000
		manager.instructions = 'next question'
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat')

		await manager.sendRequest()

		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(sent.length).toBe(3)
		expect(sent[0]).toMatchObject({ role: 'user', content: 'c'.repeat(400) })
		// The mutation is on the stored history, not a per-send copy: the head
		// pair is gone for good and the turn's reply was committed on top
		expect(manager.messages.length).toBe(4)
		expect(manager.messages[0]).toMatchObject({ role: 'user', content: 'c'.repeat(400) })
		// Mid-turn, the report is debited by the freed estimate (visible in the
		// compaction-time save) so a rolled-back turn keeps a consistent value
		// 4th arg: the modified-items mask rides on every save (undefined here —
		// this bare manager never initialised tracking).
		expect(saveChat).toHaveBeenCalledWith(expect.anything(), expect.anything(), 250_000, undefined)
		// At commit, the no-report turn clears the stored value; the readable
		// number falls back to estimating the now-tiny compacted history
		expect(manager.contextUsage).toBeUndefined()
		expect(manager.contextTokens).toBeGreaterThan(0)
		expect(manager.contextTokens).toBeLessThan(50_000)
		// The display message for the sent prompt re-bases onto the compacted history
		const userDisplay = manager.displayMessages.find((m) => m.role === 'user')
		expect(userDisplay && 'index' in userDisplay ? userDisplay.index : undefined).toBe(2)
	})

	it('updates the reported usage after every send, including compacted ones', async () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400_000) },
			{ role: 'assistant', content: 'b'.repeat(400_000) },
			{ role: 'user', content: 'c'.repeat(400) }
		]
		manager.contextUsage = 850_000
		manager.instructions = 'next question'
		replyWith('done', { prompt: 720_000, completion: 1_000, total: 721_000 })

		await manager.sendRequest()

		// The report describes exactly what was sent (the compacted history), so
		// it replaces the debited estimate wholesale.
		expect(manager.contextUsage).toBe(721_000)
	})

	it('does not compact while the estimated context stays under the trigger', async () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400_000) },
			{ role: 'assistant', content: 'b'.repeat(400_000) }
		]
		// no report: the trigger runs off the ~200k estimate, well under 800k
		manager.instructions = 'next question'

		await manager.sendRequest()

		expect(mocks.runChatLoop.mock.calls[0][0].messages.length).toBe(3)
	})

	it('compacts off the estimate alone when no report ever arrived', async () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(1_600_000) }, // ~400k estimated tokens
			{ role: 'assistant', content: 'b'.repeat(1_600_000) }, // ~400k
			{ role: 'user', content: 'c'.repeat(400) },
			{ role: 'assistant', content: 'd'.repeat(400) }
		]
		// ~800k estimated with no provider report ever seen (e.g. a gateway that
		// strips usage): the lazily-estimated projection trips the 800k trigger
		// and frees down to ~700k — the first user + assistant pair goes
		manager.instructions = 'next question'

		await manager.sendRequest()

		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(sent.length).toBe(3)
		expect(sent[0]).toMatchObject({ role: 'user', content: 'c'.repeat(400) })
	})

	it('estimates lazily instead of storing a guess when the provider reports no usage', async () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400_000) },
			{ role: 'assistant', content: 'b'.repeat(400_000) }
		]
		manager.instructions = 'next question'

		await manager.sendRequest() // replyWith('done') reports no usage

		// the stored value stays a pure provider fact…
		expect(manager.contextUsage).toBeUndefined()
		// …while the readable number estimates the stored context: ~200k for the
		// messages plus the real navigator system prompt, tool defs and the small
		// new-turn messages; the prompt templates aren't pinned here, so assert
		// the magnitude rather than the byte count
		expect(manager.contextTokens).toBeGreaterThan(200_000)
		expect(manager.contextTokens).toBeLessThan(250_000)
	})

	it('prefers the provider report over the estimate once one arrives', async () => {
		const manager = new AIChatManager()
		manager.messages = [{ role: 'user', content: 'a'.repeat(400) }]
		manager.instructions = 'first'
		await manager.sendRequest()
		expect(manager.contextUsage).toBeUndefined()
		expect(manager.contextTokens).toBeGreaterThan(0)

		replyWith('done', { prompt: 1_234, completion: 56, total: 1_290 })
		manager.instructions = 'second'
		await manager.sendRequest()
		expect(manager.contextUsage).toBe(1_290)
		expect(manager.contextTokens).toBe(1_290)
	})

	// An unrecognized model gets the conservative assumed 128K window instead of
	// no limit — otherwise the context grows unbounded until the provider (or a
	// proxy in front of it) times out the request.
	it('compacts against the assumed window when the model context window is unknown', async () => {
		mocks.getCurrentModel.mockReturnValue({ provider: 'custom', model: 'mystery-model-9000' })
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'custom', model: 'mystery-model-9000' })
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400_000) },
			{ role: 'assistant', content: 'b'.repeat(400_000) }
		]
		manager.contextUsage = 10_000_000
		manager.instructions = 'next question'

		await manager.sendRequest()

		// ~10M projected against the 128K assumption: everything droppable goes,
		// leaving only the just-pushed user message
		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(sent.length).toBe(1)
		expect(sent[0].role).toBe('user')
	})

	it('never drops the most recent message', () => {
		const manager = new AIChatManager()
		manager.messages = [{ role: 'user', content: 'a'.repeat(400_000) }]
		expect(manager.compactOldestMessages(Number.MAX_SAFE_INTEGER)).toBe(0)
		expect(manager.messages.length).toBe(1)
	})

	it('keeps dropping past dangling turns so the history restarts on a user message', () => {
		const manager = new AIChatManager()
		manager.messages = [
			{
				role: 'assistant',
				content: 'calling tools',
				tool_calls: [
					{ id: '1', type: 'function', function: { name: 'x', arguments: '{}' } },
					{ id: '2', type: 'function', function: { name: 'y', arguments: '{}' } }
				]
			},
			{ role: 'tool', content: 'result 1', tool_call_id: '1' },
			{ role: 'tool', content: 'result 2', tool_call_id: '2' },
			{ role: 'user', content: 'follow-up' },
			{ role: 'user', content: 'latest' }
		]
		// Freeing 1 token is satisfied by the first drop alone, but the tool
		// results would dangle without their assistant tool_calls message
		manager.compactOldestMessages(1)
		expect(manager.messages.map((m) => m.role)).toEqual(['user', 'user'])
	})

	it('re-bases display message indices, marking fully-compacted ones negative', () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400) }, // ~100 estimated tokens
			{ role: 'assistant', content: 'b'.repeat(400) }, // ~100
			{ role: 'user', content: 'c' },
			{ role: 'user', content: 'd' }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'first', index: 0 },
			{ role: 'assistant', content: 'answer' },
			{ role: 'user', content: 'second', index: 2 },
			{ role: 'user', content: 'third', index: 3 }
		]
		manager.compactOldestMessages(150)
		expect(manager.messages.map((m) => m.content)).toEqual(['c', 'd'])
		// A dropped message's index goes negative rather than clamping to 0:
		// 0 would alias it to the first surviving message, and storedImages
		// would serve that message's images to a retry of this one.
		expect(manager.displayMessages.map((m) => ('index' in m ? m.index : undefined))).toEqual([
			-2,
			undefined,
			undefined,
			0,
			1
		])
		// One line marks where the model's history now starts, however often it compacts.
		manager.messages = [...manager.messages, { role: 'user', content: 'e' }]
		manager.displayMessages = [...manager.displayMessages, { role: 'user', content: 'e', index: 2 }]
		manager.compactOldestMessages(1)
		expect(manager.displayMessages.map((m) => (m.role === 'event' ? m.kind : m.content))).toEqual([
			'first',
			'answer',
			'second',
			'third',
			'dropped',
			'e'
		])
	})

	it('falls back to estimating the rewound history after a rewind', () => {
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400) }, // ~100 estimated tokens
			{ role: 'assistant', content: 'b'.repeat(400) }, // ~100
			{ role: 'user', content: 'q2' },
			{ role: 'assistant', content: 'a2' }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'q1', index: 0 },
			{ role: 'assistant', content: 'a1' },
			{ role: 'user', content: 'q2', index: 2 },
			{ role: 'assistant', content: 'a2' }
		]
		// A report that described the pre-rewind history must not survive the
		// rewind as-is…
		manager.contextUsage = 999_999
		manager.restartGeneration(2)
		expect(manager.contextUsage).toBeUndefined()
		// …but the readable number stays armed by estimating what remains (the
		// two surviving messages, plus the prompt/tools the resend installed),
		// so e.g. Retry after a context-length error still compacts
		expect(manager.contextTokens).toBeGreaterThanOrEqual(200)
		expect(manager.contextTokens).toBeLessThan(50_000)
	})

	it('clears the reported usage when saveAndClear resets the conversation', async () => {
		const manager = new AIChatManager()
		manager.contextUsage = 1000
		await manager.saveAndClear()
		expect(manager.contextUsage).toBeUndefined()
	})

	// gpt-4o resolves to a known 128k window (modelConfig unmocked): trigger at
	// ~102k, target ~90k. With a summary reserve of 8k the tail budget is ~76k.
	const gpt4oModel = { provider: 'openai', model: 'gpt-4o' }

	// Older prefix (4 messages, ~25k tokens each = 100k chars) plus a recent
	// user+assistant pair that fits the tail budget. After the new user turn is
	// pushed the budget keeps [recentQ, recentA, new] verbatim and summarizes the
	// four old messages.
	function seedForSummary(manager: AIChatManager) {
		manager.messages = [
			{ role: 'user', content: 'OLD1' + 'a'.repeat(100_000) },
			{ role: 'assistant', content: 'OLD2' + 'b'.repeat(100_000) },
			{ role: 'user', content: 'OLD3' + 'c'.repeat(100_000) },
			{ role: 'assistant', content: 'OLD4' + 'd'.repeat(100_000) },
			{ role: 'user', content: 'recentQ' + 'e'.repeat(80_000) },
			{ role: 'assistant', content: 'recentA' + 'f'.repeat(80_000) }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'old1', index: 0 },
			{ role: 'assistant', content: 'old2' },
			{ role: 'user', content: 'old3', index: 2 },
			{ role: 'assistant', content: 'old4' },
			{ role: 'user', content: 'recentQ', index: 4 },
			{ role: 'assistant', content: 'recentA' }
		]
		manager.instructions = 'next question'
	}

	it('compacts between tool iterations once tool results carry the turn over the trigger', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText
			.mockResolvedValueOnce('<summary>SUMMARY ONE</summary>')
			.mockResolvedValueOnce('<summary>SUMMARY TWO</summary>')
		const step = (id: string, chars: number) => [
			{
				role: 'assistant' as const,
				content: '',
				tool_calls: [{ id, type: 'function', function: { name: 'x', arguments: '{}' } }]
			},
			{ role: 'tool' as const, tool_call_id: id, content: 'r'.repeat(chars) }
		]
		// ~25k estimated tokens: enough to push a ~60% history past the 0.8 * 128k trigger.
		const first = step('t1', 100_000)
		// ~70k more: crosses the trigger again within the same turn.
		const second = step('t2', 280_000)
		let secondIteration: any[] = []
		let thirdIteration: any[] = []
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const push = (ms: any[]) => {
				for (const m of ms) {
					config.messages.push(m)
					config.addedMessages.push(m)
				}
			}
			await config.onBeforeIteration(gpt4oModel, null)
			push(first)
			await config.onBeforeIteration(gpt4oModel, null)
			secondIteration = [...config.messages]
			push(second)
			await config.onBeforeIteration(gpt4oModel, null)
			thirdIteration = [...config.messages]
			const reply = { role: 'assistant' as const, content: 'done' }
			push([reply])
			return {
				addedMessages: [...first, ...second, reply],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		// ~80k estimated tokens over ten messages: under the trigger at send time.
		manager.messages = Array.from({ length: 10 }, (_, i) => ({
			role: i % 2 === 0 ? ('user' as const) : ('assistant' as const),
			content: `m${i}` + 'x'.repeat(32_000)
		}))
		manager.displayMessages = manager.messages.map((m, i) =>
			m.role === 'user'
				? { role: 'user', content: `m${i}`, index: i }
				: { role: 'assistant', content: `m${i}` }
		)
		manager.instructions = 'next question'

		await manager.sendRequest()

		// Not at send time (under the trigger), only once the tool result landed.
		expect(secondIteration[0].content).toContain('SUMMARY ONE')
		expect(secondIteration.slice(-2)).toEqual(first)
		// The second trigger folds the first summary into a new one instead of
		// dropping it to make room for the turn.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(2)
		expect(mocks.getStreamedCompletionText.mock.calls[1][0][0].content).toContain('SUMMARY ONE')
		expect(thirdIteration[0].content).toContain('SUMMARY TWO')
		expect(thirdIteration.slice(-4)).toEqual([...first, ...second])
		expect(manager.messages[0].content).toContain('SUMMARY TWO')
		expect(manager.displayMessages[0].role).toBe('summary')
	})

	it('compacts mid-turn off the provider report, then stops trusting the report it replaced', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>SUMMARY ONE</summary>')
		const step = (id: string) => [
			{
				role: 'assistant' as const,
				content: '',
				tool_calls: [{ id, type: 'function', function: { name: 'x', arguments: '{}' } }]
			},
			{ role: 'tool' as const, tool_call_id: id, content: 'r'.repeat(8_000) }
		]
		// The provider counts far more than chars/4 sees: over the 0.8 * 128k trigger.
		const report = { prompt: 101_000, completion: 1_000, total: 102_000 }
		let thirdIteration: any[] = []
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const push = (ms: any[]) => {
				for (const m of ms) {
					config.messages.push(m)
					config.addedMessages.push(m)
				}
			}
			await config.onBeforeIteration(gpt4oModel, null)
			push(step('t1'))
			await config.onBeforeIteration(gpt4oModel, report)
			push(step('t2'))
			// The iteration after the compaction reported nothing, so the loop hands the
			// pre-compaction report back.
			await config.onBeforeIteration(gpt4oModel, report)
			thirdIteration = [...config.messages]
			const reply = { role: 'assistant' as const, content: 'done' }
			push([reply])
			return {
				addedMessages: [...step('t1'), ...step('t2'), reply],
				tokenUsage: report,
				lastIterationUsage: report,
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		// ~75k estimated tokens: under the trigger by the estimate alone.
		manager.messages = Array.from({ length: 10 }, (_, i) => ({
			role: i % 2 === 0 ? ('user' as const) : ('assistant' as const),
			content: `m${i}` + 'x'.repeat(30_000)
		}))
		manager.displayMessages = manager.messages.map((m, i) =>
			m.role === 'user'
				? { role: 'user', content: `m${i}`, index: i }
				: { role: 'assistant', content: `m${i}` }
		)
		manager.instructions = 'next question'

		await manager.sendRequest()

		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		expect(thirdIteration[0].content).toContain('SUMMARY ONE')
		// Nor does the stale report become the stored usage at commit.
		expect(manager.contextUsage).toBeUndefined()
	})

	it('counts replayed Anthropic thinking toward the mid-turn projection', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>SUMMARY ONE</summary>')
		// Under the 0.8 * 128k trigger without the thinking the next request replays.
		const report = { prompt: 80_000, completion: 25_000, total: 105_000 }
		let historyAfter: any[] = []
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			await config.onBeforeIteration(gpt4oModel, null)
			const assistant = {
				role: 'assistant' as const,
				content: '',
				tool_calls: [{ id: 't1', type: 'function', function: { name: 'x', arguments: '{}' } }],
				_anthropicContent: [{ type: 'thinking', thinking: '...', signature: 'sig' }]
			}
			const tool = { role: 'tool' as const, tool_call_id: 't1', content: 'r'.repeat(4_000) }
			for (const m of [assistant, tool]) {
				config.messages.push(m)
				config.addedMessages.push(m)
			}
			await config.onBeforeIteration(gpt4oModel, report)
			historyAfter = config.messages.slice(0, -2)
			return {
				addedMessages: [assistant, tool],
				tokenUsage: report,
				lastIterationUsage: report,
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		manager.messages = Array.from({ length: 10 }, (_, i) => ({
			role: i % 2 === 0 ? ('user' as const) : ('assistant' as const),
			content: `m${i}` + 'x'.repeat(30_000)
		}))
		manager.displayMessages = manager.messages.map((m, i) =>
			m.role === 'user'
				? { role: 'user', content: `m${i}`, index: i }
				: { role: 'assistant', content: `m${i}` }
		)
		manager.instructions = 'next question'

		await manager.sendRequest()

		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		// The kept history leaves room for the replayed thinking within the 0.5 target.
		const keptTokens = historyAfter.reduce((acc, m) => acc + String(m.content).length / 4, 0)
		expect(keptTokens + report.completion).toBeLessThan(128_000 * 0.5)
	})

	it('summarizes the older prefix and keeps the recent tail verbatim', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockResolvedValue(
			'<analysis>scratchpad</analysis><summary>SUMMARY TEXT</summary>'
		)
		const manager = new AIChatManager()
		seedForSummary(manager)

		await manager.sendRequest()

		// The prefix (the four OLD messages) was sent to the summarizer, followed
		// by the summary-instruction user message.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		const summaryReq = mocks.getStreamedCompletionText.mock.calls[0][0]
		expect(summaryReq).toHaveLength(5)
		expect(summaryReq[0].content).toContain('OLD1')
		expect(summaryReq[3].content).toContain('OLD4')
		expect(summaryReq[4].content).toContain('detailed summary')

		// The request that went out begins with the summary user message, then the
		// recent tail verbatim, then the new question.
		const sent = mocks.runChatLoop.mock.calls[mocks.runChatLoop.mock.calls.length - 1][0].messages
		expect(sent).toHaveLength(4)
		expect(sent[0].role).toBe('user')
		expect(sent[0].content).toContain('SUMMARY TEXT')
		expect(sent[0].content).toContain('continued from a previous conversation')
		expect(sent[0].content).not.toContain('scratchpad')
		expect(sent[1].content).toContain('recentQ')

		// The display transcript replaces the summarized bubbles with one boundary
		// and re-bases the surviving tail's restart indices onto the new history.
		expect(manager.displayMessages[0]).toMatchObject({ role: 'summary', content: 'SUMMARY TEXT' })
		const recentQDisplay = manager.displayMessages.find(
			(m) => m.role === 'user' && m.content === 'recentQ'
		)
		expect(recentQDisplay && 'index' in recentQDisplay ? recentQDisplay.index : undefined).toBe(1)
		// No report describes the new history, so the readable number re-estimates
		// the now-small compacted context.
		expect(manager.contextUsage).toBeUndefined()
	})

	it('carries folded-away message files on the summary', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockResolvedValue(
			'<analysis>s</analysis><summary>SUM</summary>'
		)
		const manager = new AIChatManager()
		seedForSummary(manager)
		const file = { name: 'notes.md', content: 'hello' }
		// The identical file on TWO folded turns (identical content registers under
		// one name) must carry as ONE summary entry.
		manager.displayMessages = manager.displayMessages.map((m, i) =>
			(i === 0 || i === 2) && m.role === 'user' ? { ...m, files: [file] } : m
		)

		await manager.sendRequest()

		// The summary display message carries the folded-away file once, the API
		// summary references it as still-readable, and the registry keeps its row.
		expect(manager.displayMessages[0]).toMatchObject({ role: 'summary', files: [file] })
		const sent = mocks.runChatLoop.mock.calls[mocks.runChatLoop.mock.calls.length - 1][0].messages
		expect(sent[0].content).toContain('notes.md')
		expect(sent[0].content).toContain('read_file')
		expect(manager.attachedFiles.messageAttached.map((f) => f.name)).toEqual(['notes.md'])
	})

	// A take_screenshot follow-up is a `user` message with no display counterpart
	// (appendPendingToolImages injects it). It must never become the tail
	// boundary: `messages` and `displayMessages` would then be sliced at
	// different turns and the cards in between would vanish from the transcript
	// while the model still sees them.
	it('never lands the tail boundary on a screenshot follow-up that has no display counterpart', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>SUMMARY TEXT</summary>')
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'OLD1' + 'a'.repeat(100_000) },
			{ role: 'assistant', content: 'OLD2' + 'b'.repeat(100_000) },
			{ role: 'user', content: 'OLD3' + 'c'.repeat(100_000) },
			{ role: 'assistant', content: 'toolTurn', tool_calls: [] as any },
			{ role: 'tool', content: 'Screenshot captured', tool_call_id: 't1' } as any,
			// the synthetic follow-up: user role, image parts, NO display entry
			{
				role: 'user',
				content: [
					{ type: 'text', text: 'Screenshot(s) of the app preview:' },
					{ type: 'image_url', image_url: { url: 'data:image/png;base64,AAAA' } }
				] as any
			},
			// sized so the tail budget breaks just above OLD3: the backward walk
			// stops at index 3, and the forward snap then lands on the synthetic
			// user message at 5 — the case this test exists for.
			{ role: 'assistant', content: 'afterShot' + 'g'.repeat(120_000) },
			{ role: 'user', content: 'recentQ' + 'h'.repeat(120_000) }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'old1', index: 0 },
			{ role: 'assistant', content: 'old2' },
			{ role: 'user', content: 'old3', index: 2 },
			{ role: 'assistant', content: 'afterShot' },
			{ role: 'user', content: 'recentQ', index: 7 }
		]
		manager.contextUsage = 110_000 // over the 0.8 * 128k trigger
		manager.instructions = 'next question'

		await manager.sendRequest()

		// Whatever survived summarization, the two views must agree: any assistant
		// turn the model can still see must still be visible to the user.
		const keptAfterShot = manager.messages.some(
			(m) => typeof m.content === 'string' && m.content.includes('afterShot')
		)
		const shownAfterShot = manager.displayMessages.some(
			(m) => m.role === 'assistant' && m.content.includes('afterShot')
		)
		expect(shownAfterShot).toBe(keptAfterShot)
	})

	it('falls back to drop-oldest when summarization fails', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		mocks.getStreamedCompletionText.mockRejectedValue(new Error('summary boom'))
		const manager = new AIChatManager()
		seedForSummary(manager)

		await manager.sendRequest()

		// Summarization was attempted, then the request still went out — via
		// drop-oldest, so no summary boundary anywhere.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(sent[0].content).not.toContain('continued from a previous conversation')
		expect(manager.displayMessages.some((m) => m.role === 'summary')).toBe(false)
	})

	it('skips summarization (drop-oldest) when the prefix is too small', async () => {
		mocks.getCurrentModel.mockReturnValue(anthropicModel)
		mocks.tryGetCurrentModel.mockReturnValue(anthropicModel)
		const manager = new AIChatManager()
		manager.messages = [
			{ role: 'user', content: 'a'.repeat(400_000) },
			{ role: 'assistant', content: 'b'.repeat(400_000) },
			{ role: 'user', content: 'c'.repeat(400) }
		]
		manager.contextUsage = 850_000
		manager.instructions = 'next question'

		await manager.sendRequest()

		// A two-message prefix isn't worth a summary round-trip.
		expect(mocks.getStreamedCompletionText).not.toHaveBeenCalled()
		expect(manager.displayMessages.some((m) => m.role === 'summary')).toBe(false)
	})

	it('does not drop-oldest compact when the user stops during summarization', async () => {
		mocks.getCurrentModel.mockReturnValue(gpt4oModel)
		mocks.tryGetCurrentModel.mockReturnValue(gpt4oModel)
		// The user hits Stop while the summary request is in flight: it aborts the
		// turn's controller and rejects.
		mocks.getStreamedCompletionText.mockImplementation(async (_msgs: any, ac: AbortController) => {
			ac.abort('user_cancelled')
			throw new Error('aborted')
		})
		// With the controller already aborted, the real request returns nothing;
		// mirror that so the turn takes the cancel/rollback path.
		mocks.runChatLoop.mockImplementation(async () => ({
			addedMessages: [],
			tokenUsage: { prompt: 0, completion: 0, total: 0 },
			lastIterationUsage: null,
			hitMaxIterations: false
		}))
		const manager = new AIChatManager()
		seedForSummary(manager)

		await manager.sendRequest()

		// Summarization was attempted and aborted, but the abort must NOT trigger a
		// destructive drop-oldest fallback: the full prefix survives and the unsent
		// turn is rolled back to the pre-send history (the head pair is still there).
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		expect(manager.messages).toHaveLength(6)
		expect(manager.messages[0].content).toContain('OLD1')
		expect(manager.displayMessages.some((m) => m.role === 'summary')).toBe(false)
	})
})

describe('AIChatManager manual compaction', () => {
	const model = { provider: 'openai', model: 'gpt-4o' }

	beforeEach(() => {
		localStorage.clear()
		vi.clearAllMocks()
		mocks.getCurrentModel.mockReturnValue(model)
		mocks.tryGetCurrentModel.mockReturnValue(model)
		// changeMode(GLOBAL) refreshes the selected skills; keep it a no-op here.
		mocks.listResource.mockResolvedValue([])
	})

	function seedExchange(manager: AIChatManager) {
		manager.messages = [
			{ role: 'user', content: 'q1' },
			{ role: 'assistant', content: 'a1' },
			{ role: 'user', content: 'q2' },
			{ role: 'assistant', content: 'a2' }
		]
		manager.displayMessages = [
			{ role: 'user', content: 'q1', index: 0 },
			{ role: 'assistant', content: 'a1' },
			{ role: 'user', content: 'q2', index: 2 },
			{ role: 'assistant', content: 'a2' }
		]
	}

	it('folds the whole history into a single summary boundary, keeping nothing verbatim', async () => {
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>MANUAL SUMMARY</summary>')
		const manager = new AIChatManager()
		seedExchange(manager)
		manager.contextUsage = 123
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat')

		await manager.compactManually()

		// The summarizer saw the entire history, then the summary instruction.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		const summaryReq = mocks.getStreamedCompletionText.mock.calls[0][0]
		expect(summaryReq).toHaveLength(5)
		expect(summaryReq[0].content).toBe('q1')
		expect(summaryReq[3].content).toBe('a2')
		expect(summaryReq[4].content).toContain('detailed summary')
		// The summarizer's output must stay capped at the budget reserved for the
		// summary: without it the model default applies.
		expect(mocks.getStreamedCompletionText.mock.calls[0][2]).toEqual({ maxTokensCap: 8000 })

		// Nothing kept verbatim: messages collapse to just the summary user message.
		expect(manager.messages).toHaveLength(1)
		expect(manager.messages[0].role).toBe('user')
		expect(manager.messages[0].content).toContain('MANUAL SUMMARY')
		expect(manager.messages[0].content).toContain('continued from a previous conversation')
		expect(manager.messages[0].content).not.toContain('<summary>')

		// The transcript shows one summary boundary in place of the old bubbles.
		expect(manager.displayMessages).toHaveLength(1)
		expect(manager.displayMessages[0]).toMatchObject({ role: 'summary', content: 'MANUAL SUMMARY' })

		expect(manager.contextUsage).toBeUndefined()
		expect(saveChat).toHaveBeenCalled()
		expect(mocks.sendUserToast).toHaveBeenCalledWith('Conversation compacted.')
		expect(manager.loading).toBe(false)
		expect(manager.compacting).toBe(false)
	})

	it('no-ops with a toast when there is nothing worth compacting', async () => {
		const manager = new AIChatManager()
		manager.messages = [{ role: 'user', content: 'only one' }]

		await manager.compactManually()

		expect(mocks.getStreamedCompletionText).not.toHaveBeenCalled()
		expect(mocks.sendUserToast).toHaveBeenCalledWith('Nothing to compact yet.')
		expect(manager.messages).toHaveLength(1)
	})

	it('leaves history untouched when the user stops mid-summary', async () => {
		mocks.getStreamedCompletionText.mockImplementation(async (_msgs: any, ac: AbortController) => {
			ac.abort('user_cancelled')
			throw new Error('aborted')
		})
		const manager = new AIChatManager()
		seedExchange(manager)

		await manager.compactManually()

		expect(manager.messages).toHaveLength(4)
		expect(manager.displayMessages.some((m) => m.role === 'summary')).toBe(false)
		// An abort is a user cancel, not a failure — no toast, no destructive change.
		expect(mocks.sendUserToast).not.toHaveBeenCalled()
		expect(manager.loading).toBe(false)
	})

	it('routes the /compact session command to manual compaction instead of the model', async () => {
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>VIA COMMAND</summary>')
		const manager = new AIChatManager()
		manager.isSessionChat = true
		seedExchange(manager)

		const sent = await manager.sendRequest({ instructions: '/compact', mode: AIMode.GLOBAL })

		// Consumed as a local command (true so the queue flush won't re-fire it),
		// without ever reaching the model loop...
		expect(sent).toBe(true)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		// ...it ran the summarizer and compacted in place, clearing the composer.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		expect(manager.displayMessages[0]).toMatchObject({ role: 'summary', content: 'VIA COMMAND' })
		expect(manager.instructions).toBe('')
	})

	it('auto-sends a message queued while compaction was running', async () => {
		mocks.getStreamedCompletionText.mockResolvedValue('<summary>S</summary>')
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.changeMode(AIMode.GLOBAL)
		seedExchange(manager)
		// A message typed while loading was true gets queued, not sent.
		manager.queuedMessage = 'follow-up question'

		await manager.compactManually()

		// Compaction ran once, then the queued message went out as a real turn.
		expect(mocks.getStreamedCompletionText).toHaveBeenCalledTimes(1)
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		const sent = mocks.runChatLoop.mock.calls[0][0].messages
		expect(sent[sent.length - 1].content).toContain('follow-up question')
		expect(manager.queuedMessage).toBe('')
	})

	it('routes the /clear session command to a fresh chat instead of the model', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		seedExchange(manager)

		const sent = await manager.sendRequest({ instructions: '/clear', mode: AIMode.GLOBAL })

		// Consumed as a local command (true so the queue flush won't re-fire it),
		// without ever reaching the model...
		expect(sent).toBe(true)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(mocks.getStreamedCompletionText).not.toHaveBeenCalled()
		// ...it reset the conversation and cleared the composer.
		expect(manager.displayMessages).toEqual([])
		expect(manager.messages).toEqual([])
		expect(manager.instructions).toBe('')
	})

	it('consumes a /clear flushed from the queue without re-queuing it', async () => {
		// A normal turn that commits cleanly, so its epilogue flushes the queue.
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.changeMode(AIMode.GLOBAL)
		seedExchange(manager)
		// `/clear` typed while the turn was streaming gets queued, not sent.
		manager.queuedMessage = '/clear'

		await manager.sendRequest({ instructions: 'a normal message', mode: AIMode.GLOBAL })

		// The committed turn's flush ran `/clear` (resetting the conversation) and,
		// because the command reports itself as consumed, did NOT restore it — so a
		// stale `/clear` can't re-fire and wipe the next conversation.
		expect(manager.queuedMessage).toBe('')
		expect(manager.displayMessages).toEqual([])
		expect(manager.messages).toEqual([])
	})

	it('does not intercept /clear outside session chat', async () => {
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		manager.isSessionChat = false

		await manager.sendRequest({ instructions: '/clear', mode: AIMode.GLOBAL })

		// Without the session-chat command surface, /clear is a normal message.
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
	})

	it('does not intercept /compact outside session chat', async () => {
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const message = { role: 'assistant' as const, content: 'done' }
			config.addedMessages?.push(message)
			return {
				addedMessages: [message],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})
		const manager = new AIChatManager()
		manager.isSessionChat = false

		await manager.sendRequest({ instructions: '/compact', mode: AIMode.GLOBAL })

		// Without the session-chat command surface, /compact is a normal message.
		expect(mocks.runChatLoop).toHaveBeenCalledTimes(1)
		expect(mocks.getStreamedCompletionText).not.toHaveBeenCalled()
	})

	it('shadows a selected skill that collides with a built-in command', () => {
		const manager = new AIChatManager()
		manager.globalSkills = [
			{
				path: 'u/admin/compact',
				name: 'compact',
				description: 'a skill that happens to be named compact'
			},
			{ path: 'u/admin/review-code', name: 'review-code', description: 'review code for bugs' }
		]

		// Built-ins come first and the colliding skill is dropped: the built-in
		// wins at execution too, so listing both would offer a row that cannot run.
		const names = manager.sessionCommands.map((c) => c.name)
		expect(names).toEqual(['compact', 'clear', 'review-code'])
		expect(manager.sessionCommands[0].description).toBe(
			'Summarize the conversation to free up context'
		)
	})
})

const assistantToolCall = (id: string): ChatCompletionMessageParam => ({
	role: 'assistant',
	content: '',
	tool_calls: [{ id, type: 'function', function: { name: 'do_thing', arguments: '{}' } }]
})
const toolResult = (id: string): ChatCompletionMessageParam => ({
	role: 'tool',
	tool_call_id: id,
	content: 'ok'
})

describe('AIChatManager sendRequest lifecycle', () => {
	beforeEach(() => {
		localStorage.clear()
		// The send path reads the current model (request logging + context window
		// lookup), so it must be a real object (the file-level beforeEach defaults
		// it to undefined). 'test-model' has no known window → compaction stays off.
		mocks.getCurrentModel.mockReturnValue({ model: 'test-model', provider: 'openai' })
	})

	it('restores the message to the composer when the model returns no output (#2)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		const restoreInstructions = vi.fn()
		manager.setAiChatInput({ restoreInstructions, focusInput: vi.fn() } as any)

		// Empty turn: the loop produces no messages and no display output.
		vi.mocked(runChatLoop).mockResolvedValue({
			addedMessages: [],
			tokenUsage: {} as any,
			lastIterationUsage: null,
			hitMaxIterations: false
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		// The empty user turn is rolled back out of the transcript...
		expect(manager.displayMessages.some((m) => m.role === 'user')).toBe(false)
		expect(manager.messages.some((m) => m.role === 'user')).toBe(false)
		// ...and its text is handed back to the composer.
		expect(restoreInstructions).toHaveBeenCalledWith('do a thing', [], [], [])
		expect(manager.loading).toBe(false)
	})

	it('restores the message when a completed turn produced only reasoning (#2)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		const restoreInstructions = vi.fn()
		manager.setAiChatInput({ restoreInstructions, focusInput: vi.fn() } as any)

		// The model finishes (no abort, no error) having emitted only reasoning —
		// nothing replayable as context, so the turn is as unsent as an empty one.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onReasoningStart?.()
			config.callbacks.onReasoningDelta?.('hmm...')
			config.callbacks.onMessageEnd()
			return {
				addedMessages: [],
				tokenUsage: {} as any,
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(manager.displayMessages).toHaveLength(0)
		expect(manager.messages.some((m) => m.role === 'user')).toBe(false)
		expect(restoreInstructions).toHaveBeenCalledWith('do a thing', [], [], [])
		expect(manager.loading).toBe(false)
	})

	it('does NOT restore on a normal turn that produced output', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		const restoreInstructions = vi.fn()
		manager.setAiChatInput({ restoreInstructions, focusInput: vi.fn() } as any)

		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onNewToken('hello')
			config.callbacks.onMessageEnd()
			return {
				addedMessages: [],
				tokenUsage: {} as any,
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(restoreInstructions).not.toHaveBeenCalled()
		expect(manager.displayMessages.some((m) => m.role === 'user')).toBe(true)
		expect(manager.displayMessages.some((m) => m.role === 'assistant')).toBe(true)
	})

	it('keeps the tool-paired prefix of a failed turn as context, dropping the dangling call (#3)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		// Completed round-trip for 'a', then started 'b' and failed before its result.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.addedMessages!.push(assistantToolCall('a'), toolResult('a'), assistantToolCall('b'))
			throw new Error('boom')
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		// 'a' round-trip retained as context; dangling 'b' dropped.
		const toolMsgs = manager.messages.filter((m) => m.role === 'tool')
		expect(toolMsgs).toHaveLength(1)
		const hasDanglingB = manager.messages.some(
			(m) => m.role === 'assistant' && (m as any).tool_calls?.some((c: any) => c.id === 'b')
		)
		expect(hasDanglingB).toBe(false)
		// The user message is flagged so the Retry affordance shows.
		const lastUser = [...manager.displayMessages].reverse().find((m) => m.role === 'user')
		expect((lastUser as any)?.error).toBe(true)
		expect(manager.loading).toBe(false)
	})

	it('retains the partial answer text when cancelled mid-response, so a follow-up continues (#3)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		// Model wrote part of an answer, then the user hit Stop (abort).
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onNewToken('Here is the partial ')
			config.callbacks.onNewToken('answer')
			config.abortController.abort()
			throw new Error('aborted')
		})

		manager.instructions = 'write a long thing'
		await manager.sendRequest()

		// The partial answer is carried as context for the next message.
		const assistant = manager.messages.find((m) => m.role === 'assistant')
		expect(assistant?.content).toBe('Here is the partial answer')
		// And it stays visible in the transcript.
		expect(manager.displayMessages.some((m) => m.role === 'assistant')).toBe(true)
		expect(manager.loading).toBe(false)
	})

	it('restores the message and clears the reasoning bubble when cancelled while only thinking (#3)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		const restoreInstructions = vi.fn()
		manager.setAiChatInput({ restoreInstructions, focusInput: vi.fn() } as any)

		// Model was still thinking (no answer text) when the user hit Stop.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onReasoningStart?.()
			config.callbacks.onReasoningDelta?.('still thinking...')
			config.abortController.abort()
			throw new Error('aborted')
		})

		manager.instructions = 'think hard'
		await manager.sendRequest()

		// Nothing usable was produced → treat as unsent: roll the turn back out
		// (user message + stuck-open reasoning bubble) and restore the composer.
		expect(manager.messages.some((m) => m.role === 'assistant')).toBe(false)
		expect(manager.displayMessages.some((m) => m.role === 'assistant')).toBe(false)
		expect(manager.displayMessages.some((m) => m.role === 'user')).toBe(false)
		expect(restoreInstructions).toHaveBeenCalledWith('think hard', [], [], [])
		expect(manager.loading).toBe(false)
	})

	it('keeps text flushed before a tool call when cancelled during the tool call (#3)', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		const restoreInstructions = vi.fn()
		manager.setAiChatInput({ restoreInstructions, focusInput: vi.fn() } as any)

		// When a tool call starts streaming after some answer text, the parsers
		// flush onMessageEnd early (capturing the text and resetting currentReply)
		// while the structured message carrying that text is only pushed at clean
		// stream end. If the user cancels during the tool call, chatRequest's
		// catch calls onMessageEnd again with an empty currentReply — the captured
		// text must survive that second call.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onNewToken('Partial from Claude')
			config.callbacks.onMessageEnd()
			config.abortController.abort()
			throw new Error('aborted')
		})

		manager.instructions = 'write a long thing'
		await manager.sendRequest()

		const assistant = manager.messages.find((m) => m.role === 'assistant')
		expect(assistant?.content).toBe('Partial from Claude')
		expect(restoreInstructions).not.toHaveBeenCalled()
		expect(manager.loading).toBe(false)
	})

	it('does not duplicate an already-committed answer when cancelled right after a completed message', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		// A message completed cleanly (structured message in addedMessages,
		// partialReply captured at its onMessageEnd), then the abort lands before
		// the next iteration produced anything — the stale partialReply must not
		// be committed a second time.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onNewToken('The full answer')
			config.addedMessages!.push({ role: 'assistant', content: 'The full answer' })
			config.callbacks.onMessageEnd()
			config.abortController.abort()
			throw new Error('aborted')
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		const assistants = manager.messages.filter((m) => m.role === 'assistant')
		expect(assistants).toHaveLength(1)
		expect(assistants[0]?.content).toBe('The full answer')
		expect(manager.loading).toBe(false)
	})

	it('does not re-commit the turn when a post-commit save throws', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		// Clean turn, but persisting it fails — the catch must not treat that as a
		// failed request and commit the collected messages a second time.
		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onNewToken('hello')
			config.addedMessages!.push({ role: 'assistant', content: 'hello' })
			config.callbacks.onMessageEnd()
			return {
				addedMessages: config.addedMessages!,
				tokenUsage: {} as any,
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})
		const saveChat = vi
			.spyOn(manager.historyManager, 'saveChat')
			.mockResolvedValueOnce(undefined) // save right after the user message
			.mockRejectedValueOnce(new Error('persist failed')) // post-commit save

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(saveChat).toHaveBeenCalledTimes(2)
		const assistants = manager.messages.filter((m) => m.role === 'assistant')
		expect(assistants).toHaveLength(1)
		// The request itself succeeded, so the user message is not flagged.
		const lastUser = [...manager.displayMessages].reverse().find((m) => m.role === 'user')
		expect((lastUser as any)?.error).toBeUndefined()
		expect(manager.loading).toBe(false)
	})

	it('removes the persisted chat when a rolled-back first turn empties the transcript', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		// saveChat no-ops on an empty transcript, so rolling back the only turn
		// must delete the chat entry persisted earlier in the turn instead.
		vi.mocked(runChatLoop).mockResolvedValue({
			addedMessages: [],
			tokenUsage: {} as any,
			lastIterationUsage: null,
			hitMaxIterations: false
		})
		const deletePastChat = vi.spyOn(manager.historyManager, 'deletePastChat')

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(manager.displayMessages).toHaveLength(0)
		expect(deletePastChat).toHaveBeenCalledWith(manager.historyManager.getCurrentChatId())
		expect(manager.loading).toBe(false)
	})
})

describe('AIChatManager background job completion', () => {
	const completed = (over: Record<string, unknown> = {}) =>
		({
			type: 'CompletedJob',
			id: 'job-1',
			success: true,
			canceled: false,
			result: [{ n: 1 }],
			duration_ms: 1234,
			logs: 'ran',
			...over
		}) as any

	beforeEach(() => {
		localStorage.clear()
		vi.clearAllMocks()
		mocks.getCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
	})

	// Drive a registered+detached job to completion through the public poller entry
	// (refreshBackgroundJobs polls immediately) and wait until the poller reports it.
	async function completeDetachedJob(manager: AIChatManager) {
		manager.markJobDetached('job-1')
		manager.refreshBackgroundJobs()
		await vi.waitFor(() => expect(manager.backgroundJobs[0]?.reported).toBe(true))
	}

	// A ChatJob carrying only its serializable resultFormat (no in-memory closure) —
	// exactly the shape a job has after being rehydrated from IndexedDB on reload.
	const datatableJob = {
		jobId: 'job-1',
		toolCallId: 'tc-1',
		kind: 'script' as const,
		label: 'SQL · main',
		workspace: 'ws',
		resultFormat: { kind: 'datatable' as const, datatableName: 'main' }
	}

	// Live, processToolCall clears isLoading when the launching tool returns. A card
	// restored from a mid-turn checkpoint never sees that return, so completing its job
	// is the only thing left that can stop it spinning.
	it('stops a restored card spinning when the poller completes its job', async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		manager.displayMessages = [
			{ role: 'tool', tool_call_id: 'tc-1', content: 'Running...', isLoading: true } as any
		]
		mocks.getJob.mockResolvedValue(completed({ result: [{ n: 1 }] }))

		await completeDetachedJob(manager)

		expect((manager.displayMessages[0] as any).isLoading).toBe(false)
	})

	// Streaming rides on a second endpoint; landing the job must not. A poll that always
	// fails would otherwise spend the failure budget and drain a job that finished, leaving
	// the card on "unreachable".
	it('completes a job whose updates endpoint keeps failing', async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		mocks.getJobUpdates.mockRejectedValue(new Error('updates unavailable'))
		mocks.getJob.mockResolvedValue(completed({ result: [{ n: 1 }] }))

		await completeDetachedJob(manager)

		expect(manager.backgroundJobs[0]?.status).toBe('success')
	})

	it('offers a job from another workspace as a draft instead of sending by itself', async () => {
		const manager = new AIChatManager()
		const input = { prependText: vi.fn().mockReturnValue(false), focusInput: vi.fn() }
		manager.setAiChatInput(input as unknown as Parameters<typeof manager.setAiChatInput>[0])
		manager.mode = AIMode.GLOBAL
		manager.messages = [
			{ role: 'user', content: 'run it' },
			{ role: 'assistant', content: 'started' }
		]
		manager.registerJob({ ...datatableJob, workspace: 'elsewhere' })
		mocks.getJob.mockResolvedValue(completed())

		await completeDetachedJob(manager)
		await vi.waitFor(() => expect(input.prependText).toHaveBeenCalled())

		expect(input.prependText.mock.calls[0][0]).toBe('A background job just finished.')
		expect(mocks.sendUserToast.mock.calls.at(-1)?.[0]).toContain('started in elsewhere')
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		// The result still rides the user's own send.
		expect(manager.pendingJobNotes).toHaveLength(1)
	})

	it('reconstructs the datatable result contract from the persisted resultFormat', async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		const applyToolStatus = vi.spyOn(manager, 'applyToolStatus')
		mocks.getJob.mockResolvedValue(completed({ result: [{ n: 1 }, { n: 2 }] }))

		await completeDetachedJob(manager)

		// No live closure is involved: the descriptor alone reshapes both the tool card
		// and the model note, so a job that detached and survived a reload still reports
		// the SQL contract (row count + shaped rows) rather than generic job output.
		expect(applyToolStatus).toHaveBeenCalledWith('tc-1', {
			content: 'Query returned 2 row(s)',
			result: JSON.stringify([{ n: 1 }, { n: 2 }], null, 2),
			isLoading: false
		})
		expect(manager.pendingJobNotes).toHaveLength(1)
		expect(manager.pendingJobNotes[0]).toContain('"rowCount": 2')
	})

	// Detaching persists while the card is still loading. Storing it as interrupted would
	// stick, because the patch a completed job merges in carries no error to clear.
	it("stores a detached job's card unsettled, so a later success is not left an error", async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		manager.applyToolStatus('tc-1', { content: 'running in background', isLoading: true })
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		manager.markJobDetached('job-1')
		await vi.waitFor(() => expect(saveChat).toHaveBeenCalled())

		const stored = (saveChat.mock.calls.at(-1)?.[0] as any[]).find((m) => m.tool_call_id === 'tc-1')
		expect(stored.error).toBeUndefined()
		expect(stored.content).toBe('running in background')
	})

	// A job still waiting inline is detached by the restore and polled like any other, so
	// its card is one the poller resolves too — storing it as interrupted sticks, for the
	// same reason an already-detached one would.
	it("stores an inline job's card unsettled, so a later success is not left an error", async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		manager.registerJob({ ...datatableJob, jobId: 'job-2', toolCallId: 'tc-2' })
		manager.applyToolStatus('tc-1', { content: 'running', isLoading: true })
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		// The other job reaching a terminal status is what fires the save; job-1 is still
		// inside its inline wait when it lands.
		manager.updateJob('job-2', { status: 'success' })
		await vi.waitFor(() => expect(saveChat).toHaveBeenCalled())

		const stored = (saveChat.mock.calls.at(-1)?.[0] as any[]).find((m) => m.tool_call_id === 'tc-1')
		expect(stored.error).toBeUndefined()
	})

	it('skips reconstruction and emits no note for a canceled detached job', async () => {
		const manager = new AIChatManager()
		manager.registerJob(datatableJob)
		const applyToolStatus = vi.spyOn(manager, 'applyToolStatus')
		mocks.getJob.mockResolvedValue(completed({ success: false, canceled: true }))

		await completeDetachedJob(manager)

		// A user cancel isn't a result to shape or a completion to announce.
		expect(manager.pendingJobNotes).toHaveLength(0)
		expect(manager.backgroundJobs[0]?.status).toBe('canceled')
		// The raw result, not the shaping this job's resultFormat would have applied — and no
		// `error`, which is what keeps the card off the failure styling.
		expect(applyToolStatus).toHaveBeenCalledWith('tc-1', {
			content: 'Background job canceled',
			result: expect.stringContaining('"n": 1'),
			logs: expect.anything(),
			isLoading: false
		})
	})

	it('falls back to the generic note when the job has no resultFormat', async () => {
		const manager = new AIChatManager()
		manager.registerJob({
			jobId: 'job-1',
			toolCallId: 'tc-1',
			kind: 'script',
			label: 'run',
			workspace: 'ws'
		})
		mocks.getJob.mockResolvedValue(completed())

		await completeDetachedJob(manager)

		expect(manager.pendingJobNotes).toHaveLength(1)
		expect(manager.pendingJobNotes[0]).toContain('Background job job-1 for "run" succeeded')
	})

	it('persists on the inline terminal transition and on review', async () => {
		const manager = new AIChatManager()
		manager.registerJob({
			jobId: 'job-1',
			toolCallId: 'tc-1',
			kind: 'script',
			label: 'run',
			workspace: 'ws'
		})
		const saveChat = vi.spyOn(manager.historyManager, 'saveChat').mockResolvedValue(undefined)

		// Inline completion reports through updateJob without ever detaching; the
		// terminal transition alone must write the tray or the job vanishes on reload.
		manager.updateJob('job-1', { status: 'running' })
		expect(saveChat).not.toHaveBeenCalled()
		manager.updateJob('job-1', { status: 'success' })
		await vi.waitFor(() => expect(saveChat).toHaveBeenCalledTimes(1))
		expect(saveChat.mock.calls[0][4]).toEqual([
			expect.objectContaining({ jobId: 'job-1', status: 'success' })
		])

		// Reviewing persists the flag; re-reviewing is a no-op (no extra write).
		manager.markJobsReviewed(['job-1'])
		await vi.waitFor(() => expect(saveChat).toHaveBeenCalledTimes(2))
		expect(saveChat.mock.calls[1][4]).toEqual([
			expect.objectContaining({ jobId: 'job-1', reviewed: true })
		])
		manager.markJobsReviewed(['job-1'])
		expect(saveChat).toHaveBeenCalledTimes(2)
	})
})

describe('DOM selector chips scoped by app path', () => {
	const domChips = (manager: AIChatManager) =>
		manager.contextManager.getSelectedContext().filter((c) => c.type === 'app_dom_selector')

	it('keeps same-selector chips from different apps and removes only the scoped one', () => {
		const manager = new AIChatManager()
		const cm = manager.contextManager
		const base = { selector: 'div.card', tagName: 'div' }
		cm.addSelectedDomElement({ ...base, appPath: 'f/app/a' })
		cm.addSelectedDomElement({ ...base, appPath: 'f/app/b' })
		// Same selector, different apps: both survive (dedup is per app path).
		expect(domChips(manager)).toHaveLength(2)

		// A selector-only removal would wipe both; scoping by appPath keeps app A's.
		cm.removeSelectedDomElement('div.card', 'f/app/b')
		const remaining = domChips(manager)
		expect(remaining).toHaveLength(1)
		expect(remaining[0].appPath).toBe('f/app/a')
	})

	it("a scoped clear (preview rebuild) drops only that app's chips", () => {
		const manager = new AIChatManager()
		const cm = manager.contextManager
		cm.addSelectedDomElement({ selector: 'h1', appPath: 'f/app/a', tagName: 'h1' })
		cm.addSelectedDomElement({ selector: 'button', appPath: 'f/app/b', tagName: 'button' })

		// App A rebuilding must not wipe app B's active selection.
		cm.clearSelectedDomElements('f/app/a')
		const remaining = domChips(manager)
		expect(remaining).toHaveLength(1)
		expect(remaining[0].appPath).toBe('f/app/b')

		// An unscoped clear (post-send / foreign reset) still drops everything.
		cm.clearSelectedDomElements()
		expect(domChips(manager)).toHaveLength(0)
	})

	it('unions DOM chips across inline prompts queued during one stream', () => {
		const manager = new AIChatManager()
		const cm = manager.contextManager
		cm.setSelectedDomElement({ selector: 'div.a', appPath: 'f/app', tagName: 'div' })
		const snapA = [...cm.getSelectedContext()]
		cm.setSelectedDomElement({ selector: 'div.b', appPath: 'f/app', tagName: 'div' })
		const snapB = [...cm.getSelectedContext()]

		// Two element-scoped inline prompts queued while a turn streams. The earlier
		// element's chip must survive so its instruction isn't retargeted to the later one.
		manager.queueMessage('make A red', [], snapA)
		manager.queueMessage('make B bigger', [], snapB)

		const queuedSelectors = (manager.queuedContext ?? [])
			.filter((c) => c.type === 'app_dom_selector')
			.map((c) => c.selector)
			.sort()
		expect(queuedSelectors).toEqual(['div.a', 'div.b'])
	})
})

// Guards the seam behind the open_preview(pipeline) fix: the pipeline editor
// registers build_pipeline_node / edit_pipeline_node asynchronously on mount, so
// open_preview must wait for that registration before returning or the model's
// next turn races the mount and hits "Unknown tool call".
describe('AIChatManager.waitForPipelineHelpers', () => {
	function fakePipelineHelpers(): PipelineAIChatHelpers {
		return {
			getFolder: () => 'f',
			hasDrafts: () => false,
			getPipelineContext: () => ({ folder: 'f', mode: 'edit', nodes: [], assets: [] }),
			getNodeBody: async () => undefined,
			proposeNode: async () => ({ path: '', detectedReads: [], detectedWrites: [] }),
			editNode: async () => ({ detectedReads: [], detectedWrites: [] }),
			removeProposedNode: async () => {},
			unconfiguredTriggers: async () => [],
			setNodeTrigger: async () => ({ path: '', replaced: false }),
			testNode: async () => undefined
		}
	}

	it('resolves true immediately when a pipeline editor is already registered', async () => {
		const manager = new AIChatManager()
		manager.setPipelineHelpers(fakePipelineHelpers())
		await expect(manager.waitForPipelineHelpers(undefined, 1000)).resolves.toBe(true)
	})

	it('resolves true once a pipeline editor registers', async () => {
		const manager = new AIChatManager()
		let outcome: boolean | undefined
		const wait = manager.waitForPipelineHelpers(undefined, 1000).then((v) => (outcome = v))
		await Promise.resolve()
		expect(outcome).toBeUndefined()
		manager.setPipelineHelpers(fakePipelineHelpers())
		await wait
		expect(outcome).toBe(true)
	})

	it('waits for the editor of the requested folder, not any editor', async () => {
		const manager = new AIChatManager()
		manager.setPipelineHelpers(fakePipelineHelpers())
		let outcome: boolean | undefined
		const wait = manager.waitForPipelineHelpers('sales', 1000).then((v) => (outcome = v))
		await Promise.resolve()
		expect(outcome).toBeUndefined()
		manager.setPipelineHelpers({ ...fakePipelineHelpers(), getFolder: () => 'sales' })
		await wait
		expect(outcome).toBe(true)
	})

	// The false result is the signal the open_preview handler needs: a backgrounded
	// session's editor never mounts, so it must report "tools unavailable" rather
	// than silently claim success.
	it('resolves false after the timeout when no editor ever registers', async () => {
		const manager = new AIChatManager()
		await expect(manager.waitForPipelineHelpers(undefined, 10)).resolves.toBe(false)
	})
})

describe('AIChatManager reasoning duration', () => {
	beforeEach(() => {
		localStorage.clear()
		mocks.getCurrentModel.mockReturnValue({ model: 'test-model', provider: 'openai' })
	})

	// The file-level hook only clears call records, so the clock spy below would
	// stay installed and freeze time for anything that runs after it.
	afterEach(() => {
		nowSpy?.mockRestore()
		nowSpy = undefined
	})

	let nowSpy: ReturnType<typeof vi.spyOn> | undefined

	function assistantDurations(manager: AIChatManager): (number | undefined)[] {
		return manager.displayMessages
			.filter((m) => m.role === 'assistant')
			.map((m) => (m as { reasoningDurationMs?: number }).reasoningDurationMs)
	}

	it('stops the clock at the first answer token, not at the end of the turn', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		let now = 1_000
		nowSpy = vi.spyOn(Date, 'now').mockImplementation(() => now)

		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			config.callbacks.onReasoningStart?.()
			config.callbacks.onReasoningDelta?.('weighing the options')
			now += 4_000
			config.callbacks.onNewToken('here is the answer')
			// The answer keeps streaming well past the end of thinking; none of it
			// may land in the duration.
			now += 9_000
			config.callbacks.onMessageEnd()
			return {
				addedMessages: [],
				tokenUsage: {} as any,
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(assistantDurations(manager)).toEqual([4_000])
	})

	it('times each reasoning pass of a tool-using turn independently', async () => {
		const manager = new AIChatManager()
		manager.changeMode(AIMode.ASK)
		manager.setAiChatInput({ restoreInstructions: vi.fn(), focusInput: vi.fn() } as any)

		let now = 1_000
		nowSpy = vi.spyOn(Date, 'now').mockImplementation(() => now)

		vi.mocked(runChatLoop).mockImplementation(async (config) => {
			// First pass reasons straight into a tool call — no answer token, so the
			// message boundary is where its thinking stops.
			config.callbacks.onReasoningDelta?.('which tool do I need')
			now += 3_000
			config.callbacks.onMessageEnd()
			// Tool execution must not be billed to either pass.
			now += 20_000
			config.callbacks.onReasoningDelta?.('now what does that result mean')
			now += 7_000
			config.callbacks.onNewToken('here is the answer')
			config.callbacks.onMessageEnd()
			return {
				addedMessages: [],
				tokenUsage: {} as any,
				lastIterationUsage: null,
				hitMaxIterations: false
			}
		})

		manager.instructions = 'do a thing'
		await manager.sendRequest()

		expect(assistantDurations(manager)).toEqual([3_000, 7_000])
	})
})

describe('AIChatManager cross-tab run seams', () => {
	// The whole cross-tab feature hangs off these two seams: `loading`'s edges
	// are the "running here" / "safe to re-read" signals, and the resolver is
	// the advisory lock. Reverting `loading` to a plain $state field would
	// silently disconnect every tab.
	it('reports loading transitions, and only transitions, through onRunningChanged', () => {
		const manager = new AIChatManager()
		const seen: boolean[] = []
		manager.onRunningChanged = (running) => seen.push(running)
		manager.loading = true
		manager.loading = true
		manager.loading = false
		manager.loading = false
		expect(seen).toEqual([true, false])
	})

	it('refuses a send while another tab holds the run, keeping the draft', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.runHeldElsewhereResolver = () => true

		const accepted = await manager.sendRequest({ instructions: 'race loser' })

		expect(accepted).toBe(false)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.loading).toBe(false)
		// restoreToInput falls back to the queued draft when no composer is
		// mounted, so the refused text must surface there rather than vanish.
		expect(manager.queuedMessage).toBe('race loser')
	})

	it.each([
		['at the start of the send', () => true],
		// Announced during the send's own awaits.
		['once it is under way', (reads: number) => reads > 1]
	])('keeps the pick of a refused prompt, refused %s', async (_, held) => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.mode = AIMode.GLOBAL
		let reads = 0
		manager.runHeldElsewhereResolver = () => held(++reads)
		const selection = element('div.prompt')

		manager.sendOrQueue('make it red', [selection])

		await vi.waitFor(() => expect(manager.queuedMessage).toBe('make it red'))
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.queuedContext).toEqual([selection])
	})

	// A synthetic (auto-resume) prompt is client-authored: a refusal must
	// release it rather than hand it back as a draft the user never wrote —
	// staged instructions would otherwise block every later auto-resume.
	it('releases a refused synthetic send instead of restoring it as a draft', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.runHeldElsewhereResolver = () => true
		manager.instructions = 'A background job just finished.'

		const accepted = await manager.sendRequest({ synthetic: true })

		expect(accepted).toBe(false)
		expect(manager.instructions).toBe('')
		expect(manager.queuedMessage).toBe('')
	})

	// The restore lanes carry no pastes, so a refusal must expand the tokens
	// into the text — dangling markers with the content gone otherwise.
	it('expands paste tokens into the text a refusal hands back', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.runHeldElsewhereResolver = () => true
		const paste = { id: 1, lines: 1, content: 'the pasted block' }

		await manager.sendRequest({
			instructions: `see ${makePasteToken(paste)}`,
			pastes: [paste]
		})

		expect(manager.queuedMessage).toBe('see the pasted block')
	})

	// The wrapper's check runs before the attachment upkeep awaits; a run
	// announced by another tab during that upkeep must still be refused before
	// the turn takes visible effect.
	it('refuses a run announced by another tab during the preflight awaits', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		let held = false
		manager.runHeldElsewhereResolver = () => held
		let releaseUpkeep: (() => void) | undefined
		vi.spyOn(manager.attachedFiles, 'refreshFolders').mockImplementation(
			() => new Promise<void>((resolve) => (releaseUpkeep = resolve))
		)

		const sending = manager.sendRequest({ instructions: 'racing turn' })
		await vi.waitFor(() => expect(manager.sendInFlight).toBe(true))
		held = true
		releaseUpkeep?.()

		expect(await sending).toBe(false)
		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.loading).toBe(false)
	})

	it('refuses a retry/edit while another tab holds the run, before mutating the transcript', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		manager.displayMessages = [
			{ role: 'user', content: 'original prompt', index: 0 },
			{ role: 'assistant', content: 'original reply' }
		] as DisplayMessage[]
		manager.messages = [
			{ role: 'user', content: 'original prompt' }
		] as ChatCompletionMessageParam[]
		manager.runHeldElsewhereResolver = () => true

		await manager.restartGeneration(0, 'edited prompt')

		expect(mocks.runChatLoop).not.toHaveBeenCalled()
		expect(manager.displayMessages).toHaveLength(2)
		expect(manager.messages).toHaveLength(1)
		// The edited text survives the refusal via restoreToInput's queued-draft
		// fallback.
		expect(manager.queuedMessage).toBe('edited prompt')
	})

	// A cross-tab catch-up re-reads the conversation on screen; the queued
	// draft is unsent user input (possibly the refusal's kept message) that
	// this non-switch reload must not destroy — while a real conversation
	// switch still drops it.
	it('keeps the queued draft when a catch-up reload preserves it', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		vi.spyOn(manager.historyManager, 'loadPastChat').mockResolvedValue({
			id: 'c1',
			actualMessages: [],
			displayMessages: [],
			title: '',
			lastModified: 1
		} as never)

		manager.queueMessage('kept across catch-up')
		await manager.loadPastChat('c1', { preserveQueue: true })
		expect(manager.queuedMessage).toBe('kept across catch-up')

		await manager.loadPastChat('c1')
		expect(manager.queuedMessage).toBe('')
	})
})

describe('AIChatManager tool views', () => {
	beforeEach(() => {
		vi.clearAllMocks()
		mocks.getCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
		mocks.tryGetCurrentModel.mockReturnValue({ provider: 'openai', model: 'gpt-4o' })
		clearWorkspaceRoleCache()
	})

	// Every mode assigns the private base separately. A missed site leaves it empty on a fresh
	// manager, which is what these catch — silently, since nothing throws on an empty tool set.
	it.each([
		AIMode.SCRIPT,
		AIMode.FLOW,
		AIMode.NAVIGATOR,
		AIMode.ASK,
		AIMode.API,
		AIMode.GLOBAL,
		AIMode.APP
	])('assembles tools for %s', async (mode) => {
		const manager = new AIChatManager()
		await manager.changeMode(mode)
		expect(manager.tools.length).toBeGreaterThan(0)
		expect(manager.availableTools.length).toBeGreaterThan(0)
	})

	const OPERATOR_WHOAMI = {
		username: 'op',
		email: 'admin@test',
		is_admin: false,
		is_super_admin: false,
		operator: true,
		groups: [],
		folders: [],
		folders_read: []
	}

	// The capability filter is unit-tested against a profile handed to it directly; what is
	// untested there is that the manager ever hands it one. This drives a real send and reads
	// the toolset off the request, so moving the resolve out of the pre-flight, or dropping
	// the rebuild when it lands, fails here rather than shipping an operator write tools.
	it('withholds write and preview tools from an operator for the whole request', async () => {
		onTestFinished(() => mocks.whoami.mockReset())
		mocks.whoami.mockResolvedValue(OPERATOR_WHOAMI)
		let sent: { tools: string[]; prompt: string; deployKinds: string[] } | undefined
		mocks.runChatLoop.mockImplementation(async (config: any) => {
			const deploy = config.tools.find((t: any) => t.def.function.name === 'deploy_workspace_item')
			sent = {
				tools: config.tools.map((t: any) => t.def.function.name),
				prompt: config.systemMessage.content,
				deployKinds: deploy?.def.function.parameters.properties.type.enum ?? []
			}
			return {
				addedMessages: [],
				tokenUsage: { prompt: 0, completion: 0, total: 0 },
				hitMaxIterations: false
			}
		})

		const manager = new AIChatManager()
		manager.isSessionChat = true
		await manager.sendRequest({ instructions: 'add a script', mode: AIMode.GLOBAL })

		expect(sent?.tools).toEqual(expect.arrayContaining(['list_workspace_items', 'run_script']))
		// Deploying ships — a draft can predate the role change — but only for the kinds an
		// operator's token can land.
		expect(sent?.deployKinds).toContain('schedule')
		expect(sent?.deployKinds).not.toContain('script')
		for (const withheld of ['write_script', 'test_run_script']) {
			expect(sent?.tools).not.toContain(withheld)
			// The prompt ships beside the tools, so the rebuild must have run after the
			// profile landed — otherwise it still instructs the model to call these.
			expect(sent?.prompt).not.toContain(withheld)
		}
	})

	// The list a session shows before its first send is the one that request will carry: until
	// the profile resolves that is reads only, never everything.
	it('offers no writes until the profile resolves, then only what it allows', async () => {
		onTestFinished(() => mocks.whoami.mockReset())
		const manager = new AIChatManager()
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		manager.configureGlobalMode()
		const names = () => manager.availableTools.map((t) => t.def.function.name)
		expect(names()).toContain('list_workspace_items')
		expect(names()).not.toContain('write_script')

		mocks.whoami.mockResolvedValue(OPERATOR_WHOAMI)
		await manager.refreshSessionAccess()
		expect(names()).not.toContain('write_script')
		expect(manager.systemMessage.content).not.toContain('write_script')
	})

	// Use is the user's own pick, so no profile resolves for it: the switch alone has to strip
	// the writes from the tools and the prompt, and hand them back on Build.
	it('ships only reads and runs in Use, and the writes again in Build', async () => {
		const manager = new AIChatManager()
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		await manager.refreshSessionAccess()
		manager.configureGlobalMode()
		const names = () => manager.availableTools.map((t) => t.def.function.name)
		expect(names()).toContain('write_script')

		manager.setWorkMode(AIWorkMode.USE)
		expect(names()).toEqual(expect.arrayContaining(['list_workspace_items', 'run_script']))
		expect(names()).not.toContain('write_script')
		expect(manager.systemMessage.content).not.toContain('write_script')

		manager.setWorkMode(AIWorkMode.BUILD)
		expect(names()).toContain('write_script')
		expect(manager.systemMessage.content).toContain('write_script')
	})

	// Which transition each posture offers is planModeController.test.ts's; what this pins is
	// that only `tools` follows the picker. `isSessionChat` is what offers plan mode at all.
	it('holds availableTools steady across the autonomy picker', async () => {
		const manager = new AIChatManager()
		manager.isSessionChat = true
		await manager.changeMode(AIMode.GLOBAL)

		const names = (tools: { def: { function: { name: string } } }[]) =>
			tools.map((t) => t.def.function.name)
		const before = names(manager.availableTools)
		expect(before).toEqual(expect.arrayContaining(['enter_plan_mode', 'exit_plan_mode']))

		manager.setAutonomyMode(AIAutonomyMode.YOLO)
		expect(names(manager.tools)).not.toContain('enter_plan_mode')
		expect(names(manager.availableTools)).toEqual(before)
	})

	it('offers the switch out of the mode the session is in, and switches only once called', async () => {
		const manager = new AIChatManager()
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		await manager.refreshSessionAccess()
		manager.configureGlobalMode()
		// The posture is persisted, and the test above leaves it on Yolo.
		manager.setAutonomyMode(AIAutonomyMode.DEFAULT)
		const shipped = () => manager.tools.map((t) => t.def.function.name)
		expect(shipped()).toContain('enter_use_mode')
		expect(shipped()).not.toContain('enter_build_mode')

		// Plan leaves through its plan's approval, and Yolo would answer the card for the user.
		manager.setWorkMode(AIWorkMode.PLAN)
		expect(shipped()).not.toContain('enter_use_mode')
		expect(shipped()).not.toContain('enter_build_mode')
		manager.setWorkMode(AIWorkMode.USE)
		manager.setAutonomyMode(AIAutonomyMode.YOLO)
		expect(shipped()).not.toContain('enter_build_mode')
		manager.setAutonomyMode(AIAutonomyMode.DEFAULT)

		const enterBuild = manager.tools.find((t) => t.def.function.name === 'enter_build_mode')
		expect(manager.workMode).toBe(AIWorkMode.USE)
		await enterBuild?.fn({} as any)
		expect(manager.workMode).toBe(AIWorkMode.BUILD)
		expect(manager.systemMessage.content).toContain('write_script')
	})

	// The card is the only consent the switch has: the picker can answer it by going where it
	// asked, and turning on Yolo must not approve it.
	it('resolves a pending switch card from the picker, and never from Yolo', async () => {
		const manager = new AIChatManager()
		manager.mode = AIMode.GLOBAL
		manager.isSessionChat = true
		manager.configureGlobalMode()
		manager.setAutonomyMode(AIAutonomyMode.DEFAULT)
		manager.setWorkMode(AIWorkMode.USE)

		const toPlan = manager.requestConfirmation('a', 'enter_build_mode')
		manager.setWorkMode(AIWorkMode.PLAN)
		await expect(toPlan).resolves.toBe(false)

		manager.setWorkMode(AIWorkMode.USE)
		const toBuild = manager.requestConfirmation('b', 'enter_build_mode')
		manager.setWorkMode(AIWorkMode.BUILD)
		await expect(toBuild).resolves.toBe(true)

		manager.setWorkMode(AIWorkMode.USE)
		const underYolo = manager.requestConfirmation('c', 'enter_build_mode')
		manager.setAutonomyMode(AIAutonomyMode.YOLO)
		await expect(underYolo).resolves.toBe(false)
	})
})
