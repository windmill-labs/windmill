<script lang="ts">
	import {
		FlowService,
		JobService,
		WorkspaceService,
		type Flow,
		type FlowModule,
		type TriggersCount,
		type WorkspaceDeployUISettings
	} from '$lib/gen'
	import {
		canWrite,
		defaultIfEmptyString,
		emptyString,
		urlParamsToObject,
		extractTagFromSharableHash,
		interpolateTag,
		isDynamicTag,
		isTagTemplate
	} from '$lib/utils'
	import { isDeployable, ALL_DEPLOYABLE } from '$lib/utils_deployable'

	import DetailPageLayout from '$lib/components/details/DetailPageLayout.svelte'
	import OnBehalfOfBadge from '$lib/components/details/OnBehalfOfBadge.svelte'
	import { goto } from '$lib/navigation'
	import { Badge as HeaderBadge, Alert } from '$lib/components/common'
	import MoveDrawer from '$lib/components/MoveDrawer.svelte'
	import RunForm from '$lib/components/RunForm.svelte'
	import type { PendingRun } from '$lib/components/details/pendingRun'
	import { processSecretArgs } from '$lib/components/secretArgUtils'
	import type { Schema } from '$lib/common'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import { enterpriseLicense, userStore, userWorkspaces, workspaceStore } from '$lib/stores'
	import { useEditRights } from '$lib/operatorWriteRights'
	import { PLAN_MODE_MESSAGES } from '$lib/components/copilot/chat/planModeMessages'
	import { sendUserToast } from '$lib/toast'
	import { flowHasUnlockedStep, retryFlowDeploy, retryKeepsRunAs } from '$lib/utils_retry_deploy'
	import DeployWorkspaceDrawer from '$lib/components/DeployWorkspaceDrawer.svelte'
	import SavedInputsV2 from '$lib/components/SavedInputsV2.svelte'
	import AIFormAssistant from '$lib/components/copilot/AIFormAssistant.svelte'
	import {
		FolderOpen,
		Archive,
		Trash,
		ChevronUpSquare,
		Loader2,
		GitFork,
		Play,
		History,
		Pen,
		Eye,
		HistoryIcon,
		LayoutDashboard
	} from 'lucide-svelte'

	import DetailPageHeader from '$lib/components/details/DetailPageHeader.svelte'
	import FlowGraphViewer from '$lib/components/FlowGraphViewer.svelte'
	import {
		createChatRawApp,
		createRawAppFromFlow
	} from '$lib/components/details/createRawAppFromScript'
	import BuildChatAppCard from '$lib/components/details/BuildChatAppCard.svelte'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import FlowGraphViewerStep from '$lib/components/FlowGraphViewerStep.svelte'
	import GfmMarkdown from '$lib/components/GfmMarkdown.svelte'
	import FlowHistory from '$lib/components/flows/FlowHistory.svelte'
	import Star from '$lib/components/Star.svelte'

	import { writable } from 'svelte/store'
	import InputSelectedBadge from '$lib/components/schema/InputSelectedBadge.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { onDestroy, tick, untrack } from 'svelte'
	import LogViewer from '$lib/components/LogViewer.svelte'
	import TriggersEditor from '$lib/components/triggers/TriggersEditor.svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import { setContext } from 'svelte'
	import TriggersBadge from '$lib/components/graph/renderers/triggers/TriggersBadge.svelte'
	import { Triggers } from '$lib/components/triggers/triggers.svelte'
	import FlowAssetsHandler, {
		initFlowGraphAssetsCtx
	} from '$lib/components/flows/FlowAssetsHandler.svelte'
	import { interceptNav } from '$lib/components/details/interceptNav'
	import {
		setOperatingWorkspace,
		useOperatingUser,
		useReadOnlyWorkspace,
		useOperatingWorkspaceHref
	} from '$lib/components/operatingWorkspace.svelte'
	import FlowChat from '$lib/components/flows/conversations/FlowChat.svelte'
	import { page } from '$app/state'
	import { slide } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'
	import CiTestResults from '$lib/components/CiTestResults.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import {
		buildForkEditUrl,
		editInForkAllowed,
		editInForkDescription,
		editInForkLabel,
		onEditInForkClick,
		openEditInFork
	} from '$lib/utils/editInFork'
	import { isCloudHosted } from '$lib/cloud'
	import EditInForkDialog from '$lib/components/gitModel/EditInForkDialog.svelte'
	import GitSaveMark from '$lib/components/gitModel/GitSaveMark.svelte'
	import ItemReviewComments from '$lib/components/gitModel/ItemReviewComments.svelte'
	import { gitModelState, gitModelStateReady } from '$lib/components/gitModel/gitModel.svelte'
	import { recentItems } from '$lib/components/home/recentItems.svelte'

	let {
		path: routePath,
		workspace,
		searchParams,
		locationHash = '',
		onNavigate = goto,
		active = true,
		embedded = false,
		pendingRun,
		onLoadState
	}: {
		/** The `[...path]` route segment: the flow's path. */
		path: string
		workspace: string | undefined
		/** Query of the URL this detail was opened at (`version`). */
		searchParams?: URLSearchParams
		/** `#`-fragment of that URL, carrying prefilled run args from `Run again`. */
		locationHash?: string
		onNavigate?: (url: string) => void | Promise<void>
		/** Gates the window-level Ctrl+Enter handler, so a hidden instance cannot steal it. */
		active?: boolean
		/** Rendered inside a page that is not the flow's own (an AI session preview tab), whose
		 * URL this must leave alone and which a cross-workspace link must not navigate away. */
		embedded?: boolean
		/** A chat tool call confirmed here rather than on its card. See {@link PendingRun}. */
		pendingRun?: PendingRun
		/** How the load ended, for a host that renders its own state around this page. */
		onLoadState?: (state: 'loaded' | 'not_found') => void
	} = $props()

	// Every workspace-scoped call below and in the drawers this page opens targets
	// `workspace`, not the nav store: a session views a flow in its own workspace.
	setOperatingWorkspace(() => workspace)

	// Roles are per-workspace, so every gate below asks about `workspace` rather than about
	// the one the browser is navigated to. Unresolved reads as unknown, which `canWrite`
	// refuses — the safe answer while a fork's `whoami` is still in flight.
	const operatingUser = useOperatingUser()
	// A ⌘-click opens these in a new tab, which only the query names the workspace for.
	const operatingHref = useOperatingWorkspaceHref()
	const actingUser = $derived(operatingUser.current)
	const editRights = useEditRights()
	const readOnly = useReadOnlyWorkspace()

	let flow: Flow | undefined = $state()
	// Derived, not assigned during the load: in a fork the acting user is looked up
	// asynchronously, and a value read after `getFlowByPath` resolves can land before that
	// lookup does. Assigned once, that leaves the page permanently read-only — `canWrite`
	// refuses an unknown user — with nothing to recompute it.
	const can_write = $derived(
		!!flow && !readOnly(workspace) && canWrite(flow.path, flow.extra_perms!, actingUser)
	)
	const promptForAi = $derived((flow?.schema?.prompt_for_ai as string | undefined) ?? '')
	let shareModal: ShareModal | undefined = $state()

	let scheduledForStr: string | undefined = $state(undefined)
	let invisible_to_owner: boolean | undefined = $state(undefined)
	let overrideTag: string | undefined = $state(undefined)
	let overrideTagNote: string | undefined = $state(undefined)
	// Tag carried over from 'Run again', pending the dynamic-tag check in loadFlow
	let carriedTag: string | undefined = undefined
	let inputSelected: 'saved' | 'history' | undefined = $state(undefined)
	let jsonView = $state(false)
	let deploymentInProgress = $state(false)
	let deploymentJobId: string | undefined = $state(undefined)

	let intervalId: number | undefined = undefined

	const triggersCount = writable<TriggersCount | undefined>(undefined)

	// Add triggers context store
	const triggersState = $state(
		new Triggers([
			{ type: 'webhook', path: '', isDraft: false },
			{ type: 'default_email', path: '', isDraft: false },
			{ type: 'cli', path: '', isDraft: false }
		])
	)
	setContext<TriggerContext>('TriggerContext', {
		triggersCount,
		simplifiedPoll: writable(false),
		showCaptureHint: writable(undefined),
		triggersState
	})

	setContext(
		'FlowGraphAssetContext',
		initFlowGraphAssetsCtx({ getModules: () => flow?.value.modules ?? [] })
	)

	// `${path}|${version}` so navigating between pinned and latest re-runs loadFlow.
	let previousLoadKey: string | undefined = $state(undefined)

	async function archiveFlow(): Promise<void> {
		await FlowService.archiveFlowByPath({
			workspace: workspace!,
			path,
			requestBody: { archived: !flow?.archived }
		})
		loadFlow()
	}

	async function deleteFlow(): Promise<void> {
		await FlowService.deleteFlowByPath({ workspace: workspace!, path })
		sendUserToast('Flow deleted')
		// Embedded, the host owns the tab: reloading lets it show that nothing is deployed
		// here, rather than opening Home beside a tab still showing the deleted flow.
		if (embedded) {
			loadFlow().then(
				() => onLoadState?.('loaded'),
				(e) => e?.status === 404 && onLoadState?.('not_found')
			)
		} else onNavigate('/')
	}

	async function loadTriggersCount() {
		$triggersCount = await FlowService.getTriggersCountOfFlow({
			workspace: workspace!,
			path
		})
	}

	async function loadTriggers(): Promise<void> {
		await triggersState.fetchTriggers(triggersCount, workspace, path, true)
	}

	let pinnedVersion: number | undefined = $state(undefined)

	async function loadFlow(): Promise<void> {
		const versionParam = searchParams?.get('version')
		const versionId = versionParam ? Number(versionParam) : NaN
		if (Number.isFinite(versionId)) {
			const versioned = await FlowService.getFlowVersion({
				workspace: workspace!,
				version: versionId
			})
			if (versioned.path !== path) {
				sendUserToast(`Flow version ${versionId} belongs to ${versioned.path}, not ${path}.`, true)
				onNavigate(`/flows/get/${versioned.path}?workspace=${workspace}&version=${versionId}`)
				return
			}
			flow = versioned
			pinnedVersion = versionId
		} else {
			flow = await FlowService.getFlowByPath({
				workspace: workspace!,
				path,
				withStarredInfo: true
			})
			pinnedVersion = undefined
		}
		// A carried non-template value equal to the resolution of the flow's own dynamic
		// tag for these args is not an override but the previous run's pinned resolution:
		// drop it so the backend re-resolves from the (possibly edited) args. A differing
		// value is a genuine user override and a template re-resolves at push, so both stay.
		if (
			carriedTag &&
			isDynamicTag(flow.tag) &&
			!isTagTemplate(carriedTag) &&
			interpolateTag(flow.tag ?? '', workspace!, args) === carriedTag
		) {
			if (overrideTag === carriedTag) {
				overrideTag = undefined
				overrideTagNote = `tag ${flow.tag} is resolved at run time, so the previous run's tag ${carriedTag} was not applied`
			}
			carriedTag = undefined
		}
		if (!flow.path.startsWith(`u/${actingUser?.username}`) && flow.path.split('/').length > 2) {
			invisible_to_owner = flow.visible_to_runner_only
		}
		// Opened from a session's preview tab, it was the session's doing, not a visit.
		if (!embedded) {
			recentItems.record(workspace!, {
				kind: 'flow',
				path: flow.path,
				summary: flow.summary,
				via: 'view'
			})
		}
		intervalId && clearInterval(intervalId)
		deploymentInProgress = flow.lock_error_logs == ''
		if (deploymentInProgress) {
			intervalId = setInterval(syncer, 500)
		}
	}

	let isValid = $state(true)
	let loading = $state(false)

	let retryingDeploy = $state(false)
	async function retryDeploy(): Promise<void> {
		retryingDeploy = true
		try {
			await retryFlowDeploy(workspace!, path, flow?.version_id)
			await loadFlow()
		} catch (e) {
			sendUserToast(`Could not retry the deployment: ${e?.body ?? e?.message ?? e}`, true)
		} finally {
			retryingDeploy = false
		}
	}

	async function syncer(): Promise<void> {
		if (flow) {
			const status = await FlowService.getFlowDeploymentStatus({
				workspace: workspace!,
				path: flow.path
			})
			if (status.lock_error_logs == undefined || status.lock_error_logs != '') {
				deploymentInProgress = false
				deploymentJobId = undefined
				flow.lock_error_logs = status.lock_error_logs
				clearInterval(intervalId)
			} else if (status.job_id) {
				deploymentJobId = status.job_id
			}
		}
	}

	async function runFlow(
		scheduledForStr: string | undefined,
		args: Record<string, any>,
		invisibleToOwner: boolean | undefined,
		overrideTag: string | undefined
	) {
		// Taken before the round trip below: the call this press answers is the one it was
		// pressed under, and a call settled meanwhile — declined, then another proposed for
		// this same flow — must not be answered with a job it never asked for.
		const call = pendingRun
		loading = true
		const scheduledFor = scheduledForStr ? new Date(scheduledForStr).toISOString() : undefined
		try {
			const params = {
				workspace: workspace!,
				invisibleToOwner,
				requestBody: args,
				scheduledFor,
				tag: overrideTag,
				skipPreprocessor: true
			}
			// A pinned version runs as shown, not the latest deployed one.
			let run =
				pinnedVersion !== undefined
					? await JobService.runFlowByVersion({ ...params, version: pinnedVersion })
					: await JobService.runFlowByPath({ ...params, path })
			// The call asked for this run; it follows the job rather than starting one, and
			// shows it in place of this page — so navigating here as well would leave two
			// surfaces open on the same job.
			if (!call?.adopt(run, args, flow?.schema ?? {}))
				await onNavigate('/run/' + run + '?workspace=' + workspace)
		} finally {
			loading = false
		}
	}

	async function runFlowForChat(
		userMessage: string,
		conversationId: string,
		additionalInputs?: Record<string, any>
	): Promise<string> {
		// A chat flow's inputs reach the job straight from the composer, with no RunForm in
		// between to mint a secret as it is typed — so this is the only place a value the
		// schema marks `password` can become a reference. Without it the literal is stored in
		// the job's arguments, where anyone who can read the run can read it. Idempotent, so a
		// reference that was already minted costs a walk and no round trip.
		const requestBody = await processSecretArgs(
			{ user_message: userMessage, ...(additionalInputs ?? {}) },
			flow?.schema as Schema | undefined,
			workspace
		)
		const run = await JobService.runFlowByPath({
			workspace: workspace!,
			path,
			memoryId: conversationId,
			requestBody,
			skipPreprocessor: true
		})
		return run
	}

	let args: Record<string, any> | undefined = $state(undefined)

	// Read once on purpose: these args seed the form, so tracking the fragment would
	// overwrite what the user has typed whenever it changes.
	let hash = untrack(() => locationHash)
	if (hash.length > 1) {
		try {
			let searchParams = new URLSearchParams(hash.slice(1))
			carriedTag = extractTagFromSharableHash(searchParams)
			overrideTag = carriedTag
			let params = [...Object.entries(urlParamsToObject(searchParams))].map(([k, v]) => [
				k,
				JSON.parse(v)
			])
			args = Object.fromEntries(params)
		} catch (e) {
			console.error('Was not able to transform hash as args', e)
		}
	}
	// A chat call confirmed here opens its form on what the chat proposed. Read at init like
	// the hash above, and for the same reason; the host remounts this page when the call
	// changes, so a tab already open on this flow still builds its form from the new one.
	if (pendingRun) args = { ...untrack(() => pendingRun.proposedArgs) }

	let canAuthorFlow = $derived(editRights.roleCanAuthor('flow'))
	const caps = $derived(editRights.capabilities)

	let editInForkDialog: EditInForkDialog | undefined = $state()
	// Under the Git model, live is changed only through a review: Edit starts a fork.
	const editsInFork = $derived.by(() => {
		const state = gitModelState(workspace)
		return !!state?.enabled && !state.fork
	})
	const gitModelKnown = $derived(!workspace || gitModelState(workspace) !== undefined)

	async function editOnceGitModelKnown(e: Event | undefined, url: string) {
		e?.preventDefault()
		if (!workspace) return
		if (!(await gitModelStateReady(workspace))) {
			sendUserToast('Could not reach the server: try Edit again', true)
			return
		}
		await tick()
		if (editsInFork) editInForkDialog?.open()
		else await onNavigate(url)
	}

	let moveDrawer: MoveDrawer | undefined = $state()
	let deploymentDrawer: DeployWorkspaceDrawer | undefined = $state()
	let runForm: RunForm | undefined = $state()

	// The dev workspace's editor is not one the session panel can host, so from a preview tab
	// it opens in a new browser tab, as the session editors' own entry does.
	function editInFork(e: Event | undefined, itemPath: string) {
		if (!embedded) {
			return onEditInForkClick(e, 'flow', itemPath, { hasHref: true, prodWorkspace: workspace })
		}
		const m = e as MouseEvent | undefined
		if (m && (m.metaKey || m.ctrlKey || m.shiftKey || m.altKey || (m.button ?? 0) !== 0)) return
		e?.preventDefault()
		return openEditInFork('flow', itemPath, workspace)
	}

	function getMainButtons(flow: Flow | undefined, args: object | undefined) {
		const buttons: any = []

		if (flow && canAuthorFlow) {
			buttons.push({
				label: 'Fork',
				description: `Start a new flow from a copy of this one`,
				placement: { dropdownOf: 'Edit' },
				buttonProps: {
					href: operatingHref(`/flows/add?template=${flow.path}`),
					onClick: interceptNav(onNavigate, `/flows/add?template=${flow.path}`),
					variant: 'subtle',
					unifiedSize: 'md',
					disabled: !showEditButtons,
					startIcon: GitFork
				}
			})
		}

		// A fork made here would not be a branch: with the model on, Edit makes the fork.
		if (
			flow &&
			caps.code &&
			!isCloudHosted() &&
			gitModelKnown &&
			!editsInFork &&
			editInForkAllowed(workspace, $userWorkspaces)
		) {
			buttons.push({
				label: editInForkLabel(workspace, $userWorkspaces),
				description: editInForkDescription('flow', workspace, $userWorkspaces),
				placement: { dropdownOf: 'Edit' },
				buttonProps: {
					href: buildForkEditUrl('flow', flow.path, workspace),
					onClick: (e: Event | undefined) => editInFork(e, flow.path),
					unifiedSize: 'md',
					variant: !showEditButtons ? 'default' : 'subtle',
					startIcon: Pen
				}
			})
		}

		if (!flow) {
			return buttons
		}

		buttons.push({
			label: `Runs`,
			buttonProps: {
				href: operatingHref(`/runs/${flow.path}`),
				onClick: interceptNav(onNavigate, `/runs/${flow.path}`),
				unifiedSize: 'md',
				variant: 'subtle',
				startIcon: Play
			}
		})

		buttons.push({
			label: `History`,
			placement: 'menu',
			buttonProps: {
				onClick: () => flowHistory?.open(),
				unifiedSize: 'md',
				variant: 'subtle',
				startIcon: History
			}
		})

		// A chat-mode flow gets the chat template rather than a form over its inputs. It holds no
		// inline code, so authoring raw apps is enough, as on the sidebar card. The form app starts
		// from the full template, not the builder one a compose-only role deploys.
		const chat = !!flow?.value?.chat_input_enabled
		const canBuildApp = chat
			? editRights.roleCanAuthor('raw_app')
			: canAuthorFlow && can_write && caps.apps === 'full'
		if (flow && canBuildApp) {
			buttons.push({
				label: chat ? 'Build chat app' : 'Build app',
				placement: 'menu',
				alwaysPlaced: true,
				buttonProps: {
					onClick: async () => {
						const app = chat
							? createChatRawApp({
									path: flow.path,
									runType: 'flow',
									summary: flow.summary,
									schema: flow.schema
								})
							: createRawAppFromFlow(flow.path, flow.summary, flow.schema)
						// The raw app editor reads the payload from sessionStorage on mount.
						sessionStorage.setItem('rawAppImport', JSON.stringify(app))
						await onNavigate('/apps_raw/add')
					},
					unifiedSize: 'md',
					variant: 'subtle',
					disabled: !showEditButtons,
					startIcon: LayoutDashboard
				}
			})
		}

		if (!flow || !canAuthorFlow || !can_write) {
			return buttons
		}

		buttons.push({
			label: 'Edit',
			buttonProps: {
				href: editsInFork || !gitModelKnown ? undefined : operatingHref(`/flows/edit/${path}`),
				onClick: editsInFork
					? () => editInForkDialog?.open()
					: gitModelKnown
						? interceptNav(onNavigate, `/flows/edit/${path}`)
						: (e?: Event) => editOnceGitModelKnown(e, `/flows/edit/${path}`),
				variant: 'accent',
				unifiedSize: 'md',
				disabled: !can_write || !showEditButtons,
				startIcon: Pen
			}
		})
		return buttons
	}

	let deployUiSettings: WorkspaceDeployUISettings | undefined = $state(undefined)

	async function getDeployUiSettings() {
		if (!$enterpriseLicense) {
			deployUiSettings = ALL_DEPLOYABLE
			return
		}
		let settings = await WorkspaceService.getPublicSettings({ workspace: workspace! })
		deployUiSettings = settings.deploy_ui ?? ALL_DEPLOYABLE
	}
	getDeployUiSettings()

	function getMenuItems(
		flow: Flow | undefined,
		deployUiSettings: WorkspaceDeployUISettings | undefined
	) {
		if (!flow || !canAuthorFlow) return []

		const menuItems: any = []

		if (showEditButtons) {
			menuItems.push({
				label: 'Move/Rename',
				onclick: () => moveDrawer?.openDrawer(flow?.path ?? '', flow?.summary, 'flow'),
				Icon: FolderOpen
			})
		}

		// A flow-composing role opens this menu; audit logs stay behind their own visibility flag.
		if (caps.visibility.audit_logs) {
			menuItems.push({
				label: 'Audit logs',
				Icon: Eye,
				href: operatingHref(`/audit_logs?resource=${flow.path}`),
				onclick: interceptNav(onNavigate, `/audit_logs?resource=${flow.path}`)
			})
		}

		if (isDeployable('flow', flow?.path ?? '', deployUiSettings) && caps.flows === 'full') {
			menuItems.push({
				label: 'Deploy to staging/prod',
				onclick: () => deploymentDrawer?.openDrawer(flow?.path ?? '', 'flow'),
				Icon: ChevronUpSquare
			})
		}

		if (can_write && showEditButtons) {
			menuItems.push({
				label: 'Deployments',
				onclick: () => flowHistory?.open(),
				Icon: HistoryIcon
			})
			menuItems.push({
				label: flow.archived ? 'Unarchive' : 'Archive',
				onclick: () => flow?.path && archiveFlow(),
				Icon: Archive,
				color: 'red'
			})
			menuItems.push({
				label: 'Delete',
				onclick: () => flow?.path && deleteFlow(),
				Icon: Trash,
				color: 'red'
			})
		}
		return menuItems
	}

	onDestroy(() => {
		intervalId && clearInterval(intervalId)
	})

	function onKeyDown(event: KeyboardEvent) {
		// Several instances can be mounted at once (a session keeps hidden tabs
		// mounted), and each one listens on the window: only the visible one runs.
		// `defaultPrevented` keeps anything nearer that already claimed the key — the chat
		// composer's send, a drawer's Escape — from also reaching the form.
		if (!active || event.defaultPrevented) return
		switch (event.key) {
			case 'Enter':
				if (event.ctrlKey || event.metaKey) {
					if (isValid) {
						event.preventDefault()
						runForm?.run()
					} else {
						sendUserToast('Please fix errors before running', true)
					}
				}
				break
		}
	}
	let stepDetail: FlowModule | string | undefined = $state(undefined)
	let subflowPathChain: string[] | undefined = $state(undefined)
	let rightPaneSelected = $state('saved_inputs')
	let savedInputsV2: SavedInputsV2 | undefined = $state(undefined)
	let detailLayout: DetailPageLayout | undefined = $state(undefined)
	let flowHistory: FlowHistory | undefined = $state(undefined)
	let path = $derived(routePath ?? '')

	let topSectionHeight = $state(0)
	let paneHeight = $state(0)
	let flowGraphHeight = $state(0)

	let graphMinHeight = $derived.by(() => {
		if (!topSectionHeight || !paneHeight) return 400
		const availableHeight = paneHeight - topSectionHeight - 1 // Account for the separator between the top section and the graph
		return Math.max(400, availableHeight)
	})

	$effect(() => {
		const cliTrigger = triggersState.triggers.find((t) => t.type === 'cli')
		if (cliTrigger) {
			cliTrigger.extra = {
				cliCommand: `wmill flow run ${flow?.path} -d '${JSON.stringify(args)}'`
			}
		}
	})
	$effect(() => {
		// `$userStore`, not the acting user: this asks whether the session is authenticated at
		// all, which is global. Waiting on the acting user instead would hold the load for a
		// fork's `whoami`, and never load it at all if that lookup failed.
		if (workspace && $userStore && routePath) {
			const versionParam = searchParams?.get('version') ?? ''
			const loadKey = `${workspace}|${path}|${versionParam}`
			if (previousLoadKey !== loadKey) {
				previousLoadKey = loadKey
				untrack(() => {
					// A path with no deployed flow rejects here, which is the normal state of a
					// draft the user has not deployed — reported so a host can say so in place
					// rather than leaving the page blank on an unhandled rejection.
					loadFlow().then(
						() => onLoadState?.('loaded'),
						(e) => {
							if (onLoadState && e?.status === 404) onLoadState('not_found')
							else sendUserToast('Could not load flow: ' + (e?.body ?? e?.message ?? e), true)
						}
					)
					loadTriggersCount()
					loadTriggers()
				})
			}
		}
	})
	let showEditButtons = $state(false)
	let mainButtons = $derived(getMainButtons(flow, args))
	let chatInputEnabled = $derived(flow?.value?.chat_input_enabled ?? false)
</script>

<svelte:window onkeydown={onKeyDown} />
<DeployWorkspaceDrawer bind:this={deploymentDrawer} />
<ShareModal bind:this={shareModal} source="detail" />
<MoveDrawer
	bind:this={moveDrawer}
	on:update={async (e) => {
		await onNavigate('/flows/get/' + e.detail + `?workspace=${workspace}`)
		loadFlow()
	}}
/>
{#if flow}
	<FlowHistory bind:this={flowHistory} path={flow.path} onHistoryRestore={loadFlow} />
	{#if editsInFork && workspace}
		<EditInForkDialog
			bind:this={editInForkDialog}
			{workspace}
			workspaceName={$userWorkspaces.find((w) => w.id === workspace)?.name ?? workspace}
			itemKind="flow"
			itemPath={flow.path}
			itemLabel={flow.summary || flow.path.split('/').pop() || flow.path}
		/>
	{/if}
{/if}

<DetailPageLayout
	bind:this={detailLayout}
	bind:selected={rightPaneSelected}
	isOperator={!caps.code}
	forceSmallScreen={chatInputEnabled}
	isChatMode={chatInputEnabled}
	flow_json={{
		value: flow?.value,
		summary: flow?.summary,
		description: flow?.description,
		schema: flow?.schema
	}}
>
	{#snippet header({ wide }: { wide: boolean })}
		<DetailPageHeader
			{wide}
			ownsPageHeader={!embedded}
			on:seeTriggers={() => {
				detailLayout?.showTriggers()
			}}
			{mainButtons}
			menuItems={getMenuItems(flow, deployUiSettings)}
			onShare={flow && canAuthorFlow
				? () => shareModal?.openDrawer(flow?.path ?? '', 'flow')
				: undefined}
			bind:errorHandlerMuted={
				() => flow?.ws_error_handler_muted ?? false,
				(v) => {
					if (flow !== undefined) flow.ws_error_handler_muted = v
				}
			}
			scriptOrFlowPath={flow?.path ?? ''}
			itemKind="flow"
			errorHandlerKind={readOnly(workspace) ? undefined : 'flow'}
			tag={flow?.tag ?? ''}
			labels={flow?.labels}
			inheritedLabels={flow?.inherited_labels}
			summary={flow?.summary}
			path={flow?.path}
			onSaved={can_write
				? async (newPath) => {
						if (newPath !== flow?.path) {
							await onNavigate(`/flows/get/${newPath}?workspace=${workspace}`)
						} else {
							loadFlow()
						}
					}
				: undefined}
		>
			{#snippet name_marks()}
				<!-- Favorites are the sidebar's, which lists the navigation workspace only. -->
				{#if workspace && flow && workspace === $workspaceStore}
					<Star kind="flow" path={flow.path} summary={flow.summary} />
				{/if}
			{/snippet}
			{#snippet trigger_badges()}
				<TriggersBadge
					showOnlyWithCount={true}
					showDraft={false}
					{path}
					newItem={false}
					isFlow
					selected={rightPaneSelected == 'triggers'}
					onSelect={async (triggerIndex: number) => {
						detailLayout?.showTriggers()
						await tick()
						triggersState.selectedTriggerIndex = triggerIndex
					}}
					small={false}
				/>
			{/snippet}
			<GitSaveMark {workspace} path={flow?.path} />
			<OnBehalfOfBadge
				onBehalfOf={flow?.on_behalf_of}
				onBehalfOfEmail={flow?.on_behalf_of_email}
				kind="flow"
			/>
			{#if flow?.value?.priority != undefined}
				<div class="hidden md:block">
					<HeaderBadge color="blue" variant="outlined" size="xs">
						{`Priority: ${flow?.value?.priority}`}
					</HeaderBadge>
				</div>
			{/if}
			{#if flow?.value?.concurrent_limit != undefined && flow?.value?.concurrency_time_window_s != undefined}
				<div class="hidden md:block">
					<HeaderBadge color="gray" variant="outlined" size="xs">
						{`Concurrency limit: ${flow?.value?.concurrent_limit} runs every ${flow?.value?.concurrency_time_window_s}s`}
					</HeaderBadge>
				</div>
			{/if}
		</DetailPageHeader>
	{/snippet}
	{#snippet form({ graphInline }: { graphInline: boolean })}
		<div class="px-3">
			<NoDirectDeployAlert onUpdateCanEditStatus={(v) => (showEditButtons = v)} />
		</div>
		{#if flow}
			<div class="flex flex-col h-full bg-surface divide-y" bind:clientHeight={paneHeight}>
				<div bind:clientHeight={topSectionHeight} class={twMerge(chatInputEnabled ? 'h-full' : '')}>
					<div
						class={twMerge(
							'w-full flex flex-col',
							chatInputEnabled ? 'h-full min-h-0' : 'max-w-3xl p-6 min-h-[300px] justify-center',
							'mx-auto'
						)}
					>
						<!-- The chat reaches the edges of the pane, so the notices above it carry their
						     own padding. `contents` leaves the form layout exactly as it was. -->
						<!-- Top spacing hangs off the first notice, not the wrapper: `{#if}` leaves a
						     comment anchor behind, so an empty wrapper is not `:empty` and its own
						     padding would show as a gap above a chat with nothing to announce. -->
						<div
							class={chatInputEnabled ? 'flex flex-col px-3 [&>*:first-child]:mt-3' : 'contents'}
						>
							{#if flow?.path}
								<CiTestResults path={flow.path} kind="flow" />
							{/if}
							<ItemReviewComments {workspace} kind="flow" path={flow?.path} />

							{#if flow?.archived}
								<Alert type="error" title="Archived">This flow was archived</Alert>
								<div class="h-4"></div>
							{/if}

							{#if pinnedVersion !== undefined}
								<Alert type="info" title="Viewing pinned version {pinnedVersion}">
									This is a historical version of the flow, not the latest.
									<a
										class="underline"
										href="/flows/get/{path}?workspace={workspace}"
										onclick={interceptNav(onNavigate, `/flows/get/${path}`)}
									>
										View latest
									</a>
								</Alert>
								<div class="h-4"></div>
							{/if}

							<!-- In chat mode the description belongs to the chat, which shows it under the
							     empty transcript. -->
							{#if !chatInputEnabled && !emptyString(flow?.description)}
								<div class="p-4 rounded-md bg-surface-secondary">
									<GfmMarkdown
										md={defaultIfEmptyString(flow?.description, 'No description')}
										noPadding
									/>
								</div>
								<div class="h-4"></div>
							{/if}

							{#if deploymentInProgress}
								<div class="pb-4" transition:slide={{ duration: 150 }}>
									<HeaderBadge color="yellow">
										<Loader2 size={12} class="inline animate-spin mr-1" />
										Deployment in progress
										{#if deploymentJobId}
											<a
												href="/run/{deploymentJobId}?workspace={workspace}"
												class="underline"
												target="_blank">view job</a
											>
										{/if}
									</HeaderBadge>
								</div>
							{/if}
							{#if flow.lock_error_logs && flow.lock_error_logs != ''}
								<Alert
									type="error"
									title="Deployment failed"
									actions={can_write &&
									canAuthorFlow &&
									showEditButtons &&
									retryKeepsRunAs(actingUser, flow) &&
									flowHasUnlockedStep(flow) &&
									pinnedVersion === undefined &&
									!flow.archived
										? [
												{
													label: 'Retry deployment',
													onClick: retryDeploy,
													loading: retryingDeploy
												}
											]
										: undefined}
								>
									<p>
										The dependencies of some steps could not be locked. Runs already use this
										version: a step without a lock may fail, the others use the lock they have.
									</p>
									<LogViewer content={flow.lock_error_logs} isLoading={false} tag={undefined} />
								</Alert>
								<div class="h-4"></div>
							{/if}
						</div>

						{#if chatInputEnabled}
							<!-- Chat Layout with Sidebar -->
							<FlowChat
								onRunFlow={runFlowForChat}
								{deploymentInProgress}
								path={flow?.path ?? ''}
								description={flow?.description}
								inputSchema={flow?.schema}
								flowModules={flow?.value?.modules}
								wideLayout
								frame="none"
								openConversation={page.url.searchParams.get('conversation') ?? undefined}
							>
								{#snippet sidebarFooter({ expanded })}
									{#if workspace && flow}
										<BuildChatAppCard
											kind="flow"
											path={flow.path}
											{workspace}
											{expanded}
											summary={flow.summary}
											schema={flow.schema}
											{onNavigate}
										/>
									{/if}
								{/snippet}
							</FlowChat>
						{:else}
							{@const hasSchema =
								flow.schema && Object.keys(flow.schema.properties ?? {}).length > 0}
							<!-- Normal Mode: Form Layout -->
							<div class="flex flex-col align-left">
								{#if hasSchema || inputSelected || pendingRun}
									<div
										class="flex flex-row justify-between min-h-12"
										transition:slide={{ duration: 150 }}
									>
										<div class="flex flex-row items-start gap-2">
											{#if pendingRun}
												<InputSelectedBadge
													inputSelected="pending_run"
													onReject={() => pendingRun.decline()}
												/>
											{/if}
											<InputSelectedBadge
												onReject={() => {
													savedInputsV2?.resetSelected()
												}}
												{inputSelected}
											/>
										</div>

										<!-- Not offered while the form refuses writes: each side of this
										     toggle mounts what the other unmounts, and a `password` field
										     mints a variable from the literal it opens on. The form stays on
										     whichever side it is already showing, read-only. -->
										{#if hasSchema && !pendingRun?.planModeActive}
											<Toggle
												bind:checked={jsonView}
												size="xs"
												options={{
													right: 'JSON',
													rightTooltip: 'Fill args from JSON'
												}}
												lightMode
											/>
										{/if}
									</div>
								{/if}

								{#snippet aiAssistant()}
									{#if Object.keys(flow?.schema?.properties ?? {}).length > 0}
										<AIFormAssistant
											instructions={promptForAi}
											onEditInstructions={can_write && canAuthorFlow
												? () => onNavigate(`/flows/edit/${flow?.path}`)
												: undefined}
											runnableType="flow"
											path={flow?.path}
										/>
									{/if}
								{/snippet}
								{#if promptForAi}
									{@render aiAssistant()}
								{/if}

								<RunForm
									bind:scheduledForStr
									bind:invisible_to_owner
									bind:overrideTag
									{overrideTagNote}
									syncArgsToUrl={!embedded}
									viewKeybinding
									{loading}
									autofocus
									detailed={false}
									bind:isValid
									runnable={flow}
									runAction={runFlow}
									runRefusal={pendingRun?.planModeActive
										? PLAN_MODE_MESSAGES.runFormRefused
										: undefined}
									bind:args
									schedulable={!pendingRun}
									bind:this={runForm}
									{jsonView}
									actions={promptForAi ? undefined : aiAssistant}
								/>
							</div>

							<div class="pt-4 flex flex-col gap-1 w-full items-end">
								<span class="text-2xs text-secondary">
									Edited <TimeAgo date={flow.edited_at ?? ''} noSeconds /> by {flow.edited_by}
								</span>
							</div>
						{/if}
					</div>
				</div>
				{#if graphInline}
					<div class="grow min-h-0">
						<FlowGraphViewer
							triggerNode={true}
							download
							{flow}
							bind:subflowPathChain
							noSide={true}
							minHeight={graphMinHeight}
							on:select={(e) => {
								if (e.detail) {
									stepDetail = e.detail
									rightPaneSelected = 'flow_step'
								} else {
									stepDetail = undefined
									rightPaneSelected = 'saved_inputs'
								}
							}}
							on:triggerDetail={(e) => {
								detailLayout?.showTriggers()
							}}
							noBorder={true}
						/>
					</div>
				{/if}
			</div>
		{/if}
	{/snippet}
	{#snippet save_inputs()}
		<SavedInputsV2
			bind:this={savedInputsV2}
			schema={flow?.schema}
			{jsonView}
			flowPath={flow?.path}
			{isValid}
			args={args ?? {}}
			bind:inputSelected
			on:selected_args={(e) => {
				const nargs = JSON.parse(JSON.stringify(e.detail))
				args = nargs
				if (jsonView) {
					runForm?.syncJsonEditor()
				}
			}}
		/>
	{/snippet}

	{#snippet flow_step({ onBack }: { onBack?: () => void })}
		{#if flow}
			{#if stepDetail}
				<FlowGraphViewerStep schema={flow.schema} {stepDetail} {subflowPathChain} {onBack} />
			{/if}
		{/if}
	{/snippet}
	{#snippet triggers()}
		{#if flow}
			<TriggersEditor
				{args}
				runnableVersion={flow.version_id?.toString()}
				initialPath={flow.path}
				currentPath={flow.path}
				noEditor={true}
				newItem={false}
				isFlow={true}
				schema={flow.schema}
				isDeployed={true}
				noCapture={true}
				isEditor={false}
				chatMode={chatInputEnabled}
			/>
		{/if}
	{/snippet}

	{#snippet flow_graph()}
		{#if flow}
			<div class="h-full overflow-auto" bind:clientHeight={flowGraphHeight}>
				<FlowGraphViewer
					triggerNode={true}
					download
					{flow}
					bind:subflowPathChain
					noSide={true}
					noBorder
					minHeight={flowGraphHeight}
					on:select={(e) => {
						if (e.detail) {
							stepDetail = e.detail
							rightPaneSelected = 'flow_step'
						} else {
							stepDetail = undefined
							rightPaneSelected = 'saved_inputs'
						}
					}}
					on:triggerDetail={(e) => {
						detailLayout?.showTriggers()
					}}
				/>
			</div>
		{/if}
	{/snippet}
</DetailPageLayout>

<FlowAssetsHandler
	modules={flow?.value.modules ?? []}
	enableDbExplore
	enablePathScriptAndFlowAssets
/>
