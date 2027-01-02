<script lang="ts">
	import { goto } from '$lib/navigation'
	import { page } from '$app/stores'
	import { isCloudHosted } from '$lib/cloud'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import { Alert, Button, SecondsInput, Section, Skeleton, Tab, Tabs } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'

	import DeployToSetting from '$lib/components/DeployToSetting.svelte'
	import RemoteDeployTargetSetting from '$lib/components/RemoteDeployTargetSetting.svelte'
	import DevWorkspaceSetting from '$lib/components/DevWorkspaceSetting.svelte'
	import ErrorOrRecoveryHandler from '$lib/components/ErrorOrRecoveryHandler.svelte'
	import {
		cloneHandlerDraft,
		handlerDraftFromStored,
		handlerDraftToStored,
		type HandlerDraft
	} from '$lib/components/handlerDraft.svelte'
	import PageHeaderContent from '$lib/components/PageHeaderContent.svelte'
	import { WORKSPACE_SETTINGS_PATH } from '$lib/components/sessions/previewPaths'
	import OpenInSessionButton, {
		type OpenInSessionSource
	} from '$lib/components/sessions/OpenInSessionButton.svelte'
	import ScriptPicker from '$lib/components/ScriptPicker.svelte'

	import Tooltip from '$lib/components/Tooltip.svelte'
	import WorkspaceUserSettings from '$lib/components/settings/WorkspaceUserSettings.svelte'
	import ForkMemberSettings from '$lib/components/settings/ForkMemberSettings.svelte'
	import SettingsPageHeader from '$lib/components/settings/SettingsPageHeader.svelte'
	import MemberWorkspaceSettings from '$lib/components/settings/MemberWorkspaceSettings.svelte'
	import {
		WORKSPACE_SETTINGS_SECTION_GROUPS,
		type WorkspaceSectionId,
		workspaceSettingsSectionId
	} from '$lib/components/workspaceSettings/workspaceSettingsSections'
	import {
		FolderService,
		OauthService,
		SlackAgentsService,
		WorkspaceService,
		SettingService,
		type AIConfig,
		type GetCopilotSettingsStateResponse,
		type InstanceAISummary,
		type GetSettingsResponse
	} from '$lib/gen'
	import type { GuestUsage, WorkspaceWebhookEventType } from '$lib/gen'
	import { apiPath } from '$lib/apiPathParams'
	import { $WorkspaceWebhookEventType as webhookEventTypeSchema } from '$lib/gen/schemas.gen'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import { webhookEventPresets } from '$lib/components/workspaceSettings/webhookEventPresets'
	import {
		enterpriseLicense,
		superadmin,
		userStore,
		userWorkspaces,
		usersWorkspaceStore,
		workspaceStore,
		isCriticalAlertsUIOpen
	} from '$lib/stores'
	import { switchWorkspace } from '$lib/storeUtils'
	import { sendUserToast } from '$lib/toast'
	import { clone, emptyString, encodeState, hasUnsavedChanges } from '$lib/utils'
	import { downloadViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'
	import { ArrowLeft, ExternalLink, Slack, Target } from 'lucide-svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import {
		pageHeader,
		type PageHeaderSection,
		type PageHeaderSubpage
	} from '$lib/components/pageHeaderRegistry.svelte'
	import SidebarNavigation from '$lib/components/common/sidebar/SidebarNavigation.svelte'

	import PremiumInfo from '$lib/components/settings/PremiumInfo.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import Popover from '$lib/components/Popover.svelte'
	import SlackChannelAgents from '$lib/components/workspaceSettings/SlackChannelAgents.svelte'

	import ChangeWorkspaceName from '$lib/components/settings/ChangeWorkspaceName.svelte'
	import ChangeWorkspaceId from '$lib/components/settings/ChangeWorkspaceId.svelte'
	import ChangeWorkspaceColor from '$lib/components/settings/ChangeWorkspaceColor.svelte'
	import CloudQuotas from '$lib/components/settings/CloudQuotas.svelte'
	import {
		convertBackendSettingsToFrontendSettings,
		type S3ResourceSettings
	} from '$lib/workspace_settings'
	import ConnectionSection from '$lib/components/ConnectionSection.svelte'
	import AISettings from '$lib/components/workspaceSettings/AISettings.svelte'
	import SharedUiSettings from '$lib/components/workspaceSettings/SharedUiSettings.svelte'
	import StorageSettings from '$lib/components/workspaceSettings/StorageSettings.svelte'
	import VolumeStorageSettings from '$lib/components/workspaceSettings/VolumeStorageSettings.svelte'
	import GitSyncSection from '$lib/components/git_sync/GitSyncSection.svelte'
	import Trashbin from '$lib/components/settings/Trashbin.svelte'
	import { onDestroy, tick, untrack } from 'svelte'
	import SettingsSearchInput from '$lib/components/instanceSettings/SettingsSearchInput.svelte'
	import type { SearchableSettingItem } from '$lib/components/instanceSettings'
	import {
		buildWorkspaceSearchableItems,
		sectionHeaderProps,
		settingAnchor,
		settingCardProps,
		settingKey,
		workspaceSetting
	} from '$lib/components/workspaceSettings/workspaceSettings'
	import { resource } from 'runed'
	import NativeOAuthCallback from '$lib/components/triggers/native/NativeOAuthCallback.svelte'
	import type { NativeServiceName } from '$lib/gen'
	import DbtSettings, {
		convertDbtSettingsFromBackend,
		type DbtSettingsType
	} from '$lib/components/workspaceSettings/DbtSettings.svelte'
	import DucklakeSettings, {
		convertDucklakeSettingsFromBackend,
		type DucklakeSettingsType
	} from '$lib/components/workspaceSettings/DucklakeSettings.svelte'
	import UnsavedConfirmationModal from '$lib/components/common/confirmationModal/UnsavedConfirmationModal.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import {
		archiveSessionsForWorkspace,
		countSessionsForWorkspace,
		deleteSessionsForWorkspace,
		reconcileAfterWorkspaceChange
	} from '$lib/components/sessions/sessionState.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { workspaceIsFork } from '$lib/utils/workspaceHierarchy'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import SlackAppSetup from '$lib/components/common/slack/SlackAppSetup.svelte'
	import {
		SLACK_SOCKET_MODE_LABEL,
		SLACK_SOCKET_MODE_TOOLTIP
	} from '$lib/components/common/slack/slackAppManifest'
	import { validateWebhookUrl, validateEncryptionKey } from '$lib/validators/workspaceSettings'
	import DataTableSettings, {
		convertDataTableSettingsFromBackend,
		type DataTableSettingsType
	} from '$lib/components/workspaceSettings/DataTableSettings.svelte'
	import WorkspaceDependenciesSettings from '$lib/components/workspaceSettings/WorkspaceDependenciesSettings.svelte'
	import SettingsFooter from '$lib/components/workspaceSettings/SettingsFooter.svelte'
	import WorkspaceRulesets from '$lib/components/workspaceSettings/WorkspaceRulesets.svelte'
	import SettingCard from '$lib/components/instanceSettings/SettingCard.svelte'
	import WorkspaceSettingsYaml from '$lib/components/workspaceSettings/WorkspaceSettingsYaml.svelte'
	import { loadCopilot } from '$lib/components/copilot/loadCopilot'

	let slackInitialPath: string = $state('')
	let slackScriptPath: string = $state('')
	let teamsInitialPath: string = $state('')
	let teamsScriptPath: string = $state('')
	let slack_team_name: string | undefined = $state()
	let slack_connection_notice: string | undefined = $state()
	let slack_connection_kind: string | undefined = $state()
	let teams_team_id: string | undefined = $state()
	let teams_team_name: string | undefined = $state()

	// Workspace archive/delete cascade to the workspace's client-side AI sessions
	// (archive → archive, delete → delete) via reconcileSessionsLifecycle. The
	// confirmation modals warn how many sessions are affected first.
	let archiveConfirmOpen = $state(false)
	let deleteConfirmOpen = $state(false)
	let affectedSessionCount = $state(0)
	// A root workspace has no parent to fall back on, so archiving or deleting it asks for its
	// ID typed out; a fork is disposable and keeps the one-click confirm.
	let typedWorkspaceId = $state('')

	async function openArchiveConfirm() {
		affectedSessionCount = await countSessionsForWorkspace($workspaceStore ?? '')
		typedWorkspaceId = ''
		archiveConfirmOpen = true
	}
	async function openDeleteConfirm() {
		affectedSessionCount = await countSessionsForWorkspace($workspaceStore ?? '')
		typedWorkspaceId = ''
		deleteConfirmOpen = true
	}
	async function doArchiveWorkspace() {
		const ws = $workspaceStore ?? ''
		// Land on the parent workspace if this is a fork and the parent is still
		// accessible — otherwise fall back to the workspace picker.
		const parentId = $userWorkspaces.find((w) => w.id === ws)?.parent_workspace_id
		const parentStillAccessible = !!(parentId && $userWorkspaces.find((w) => w.id === parentId))
		await WorkspaceService.archiveWorkspace({ workspace: ws })
		sendUserToast(`Archived workspace ${ws}`)
		// Best-effort client cleanup: a local IndexedDB failure must not strand the
		// user on the just-archived workspace. The reconcile also refreshes the
		// workspace list (dropping the archived one) so the parent-accessible check
		// below — captured before the archive — still routes correctly.
		try {
			await archiveSessionsForWorkspace(ws)
			await reconcileAfterWorkspaceChange()
		} catch (e) {
			console.error('Session cleanup after workspace archive failed', e)
		}
		if (parentStillAccessible && parentId) {
			switchWorkspace(parentId)
			await goto('/')
		} else {
			workspaceStore.set(undefined)
			usersWorkspaceStore.set(undefined)
			await goto('/user/workspaces')
		}
	}
	async function doDeleteWorkspace() {
		const ws = $workspaceStore ?? ''
		await WorkspaceService.deleteWorkspace({ workspace: ws })
		sendUserToast(`Deleted workspace ${ws}`)
		// Best-effort client cleanup — must not block navigation off the deleted
		// workspace if a local IndexedDB op throws.
		try {
			await deleteSessionsForWorkspace(ws)
			await reconcileAfterWorkspaceChange()
		} catch (e) {
			console.error('Session cleanup after workspace delete failed', e)
		}
		workspaceStore.set(undefined)
		usersWorkspaceStore.set(undefined)
		await goto('/user/workspaces')
	}
	let useCustomSlackApp: boolean = $state(false)
	// Opt-in: Slack refuses a connection asking for a scope its app doesn't declare. An agent's page
	// links here with `agents=true`.
	let slackAgents = $state($page.url.searchParams.get('agents') === 'true')
	let slackAppType: 'instance' | 'workspace' = $state('instance')
	// Agents answer only once Windmill can verify Slack's requests with the signing secret of the
	// app the workspace connects through.
	let slackSigningSecret: string = $state('')
	let slackSigningSecretSet: boolean = $state(false)
	let slackAppToken: string = $state('')
	let slackAppTokenSet: boolean = $state(false)
	// Socket Mode is on while an app-level token is saved, or once switched on during setup.
	let slackSocketModeChoice: boolean | undefined = $state(undefined)
	let slackSocketMode = $derived(slackSocketModeChoice ?? slackAppTokenSet)
	const slackAgentsStatus = resource(
		() => (slackAgents ? $workspaceStore : undefined),
		async (workspace) =>
			workspace ? await SlackAgentsService.getSlackAgentsStatus({ workspace }) : undefined
	)

	// Anyone the slack_bot folder is shared with, past the groups Windmill itself grants it to,
	// can read the bot token.
	const SLACK_BOT_PRODUCT_GROUPS = ['g/slack', 'g/error_handler', 'g/variable_expiration_handler']
	const slackBotTokenReaders = resource(
		() => (slack_team_name && $workspaceStore ? $workspaceStore : undefined),
		async (workspace) => {
			if (!workspace) return []
			try {
				const folder = await FolderService.getFolder({ workspace, name: 'slack_bot' })
				const names = [...folder.owners, ...Object.keys(folder.extra_perms ?? {})]
				return [...new Set(names)].filter((n) => !SLACK_BOT_PRODUCT_GROUPS.includes(n))
			} catch {
				return []
			}
		}
	)

	// Keep slackAppType and useCustomSlackApp in sync
	$effect(() => {
		if (slackAppType === 'workspace') {
			useCustomSlackApp = true
		} else {
			useCustomSlackApp = false
		}
	})
	let slackOAuthClientId: string = $state('')
	let slackOAuthClientSecret: string = $state('')
	let slackOAuthConfigLoaded: boolean = $state(false)
	let itemKind: 'flow' | 'script' = $state('flow')
	let plan: string | undefined = $state(undefined)
	let customer_id: string | undefined = $state(undefined)
	let webhook: string | undefined = $state(undefined)
	// undefined sends every event type
	let webhookEvents: WorkspaceWebhookEventType[] | undefined = $state(undefined)
	const webhookEventItems = webhookEventTypeSchema.enum.map((value) => ({ label: value, value }))
	function toggleWebhookEventPreset(events: readonly WorkspaceWebhookEventType[]) {
		const current = webhookEvents ?? []
		webhookEvents = events.every((e) => current.includes(e))
			? current.filter((e) => !events.includes(e))
			: [...current, ...events.filter((e) => !current.includes(e))]
	}
	function webhookPresetSelectedCount(events: readonly WorkspaceWebhookEventType[]) {
		return events.filter((e) => webhookEvents?.includes(e)).length
	}
	let customizeWebhookEvents = $state(false)
	// A partly selected category can only be read in the per-event list.
	$effect(() => {
		if (
			webhookEventPresets.some((p) => {
				const n = webhookPresetSelectedCount(p.events)
				return n > 0 && n < p.events.length
			})
		) {
			customizeWebhookEvents = true
		}
	})
	const noErrorHandler = handlerDraftFromStored(
		'error',
		undefined,
		'script',
		{},
		{
			emptySelected: 'slack'
		}
	)
	let errorHandlerDraft: HandlerDraft = $state(cloneHandlerDraft(noErrorHandler))
	let errorHandlerMutedOnCancel: boolean | undefined = $state(undefined)
	let errorHandlerMutedOnUserPath: boolean | undefined = $state(undefined)
	let errorHandlerMutedOnUiRuns: boolean = $state(false)
	let successHandlerScriptPath: string | undefined = $state(undefined)
	const noVariableExpirationHandler = handlerDraftFromStored('variableExpiration', undefined)
	let variableExpirationDraft: HandlerDraft = $state(cloneHandlerDraft(noVariableExpirationHandler))
	let variableExpirationMutedOnUserPath: boolean = $state(false)
	// The sweep's default when the stored handler has no `notify_before_secs`.
	const defaultNotifyBeforeSecs = 24 * 3600
	let variableExpirationNotifyBeforeSecs: number = $state(defaultNotifyBeforeSecs)
	let variableExpirationRemindEverySecs: number | undefined = $state(undefined)
	// The sweep runs every 5 minutes, so shorter intervals count as 5 minutes.
	let variableExpirationRuns = $derived(
		variableExpirationRemindEverySecs
			? Math.ceil(
					variableExpirationNotifyBeforeSecs / Math.max(variableExpirationRemindEverySecs, 300)
				)
			: 1
	)
	let criticalAlertUIMuted: boolean | undefined = $state(undefined)
	let initialCriticalAlertUIMuted: boolean | undefined = $state(undefined)
	let publicAppRateLimitPerMinute: number | undefined = $state(undefined)
	let guestUsage: GuestUsage | undefined = $state(undefined)
	// A guest JWT is verified against one key: a PEM public key, or a JWKS URL. The
	// type picks which field is live; the other is cleared on save.
	let guestJwtKeyType = $state<'pem' | 'jwks'>('pem')
	let guestJwtPublicKey: string = $state('')
	let guestJwtJwksUrl: string = $state('')
	let initialGuestJwtPublicKey: string = $state('')
	let initialGuestJwtJwksUrl: string = $state('')
	// The pair actually saved: only the selected type's field, trimmed. The unselected
	// one is empty, so switching type and saving clears what was there.
	let effectiveGuestJwt = $derived({
		pem: guestJwtKeyType === 'pem' ? guestJwtPublicKey.trim() : '',
		jwks: guestJwtKeyType === 'jwks' ? guestJwtJwksUrl.trim() : ''
	})
	// Whether the deployment can have guests at all; off, the card offers no guest key to
	// configure. The backend decides; the hostname stands in until it has answered.
	let guestsAvailable = $derived.by(() => guestUsage?.available ?? !isCloudHosted())
	let initialPublicAppRateLimitPerMinute: number | undefined = $state(undefined)

	let hasInstanceAiConfig = $state(false)
	let usesInstanceAiConfig = $state(false)
	let instanceAiSummary: InstanceAISummary | undefined = $state(undefined)
	let aiInitialConfig: AIConfig | undefined = $state(undefined)
	let aiSettingsComponent: AISettings | undefined = $state(undefined)
	let hasAiSettingsChanges = $state(false)
	// Track initial deploy settings for unsaved changes detection
	let initialDeployUiSettings: {
		include_path: string[]
		include_type: {
			scripts: boolean
			flows: boolean
			apps: boolean
			resources: boolean
			variables: boolean
			secrets: boolean
			triggers: boolean
		}
	} = $state({
		include_path: [],
		include_type: {
			scripts: true,
			flows: true,
			apps: true,
			resources: true,
			variables: true,
			secrets: true,
			triggers: true
		}
	})

	// Track initial webhook for unsaved changes detection
	let initialWebhook: string | undefined = $state(undefined)
	let initialWebhookEvents: WorkspaceWebhookEventType[] | undefined = $state(undefined)

	// Track initial encryption key for unsaved changes detection
	let initialEditedWorkspaceEncryptionKey: string | undefined = $state(undefined)

	// Track initial error handler settings for unsaved changes detection
	let initialErrorHandlerDraft: HandlerDraft = $state(cloneHandlerDraft(noErrorHandler))
	let initialErrorHandlerMutedOnCancel: boolean | undefined = $state(undefined)
	let initialErrorHandlerMutedOnUserPath: boolean | undefined = $state(undefined)
	let initialErrorHandlerMutedOnUiRuns: boolean = $state(false)

	// Track initial success handler for unsaved changes detection
	let initialSuccessHandlerScriptPath: string | undefined = $state(undefined)

	// Track initial variable expiration handler for unsaved changes detection
	let initialVariableExpirationDraft: HandlerDraft = $state(
		cloneHandlerDraft(noVariableExpirationHandler)
	)
	let initialVariableExpirationMutedOnUserPath: boolean = $state(false)
	let initialVariableExpirationNotifyBeforeSecs: number = $state(defaultNotifyBeforeSecs)
	let initialVariableExpirationRemindEverySecs: number | undefined = $state(undefined)

	let s3ResourceSettings: S3ResourceSettings = $state({
		resourceType: 's3',
		resourcePath: undefined,
		publicResource: undefined,
		secondaryStorage: undefined,
		volumeStorage: undefined
	})
	let s3ResourceSavedSettings: S3ResourceSettings = $state({
		resourceType: 's3',
		resourcePath: undefined,
		publicResource: undefined,
		secondaryStorage: undefined,
		volumeStorage: undefined
	})

	let dataTableSettings: DataTableSettingsType = $state({ dataTables: [] })
	let dataTableSettingsComponent: DataTableSettings | undefined = $state(undefined)

	let dbtSettings: DbtSettingsType = $state({ warehouses: [] })
	let dbtSavedSettings: DbtSettingsType = $state(untrack(() => dbtSettings))
	let ducklakeSettings: DucklakeSettingsType = $state({ ducklakes: [] })
	let ducklakeSavedSettings: DucklakeSettingsType = $state(untrack(() => ducklakeSettings))

	let workspaceDefaultAppPath: string | undefined = $state(undefined)
	let initialWorkspaceDefaultAppPath: string | undefined = $state(undefined)
	let workspaceEncryptionKey: string | undefined = $state(undefined)
	let editedWorkspaceEncryptionKey: string | undefined = $state(undefined)
	let workspaceReencryptionInProgress: boolean = $state(false)

	// Validation state
	let webhookValidationError: string | undefined = $state(undefined)
	let encryptionKeyValidationError: string | undefined = $state(undefined)

	// Derived state for checking unsaved changes in error handler
	let hasErrorHandlerChanges = $derived.by(() => {
		if (tab !== 'error_handler') return false
		const changes = getErrorHandlerSettingsInitialAndModifiedValues()
		if (!changes.savedValue || !changes.modifiedValue) return false
		return hasUnsavedChanges(changes.savedValue, changes.modifiedValue)
	})

	let errorHandlerChannelMissing = $derived.by(() => {
		const { selected } = errorHandlerDraft
		if (selected !== 'slack' && selected !== 'teams') return false
		const slot = errorHandlerDraft[selected]
		return !!slot.path && emptyString(slot.args['channel'])
	})

	// Derived state for checking unsaved changes in success handler
	let hasSuccessHandlerChanges = $derived.by(() => {
		if (tab !== 'error_handler') return false
		return hasUnsavedChanges(
			{ successHandlerScriptPath: initialSuccessHandlerScriptPath },
			{ successHandlerScriptPath: successHandlerScriptPath }
		)
	})

	// The mute flag is stored inside the handler setting, which saving with no handler
	// clears, so the toggle is gated on having one.
	let variableExpirationHasHandler = $derived(!!handlerDraftToStored(variableExpirationDraft).path)

	// The stored handler is nested because `hasUnsavedChanges` drops a top-level `path`.
	function variableExpirationSettingsValue(
		draft: HandlerDraft,
		mutedOnUserPath: boolean,
		notifyBeforeSecs: number,
		remindEverySecs: number | undefined
	) {
		return {
			handler: handlerDraftToStored(draft),
			mutedOnUserPath,
			notifyBeforeSecs,
			remindEverySecs: remindEverySecs || undefined
		}
	}

	let hasVariableExpirationChanges = $derived.by(() => {
		if (tab !== 'variable_expiration') return false
		return hasUnsavedChanges(
			variableExpirationSettingsValue(
				initialVariableExpirationDraft,
				initialVariableExpirationMutedOnUserPath,
				initialVariableExpirationNotifyBeforeSecs,
				initialVariableExpirationRemindEverySecs
			),
			variableExpirationSettingsValue(
				variableExpirationDraft,
				variableExpirationMutedOnUserPath,
				variableExpirationNotifyBeforeSecs,
				variableExpirationRemindEverySecs
			)
		)
	})

	// Derived state for checking unsaved changes in critical alert mute setting
	let hasCriticalAlertMuteChanges = $derived.by(() => {
		if (tab !== 'critical_alerts') return false

		// Normalize undefined to false for comparison
		const currentValue = criticalAlertUIMuted ?? false
		const initialValue = initialCriticalAlertUIMuted ?? false

		return currentValue !== initialValue
	})

	// Derived state for checking unsaved changes in deployment settings
	let hasDeploySettingsChanges = $derived.by(() => {
		if (tab !== 'dev_workspace') return false
		const changes = getDeploySettingsInitialAndModifiedValues()
		if (!changes.savedValue || !changes.modifiedValue) return false
		return hasUnsavedChanges(changes.savedValue, changes.modifiedValue)
	})

	// Derived state for checking unsaved changes in webhook settings
	let hasWebhookChanges = $derived.by(() => {
		if (tab !== 'webhook') return false
		const changes = getWebhookSettingsInitialAndModifiedValues()
		if (!changes.savedValue || !changes.modifiedValue) return false
		return hasUnsavedChanges(changes.savedValue, changes.modifiedValue)
	})

	// Derived state for checking unsaved changes in encryption key settings
	let hasEncryptionKeyChanges = $derived.by(() => {
		if (tab !== 'encryption') return false
		const changes = getEncryptionKeySettingsInitialAndModifiedValues()
		if (!changes.savedValue || !changes.modifiedValue) return false
		return hasUnsavedChanges(changes.savedValue, changes.modifiedValue)
	})

	// Derived state for checking unsaved changes in default app settings
	let hasDefaultAppChanges = $derived.by(() => {
		if (tab !== 'default_app') return false
		const changes = getDefaultAppSettingsInitialAndModifiedValues()
		if (!changes.savedValue || !changes.modifiedValue) return false
		return hasUnsavedChanges(changes.savedValue, changes.modifiedValue)
	})

	// Validation effects
	$effect(() => {
		if (webhook !== undefined) {
			const validation = validateWebhookUrl(webhook)
			webhookValidationError = validation.error
		}
	})

	$effect(() => {
		if (editedWorkspaceEncryptionKey !== undefined) {
			const validation = validateEncryptionKey(editedWorkspaceEncryptionKey)
			encryptionKeyValidationError = validation.error
		}
	})
	const currentWorkspace = $derived($userWorkspaces.find((w) => w.id === $workspaceStore))
	// A dev workspace has a parent too but is long-lived, so only a plain fork skips typing the ID.
	const requiresTypedWorkspaceId = $derived(
		!workspaceIsFork($workspaceStore, $userWorkspaces) || !!currentWorkspace?.is_dev_workspace
	)
	const typedWorkspaceIdMatches = $derived(
		!requiresTypedWorkspaceId || typedWorkspaceId.trim() === ($workspaceStore ?? '')
	)
	const isSpecialWorkspace = $derived($workspaceStore === 'admins')
	const canDeleteWorkspace = $derived(
		!!$superadmin || (isCloudHosted() && ($userStore?.is_admin ?? false))
	)

	// The deploy filters configure what may be promoted into the parent, so they only mean
	// something for a fork. A root workspace deploys nowhere by lineage.
	const showDeployToTab = $derived(Boolean(currentWorkspace?.parent_workspace_id))
	// The page native trigger OAuth providers redirect to. Anyone can connect an account, so the
	// callback is handled before the admin gate.
	const nativeOAuthService = $derived(
		$page.url.searchParams.get('tab') === 'native_triggers' && $page.url.searchParams.has('state')
			? ($page.url.searchParams.get('service') as NativeServiceName | null)
			: null
	)
	const canAdmin = $derived(($userStore?.is_admin ?? false) || Boolean($superadmin))
	let yamlMode = $state(false)
	// A workspace where the user is not an admin hides the toggle, so it must not stay in YAML mode.
	const showYaml = $derived(yamlMode && canAdmin)
	let yamlEditor: WorkspaceSettingsYaml | undefined = $state(undefined)
	let yamlConfirm: 'enter' | 'leave' | undefined = $state(undefined)

	function paneHasUnsavedChanges() {
		const changes = getAllUnsavedChanges()
		return hasUnsavedChanges(changes.savedValue ?? {}, changes.modifiedValue ?? {})
	}

	// Switching mode unmounts either the editor or the current pane, so the check runs in the
	// binding's setter, before that happens. A refused change still leaves the toggle's checkbox
	// flipped, so the toggle is remounted to show the mode again.
	let yamlToggleKey = $state(0)
	function setYamlMode(on: boolean) {
		if (on === yamlMode) return
		if (paneHasUnsavedChanges()) {
			yamlToggleKey++
			yamlConfirm = on ? 'enter' : 'leave'
			return
		}
		yamlMode = on
	}

	function confirmYamlSwitch() {
		if (yamlConfirm === 'enter') {
			discardAllChanges()
			yamlMode = true
		} else {
			yamlMode = false
		}
		yamlConfirm = undefined
	}

	async function reloadAfterYamlApply() {
		await Promise.all([
			loadSettings(),
			loadSlackOAuthConfig(),
			WorkspaceService.listUserWorkspaces().then((w) => usersWorkspaceStore.set(w)),
			loadCopilot($workspaceStore!)
		])
	}

	// The creator of a fork gets the fork members screen even when they are not an admin of it:
	// their `usr` row is copied from the parent, so forking as an ordinary developer leaves them
	// unable to bring anyone in to collaborate. Nothing else on this page opens up — the backend
	// only grants them developer memberships on the fork they created.
	// The instance channels are not a valid destination on cloud or on a fork. Never select a tab
	// the group does not render: saving would submit a value the API rejects, locking the whole
	// error handler behind a 400.
	const canUseInstanceAlerts = $derived(!isCloudHosted() && !currentWorkspace?.parent_workspace_id)
	const isForkOwner = $derived(
		Boolean(currentWorkspace?.parent_workspace_id) &&
			currentWorkspace?.created_by === $userStore?.email
	)

	// All state derived from URL - no local state needed
	let tab = $derived.by(() => {
		if (!canAdmin) {
			return 'users' as const
		}
		const selectedTab = $page.url.searchParams.get('tab') as
			| 'users'
			| 'slack'
			| 'teams'
			| 'premium'
			| 'general'
			| 'webhook'
			| 'deploy_to'
			| 'dev_workspace'
			| 'error_handler'
			| 'success_handler'
			| 'variable_expiration'
			| 'critical_alerts'
			| 'ai'
			| 'windmill_data_tables'
			| 'windmill_lfs'
			| 'volume_storage'
			| 'ducklake'
			| 'dbt'
			| 'git_sync'
			| 'default_app'
			| 'native_triggers'
			| 'encryption'
			| 'dependencies'
			| 'rulesets'
			| 'shared_ui'
		return selectedTab
			? (workspaceSettingsSectionId(selectedTab) as Exclude<
					typeof selectedTab,
					'teams' | 'success_handler' | 'deploy_to'
				>)
			: 'users'
	})

	let slack_tabs: 'slack_commands' | 'teams_commands' = $derived(
		$page.url.searchParams.get('tab') === 'teams' ? 'teams_commands' : 'slack_commands'
	)

	let loadedSettings = $state(false)
	let oauths: Record<string, any> = $state({})

	// OAuth validation functions
	function isSlackOAuthConfigured(slackConfig: any): boolean {
		return slackConfig && slackConfig.id?.trim() && slackConfig.secret?.trim()
	}

	function isTeamsOAuthConfigured(teamsConfig: any): boolean {
		return (
			teamsConfig &&
			teamsConfig.id?.trim() &&
			teamsConfig.secret?.trim() &&
			teamsConfig.tenant?.trim()
		)
	}

	const isSlackOAuthEnabled = $derived(isSlackOAuthConfigured(oauths?.slack))
	// TODO: drop the pre-rename `teams` fallback with the backend one.
	const isTeamsOAuthEnabled = $derived(isTeamsOAuthConfigured(oauths?.ms_teams ?? oauths?.teams))

	async function editWorkspaceCommand(platform: 'slack' | 'teams'): Promise<void> {
		if (platform === 'slack') {
			if (slackInitialPath === slackScriptPath) return
			slackInitialPath = slackScriptPath
		} else {
			if (teamsInitialPath === teamsScriptPath) return
			teamsInitialPath = teamsScriptPath
		}

		let scriptPath = platform === 'slack' ? slackScriptPath : teamsScriptPath
		let commandScriptKey = platform === 'slack' ? 'slack_command_script' : 'teams_command_script'
		let updateCommandScript =
			platform === 'slack' ? WorkspaceService.editSlackCommand : WorkspaceService.editTeamsCommand

		if (scriptPath) {
			await updateCommandScript({
				workspace: $workspaceStore!,
				requestBody: { [commandScriptKey]: `${itemKind}/${scriptPath}` }
			})
			sendUserToast(`${platform} command script set to ${scriptPath}`)
		} else {
			await WorkspaceService.editSlackCommand({
				workspace: $workspaceStore!,
				requestBody: { [commandScriptKey]: undefined }
			})
			sendUserToast(`${platform} command script removed`)
		}
	}

	async function editSlackCommand(): Promise<void> {
		await editWorkspaceCommand('slack')
	}

	async function editTeamsCommand(): Promise<void> {
		await editWorkspaceCommand('teams')
	}

	async function editWebhook(): Promise<void> {
		// Validate webhook URL if provided
		if (webhook && webhook.trim() !== '') {
			const validation = validateWebhookUrl(webhook)
			if (!validation.isValid) {
				sendUserToast(`Invalid webhook URL: ${validation.error}`, true)
				return
			}
		}

		if (webhookEvents?.length === 0) {
			sendUserToast('Select at least one event type, or send all events', true)
			return
		}

		try {
			if (webhook && webhook.trim() !== '') {
				await WorkspaceService.editWebhook({
					workspace: $workspaceStore!,
					requestBody: { webhook, events: webhookEvents ?? null }
				})
				sendUserToast(`webhook set to ${webhook}`)
				initialWebhook = webhook
				initialWebhookEvents = $state.snapshot(webhookEvents)
			} else {
				await WorkspaceService.editWebhook({
					workspace: $workspaceStore!,
					requestBody: { webhook: undefined, events: webhookEvents ?? null }
				})
				initialWebhookEvents = $state.snapshot(webhookEvents)
				sendUserToast(`webhook removed`)
				initialWebhook = ''
				webhook = ''
			}
		} catch (error) {
			sendUserToast(`Failed to save webhook: ${error?.body ?? error}`, true)
		}
	}

	async function editWorkspaceDefaultApp(): Promise<void> {
		if (emptyString(workspaceDefaultAppPath)) {
			await WorkspaceService.editWorkspaceDefaultApp({
				workspace: $workspaceStore!,
				requestBody: {
					default_app_path: undefined
				}
			})
		} else {
			await WorkspaceService.editWorkspaceDefaultApp({
				workspace: $workspaceStore!,
				requestBody: {
					default_app_path: workspaceDefaultAppPath
				}
			})
		}
		sendUserToast('Default app settings saved')
		initialWorkspaceDefaultAppPath = workspaceDefaultAppPath
	}

	async function saveDefaultAppSettings(): Promise<void> {
		// The guest JWT key is the write of this card available on every plan; save it first so
		// a refused Enterprise-only write after cannot swallow it.
		if (
			effectiveGuestJwt.pem !== initialGuestJwtPublicKey ||
			effectiveGuestJwt.jwks !== initialGuestJwtJwksUrl
		) {
			await editGuestJwtKey()
		}
		if (workspaceDefaultAppPath !== initialWorkspaceDefaultAppPath) {
			await editWorkspaceDefaultApp()
		}
		if (publicAppRateLimitPerMinute !== initialPublicAppRateLimitPerMinute) {
			await editPublicAppRateLimit()
		}
	}

	async function editGuestJwtKey(): Promise<void> {
		await WorkspaceService.editGuestJwtKey({
			workspace: $workspaceStore!,
			requestBody: {
				public_key: effectiveGuestJwt.pem || undefined,
				jwks_url: effectiveGuestJwt.jwks || undefined
			}
		})
		initialGuestJwtPublicKey = effectiveGuestJwt.pem
		initialGuestJwtJwksUrl = effectiveGuestJwt.jwks
		sendUserToast('Guest JWT key updated')
	}

	// Removing a key stays allowed where guests are unavailable, and the rest of the card
	// is hidden there, so this is the only way left to drop one stored earlier.
	async function clearGuestJwtKey(): Promise<void> {
		await WorkspaceService.editGuestJwtKey({
			workspace: $workspaceStore!,
			requestBody: { public_key: undefined, jwks_url: undefined }
		})
		guestJwtPublicKey = ''
		guestJwtJwksUrl = ''
		initialGuestJwtPublicKey = ''
		initialGuestJwtJwksUrl = ''
		sendUserToast('Guest JWT key cleared')
	}

	async function loadWorkspaceEncryptionKey(): Promise<void> {
		let resp = await WorkspaceService.getWorkspaceEncryptionKey({
			workspace: $workspaceStore!
		})
		workspaceEncryptionKey = resp.key
		editedWorkspaceEncryptionKey = resp.key
		initialEditedWorkspaceEncryptionKey = resp.key
	}

	async function setWorkspaceEncryptionKey(): Promise<void> {
		if (
			emptyString(editedWorkspaceEncryptionKey) ||
			workspaceEncryptionKey === editedWorkspaceEncryptionKey
		) {
			return
		}

		// Validate encryption key
		const validation = validateEncryptionKey(editedWorkspaceEncryptionKey!)
		if (!validation.isValid) {
			sendUserToast(`Invalid encryption key: ${validation.error}`, true)
			return
		}

		try {
			const timeStart = new Date().getTime()
			workspaceReencryptionInProgress = true
			await WorkspaceService.setWorkspaceEncryptionKey({
				workspace: $workspaceStore!,
				requestBody: {
					new_key: editedWorkspaceEncryptionKey ?? '' // cannot be undefined at this point
				}
			})
			await loadWorkspaceEncryptionKey()
			const timeEnd = new Date().getTime()
			sendUserToast('All workspace secrets have been re-encrypted with the new key')
			setTimeout(
				() => {
					workspaceReencryptionInProgress = false
				},
				1000 - (timeEnd - timeStart)
			)
		} catch (error) {
			workspaceReencryptionInProgress = false
			sendUserToast(`Failed to set encryption key: ${error}`, true)
		}
	}

	async function loadSettings(): Promise<void> {
		const [settings, copilotSettingsState]: [GetSettingsResponse, GetCopilotSettingsStateResponse] =
			await Promise.all([
				WorkspaceService.getSettings({
					workspace: $workspaceStore!
				}),
				WorkspaceService.getCopilotSettingsState({
					workspace: $workspaceStore!
				})
			])
		slack_team_name = settings.slack_name
		slack_connection_notice = settings.slack_connection_notice
		slack_connection_kind = settings.slack_connection_kind
		teams_team_id = settings.teams_team_id
		teams_team_name = settings.teams_team_name
		const commandScript = settings.teams_command_script || settings.slack_command_script
		itemKind = commandScript ? (commandScript.split('/')[0] as 'flow' | 'script') : 'flow'
		slackScriptPath = (settings.slack_command_script ?? '').split('/').slice(1).join('/')
		teamsScriptPath = (settings.teams_command_script ?? '').split('/').slice(1).join('/')
		slackInitialPath = slackScriptPath
		teamsInitialPath = teamsScriptPath
		plan = settings.plan
		customer_id = settings.customer_id
		webhook = settings.webhook
		webhookEvents = settings.webhook_events

		aiInitialConfig = settings.ai_config ?? {}
		hasInstanceAiConfig = copilotSettingsState.has_instance_ai_config
		usesInstanceAiConfig = copilotSettingsState.uses_instance_ai_config
		instanceAiSummary = copilotSettingsState.instance_ai_summary
		const errorHandler = settings.error_handler as
			| {
					path?: string
					extra_args?: any
					muted_on_cancel?: boolean
					muted_on_user_path?: boolean
					muted_on_ui_runs?: boolean
			  }
			| undefined
		const errorHandlerPath = errorHandler?.path ?? ''
		errorHandlerMutedOnCancel = errorHandler?.muted_on_cancel
		errorHandlerMutedOnUserPath = errorHandler?.muted_on_user_path
		errorHandlerMutedOnUiRuns = errorHandler?.muted_on_ui_runs ?? false
		criticalAlertUIMuted = settings.mute_critical_alerts
		initialCriticalAlertUIMuted = settings.mute_critical_alerts
		publicAppRateLimitPerMinute = settings.public_app_execution_limit_per_minute ?? undefined
		initialPublicAppRateLimitPerMinute = settings.public_app_execution_limit_per_minute ?? undefined
		guestJwtPublicKey = settings.guest_jwt_public_key ?? ''
		guestJwtJwksUrl = settings.guest_jwt_jwks_url ?? ''
		initialGuestJwtPublicKey = guestJwtPublicKey
		initialGuestJwtJwksUrl = guestJwtJwksUrl
		guestJwtKeyType = guestJwtJwksUrl ? 'jwks' : 'pem'
		WorkspaceService.getGuestUsage({ workspace: $workspaceStore! })
			.then((u) => (guestUsage = u))
			.catch(() => (guestUsage = undefined))
		const [errorHandlerKind, ...errorHandlerScriptPath] = errorHandlerPath.split('/')
		errorHandlerDraft = handlerDraftFromStored(
			'error',
			errorHandlerScriptPath.join('/'),
			errorHandlerKind === 'flow' ? 'flow' : 'script',
			errorHandler?.extra_args,
			{ asCustom: emptyString($enterpriseLicense) }
		)
		if (
			!emptyString($enterpriseLicense) &&
			canUseInstanceAlerts &&
			!errorHandlerPath &&
			settings.error_handler_fallback_to_instance_alerts
		) {
			errorHandlerDraft.selected = 'instance_alerts'
		}
		const successHandler = settings.success_handler as
			| { path?: string; extra_args?: any }
			| undefined
		successHandlerScriptPath = (successHandler?.path ?? '').split('/').slice(1).join('/')
		const variableExpirationHandler = settings.variable_expiration_handler
		const [variableExpirationKind, ...variableExpirationPath] = (
			variableExpirationHandler?.path ?? ''
		).split('/')
		variableExpirationDraft = handlerDraftFromStored(
			'variableExpiration',
			variableExpirationPath.join('/'),
			variableExpirationKind === 'flow' ? 'flow' : 'script',
			variableExpirationHandler?.extra_args
		)
		variableExpirationMutedOnUserPath = variableExpirationHandler?.muted_on_user_path ?? false
		variableExpirationNotifyBeforeSecs =
			variableExpirationHandler?.notify_before_secs ?? defaultNotifyBeforeSecs
		variableExpirationRemindEverySecs = variableExpirationHandler?.remind_every_secs || undefined
		workspaceDefaultAppPath = settings.default_app
		initialWorkspaceDefaultAppPath = settings.default_app

		s3ResourceSettings = convertBackendSettingsToFrontendSettings(
			settings.large_file_storage,
			!!$enterpriseLicense
		)
		s3ResourceSavedSettings = clone(s3ResourceSettings)
		dataTableSettings = convertDataTableSettingsFromBackend(settings.datatable)
		dbtSettings = convertDbtSettingsFromBackend(settings.dbt_warehouses)
		dbtSavedSettings = clone(dbtSettings)
		ducklakeSettings = convertDucklakeSettingsFromBackend(settings.ducklake)
		ducklakeSavedSettings = clone(ducklakeSettings)

		if (settings.deploy_ui != undefined && settings.deploy_ui != null) {
			deployUiSettings = {
				include_path:
					(settings.deploy_ui.include_path?.length ?? 0) > 0
						? (settings.deploy_ui.include_path ?? [])
						: [],
				include_type: {
					scripts: (settings.deploy_ui.include_type?.indexOf('script') ?? -1) >= 0,
					flows: (settings.deploy_ui.include_type?.indexOf('flow') ?? -1) >= 0,
					apps: (settings.deploy_ui.include_type?.indexOf('app') ?? -1) >= 0,
					resources: (settings.deploy_ui.include_type?.indexOf('resource') ?? -1) >= 0,
					variables: (settings.deploy_ui.include_type?.indexOf('variable') ?? -1) >= 0,
					secrets: (settings.deploy_ui.include_type?.indexOf('secret') ?? -1) >= 0,
					triggers: (settings.deploy_ui.include_type?.indexOf('trigger') ?? -1) >= 0
				}
			}
		} else {
			deployUiSettings = defaultDeployUiSettings()
		}

		// Store initial deploy settings state for unsaved changes detection
		initialDeployUiSettings = clone(deployUiSettings)

		// Store initial webhook state for unsaved changes detection
		initialWebhook = webhook
		initialWebhookEvents = $state.snapshot(webhookEvents)

		// Store initial encryption key state for unsaved changes detection
		initialEditedWorkspaceEncryptionKey = editedWorkspaceEncryptionKey

		// Store initial error handler state for unsaved changes detection
		initialErrorHandlerDraft = cloneHandlerDraft(errorHandlerDraft)
		initialErrorHandlerMutedOnCancel = errorHandlerMutedOnCancel
		initialErrorHandlerMutedOnUserPath = errorHandlerMutedOnUserPath
		initialErrorHandlerMutedOnUiRuns = errorHandlerMutedOnUiRuns

		// Store initial success handler state for unsaved changes detection
		initialSuccessHandlerScriptPath = successHandlerScriptPath

		// Store initial variable expiration handler state for unsaved changes detection
		initialVariableExpirationDraft = cloneHandlerDraft(variableExpirationDraft)
		initialVariableExpirationMutedOnUserPath = variableExpirationMutedOnUserPath
		initialVariableExpirationNotifyBeforeSecs = variableExpirationNotifyBeforeSecs
		initialVariableExpirationRemindEverySecs = variableExpirationRemindEverySecs

		loadedSettings = true
	}

	async function loadSlackOAuthConfig(): Promise<void> {
		if (!$workspaceStore) return

		try {
			const config = await WorkspaceService.getWorkspaceSlackOauthConfig({
				workspace: $workspaceStore
			})
			useCustomSlackApp = !!config.slack_oauth_client_id
			slackAppType = config.slack_oauth_client_id ? 'workspace' : 'instance'
			slackOAuthClientId = config.slack_oauth_client_id || ''
			slackOAuthClientSecret = config.slack_oauth_client_secret || ''
			slackOAuthConfigLoaded = !!config.slack_oauth_client_id
			slackSigningSecretSet = !!config.slack_signing_secret
			slackAppTokenSet = !!config.slack_app_token
		} catch (e) {
			console.error('Failed to load Slack OAuth config:', e)
		}
	}

	async function loadGlobalOAuthSettings(): Promise<void> {
		try {
			oauths = (await SettingService.getGlobal({ key: 'oauths' })) ?? {}
		} catch (e) {
			console.error('Failed to load global OAuth config:', e)
			oauths = {}
		}
	}

	let confirmSlackAppDelete = $state(false)

	async function saveAndConnectSlack(): Promise<void> {
		if (!$workspaceStore) return

		if (!slackOAuthClientId || !slackOAuthClientSecret) {
			sendUserToast('Both client ID and client secret are required', true)
			return
		}

		try {
			// Disconnect existing Slack connection (if any) before saving workspace-specific config
			if (slack_team_name) {
				await OauthService.disconnectSlack({ workspace: $workspaceStore })
			}

			await WorkspaceService.setWorkspaceSlackOauthConfig({
				workspace: $workspaceStore,
				requestBody: {
					slack_oauth_client_id: slackOAuthClientId,
					slack_oauth_client_secret: slackOAuthClientSecret
				}
			})
			if (slackSigningSecret.trim()) {
				await WorkspaceService.setWorkspaceSlackSigningSecret({
					workspace: $workspaceStore,
					requestBody: { slack_signing_secret: slackSigningSecret }
				})
			}

			// Redirect to OAuth flow
			window.location.href = `/api/oauth/connect_slack?workspace=${encodeURIComponent($workspaceStore)}${slackAgents ? '&agents=true' : ''}`
		} catch (e) {
			sendUserToast('Failed to save Slack OAuth configuration', true)
			console.error(e)
		}
	}

	let confirmSigningSecretRemoval = $state(false)
	const secretRemovalDisconnects = $derived(slack_connection_kind === 'own')

	async function saveSlackSigningSecret(confirmed = false): Promise<void> {
		if (!$workspaceStore) return
		const secret = slackSigningSecret.trim() || null
		if (!secret && secretRemovalDisconnects && !confirmed) {
			confirmSigningSecretRemoval = true
			return
		}
		confirmSigningSecretRemoval = false
		try {
			await WorkspaceService.setWorkspaceSlackSigningSecret({
				workspace: $workspaceStore,
				requestBody: { slack_signing_secret: secret }
			})
			slackSigningSecret = ''
			slackSigningSecretSet = !!secret
			if (!secret && secretRemovalDisconnects) {
				await loadSettings()
			}
			sendUserToast(secret ? 'Signing secret saved' : 'Signing secret removed')
		} catch (e) {
			sendUserToast('Failed to save the signing secret', true)
			console.error(e)
		}
	}

	async function saveSlackAppToken(): Promise<void> {
		if (!$workspaceStore) return
		const token = slackAppToken.trim() || null
		try {
			await WorkspaceService.setWorkspaceSlackAppToken({
				workspace: $workspaceStore,
				requestBody: { slack_app_token: token }
			})
			slackAppToken = ''
			slackAppTokenSet = !!token
			sendUserToast(token ? 'App-level token saved' : 'App-level token removed')
		} catch (e) {
			sendUserToast(`Failed to save the app-level token: ${e.body ?? e}`, true)
			console.error(e)
		}
	}

	async function setSlackSocketMode(on: boolean): Promise<void> {
		slackSocketModeChoice = on
		slackAppToken = ''
		if (!on && slackAppTokenSet) {
			await saveSlackAppToken()
		}
	}

	async function deleteSlackOAuthConfig(confirmed = false): Promise<void> {
		if (!$workspaceStore) return
		if (!confirmed) {
			confirmSlackAppDelete = true
			return
		}
		confirmSlackAppDelete = false

		try {
			// Delete workspace OAuth config
			await WorkspaceService.deleteWorkspaceSlackOauthConfig({ workspace: $workspaceStore })

			// Also disconnect any existing Slack connection
			if (slack_team_name) {
				await OauthService.disconnectSlack({ workspace: $workspaceStore })
			}

			useCustomSlackApp = false
			slackAppType = 'instance'
			slackOAuthClientId = ''
			slackOAuthClientSecret = ''
			slackOAuthConfigLoaded = false
			slackSigningSecretSet = false
			slackAppTokenSet = false
			slackSocketModeChoice = undefined
			await loadSettings()
			sendUserToast('Workspace Slack app deleted')
		} catch (e) {
			sendUserToast('Failed to delete Slack OAuth configuration', true)
			console.error(e)
		}
	}

	type DeployUiSettings = {
		include_path: string[]
		include_type: {
			scripts: boolean
			flows: boolean
			apps: boolean
			resources: boolean
			variables: boolean
			secrets: boolean
			triggers: boolean
		}
	}
	function defaultDeployUiSettings(): DeployUiSettings {
		return {
			include_path: [],
			include_type: {
				scripts: true,
				flows: true,
				apps: true,
				resources: true,
				variables: true,
				secrets: true,
				triggers: true
			}
		}
	}
	let deployUiSettings: DeployUiSettings = $state(defaultDeployUiSettings())

	$effect(() => {
		// `canAdmin` is read as a dependency, not inside untrack: $userStore is repopulated
		// asynchronously after a workspace switch, so the run triggered by the switch can still see
		// the previous workspace's role. Re-running once it lands is what loads the settings for an
		// admin who switched in from a workspace where they were not one.
		const admin = canAdmin
		if ($workspaceStore) {
			untrack(() => {
				// `getSettings` and the OAuth config are admin-only and carry integration secrets. A fork
				// creator reaches this page for the members screen alone, which needs none of them.
				if (!admin) {
					loadedSettings = true
					return
				}
				loadSettings()
				loadSlackOAuthConfig()
				loadGlobalOAuthSettings()
			})
		}
	})

	async function editErrorHandler() {
		const handler = handlerDraftToStored(errorHandlerDraft)
		if (handler.path) {
			await WorkspaceService.editErrorHandler({
				workspace: $workspaceStore!,
				requestBody: {
					path: `${handler.kind}/${handler.path}`,
					extra_args: handler.args,
					muted_on_cancel: errorHandlerMutedOnCancel,
					muted_on_user_path: errorHandlerMutedOnUserPath,
					muted_on_ui_runs: errorHandlerMutedOnUiRuns,
					fallback_to_instance_alerts: false
				}
			})
			sendUserToast(`workspace error handler set to ${handler.path}`)
		} else {
			await WorkspaceService.editErrorHandler({
				workspace: $workspaceStore!,
				requestBody: {
					path: undefined,
					extra_args: undefined,
					muted_on_cancel: undefined,
					muted_on_user_path: undefined,
					fallback_to_instance_alerts: errorHandlerDraft.selected === 'instance_alerts'
				}
			})
			sendUserToast(
				errorHandlerDraft.selected === 'instance_alerts'
					? `failed jobs will be reported to the instance critical alert channels`
					: handlerDraftToStored(initialErrorHandlerDraft).path
						? `workspace error handler removed`
						: `error handler settings saved`
			)
		}

		// Rebuilt from what was stored, so Discard also drops the other tabs' unsaved edits.
		initialErrorHandlerDraft = handlerDraftFromStored(
			'error',
			handler.path,
			handler.kind,
			handler.args,
			{
				emptySelected: errorHandlerDraft.selected
			}
		)
		initialErrorHandlerMutedOnCancel = errorHandlerMutedOnCancel
		initialErrorHandlerMutedOnUserPath = errorHandlerMutedOnUserPath
		initialErrorHandlerMutedOnUiRuns = handler.path ? errorHandlerMutedOnUiRuns : false
		errorHandlerMutedOnUiRuns = initialErrorHandlerMutedOnUiRuns
	}

	async function editVariableExpirationHandler() {
		const handler = handlerDraftToStored(variableExpirationDraft)
		await WorkspaceService.editVariableExpirationHandler({
			workspace: $workspaceStore!,
			requestBody: {
				path: handler.path ? `${handler.kind}/${handler.path}` : undefined,
				extra_args: handler.args,
				muted_on_user_path: variableExpirationMutedOnUserPath,
				notify_before_secs: variableExpirationNotifyBeforeSecs,
				remind_every_secs: variableExpirationRemindEverySecs || undefined
			}
		})
		sendUserToast(
			handler.path
				? `Variable expiration handler set to ${handler.path}`
				: handlerDraftToStored(initialVariableExpirationDraft).path
					? 'Variable expiration handler removed'
					: 'Variable expiration settings saved'
		)

		// Rebuilt from what was stored, so Discard also drops the other tabs' unsaved edits.
		initialVariableExpirationDraft = handlerDraftFromStored(
			'variableExpiration',
			handler.path,
			handler.kind,
			handler.args,
			{ emptySelected: variableExpirationDraft.selected }
		)
		initialVariableExpirationMutedOnUserPath = variableExpirationMutedOnUserPath
		initialVariableExpirationNotifyBeforeSecs = variableExpirationNotifyBeforeSecs
		initialVariableExpirationRemindEverySecs = variableExpirationRemindEverySecs
	}

	function discardVariableExpirationChanges() {
		variableExpirationDraft = cloneHandlerDraft(initialVariableExpirationDraft)
		variableExpirationMutedOnUserPath = initialVariableExpirationMutedOnUserPath
		variableExpirationNotifyBeforeSecs = initialVariableExpirationNotifyBeforeSecs
		variableExpirationRemindEverySecs = initialVariableExpirationRemindEverySecs
	}

	async function editSuccessHandler() {
		if (successHandlerScriptPath) {
			await WorkspaceService.editSuccessHandler({
				workspace: $workspaceStore!,
				requestBody: {
					path: `script/${successHandlerScriptPath}`
				}
			})
			sendUserToast(`workspace success handler set to ${successHandlerScriptPath}`)
		} else {
			await WorkspaceService.editSuccessHandler({
				workspace: $workspaceStore!,
				requestBody: {
					path: undefined
				}
			})
			sendUserToast(`workspace success handler removed`)
		}

		// Update initial value for dirty detection
		initialSuccessHandlerScriptPath = successHandlerScriptPath
	}

	async function editCriticalAlertMuteSetting() {
		await SettingService.workspaceMuteCriticalAlertsUi({
			workspace: $workspaceStore!,
			requestBody: {
				mute_critical_alerts: criticalAlertUIMuted
			}
		})
		sendUserToast(
			`Critical alert UI mute setting for workspace is set to ${criticalAlertUIMuted}\nreloading page...`
		)

		// Update initial value for dirty detection
		initialCriticalAlertUIMuted = criticalAlertUIMuted

		// reload page after change of setting
		setTimeout(() => {
			window.location.reload()
		}, 3000)
	}

	async function editPublicAppRateLimit() {
		await SettingService.setPublicAppRateLimit({
			workspace: $workspaceStore!,
			requestBody: {
				public_app_execution_limit_per_minute: publicAppRateLimitPerMinute
			}
		})
		initialPublicAppRateLimitPerMinute = publicAppRateLimitPerMinute
		sendUserToast(
			publicAppRateLimitPerMinute
				? `Public app rate limit set to ${publicAppRateLimitPerMinute} per minute per server`
				: `Public app rate limit disabled`
		)
	}

	// Function to check if there are unsaved changes in storage settings
	function getStorageSettingsInitialAndModifiedValues() {
		return {
			savedValue: { s3ResourceSettings: s3ResourceSavedSettings },
			modifiedValue: { s3ResourceSettings: s3ResourceSettings }
		}
	}

	// Function to discard unsaved storage settings changes
	function discardStorageSettingsChanges() {
		s3ResourceSettings = clone(s3ResourceSavedSettings)
	}

	// Function to check if there are unsaved changes in volume storage settings
	function getVolumeStorageInitialAndModifiedValues() {
		return {
			savedValue: { volumeStorage: s3ResourceSavedSettings.volumeStorage },
			modifiedValue: { volumeStorage: s3ResourceSettings.volumeStorage }
		}
	}

	// Function to discard unsaved volume storage changes
	function discardVolumeStorageChanges() {
		s3ResourceSettings.volumeStorage = s3ResourceSavedSettings.volumeStorage
	}

	function getDbtSettingsInitialAndModifiedValues() {
		return {
			savedValue: { dbtSettings: dbtSavedSettings },
			modifiedValue: { dbtSettings: dbtSettings }
		}
	}

	// Function to check if there are unsaved changes in ducklake settings
	function getDucklakeSettingsInitialAndModifiedValues() {
		return {
			savedValue: { ducklakeSettings: ducklakeSavedSettings },
			modifiedValue: { ducklakeSettings: ducklakeSettings }
		}
	}

	// Function to discard unsaved ducklake settings changes
	function discardDucklakeSettingsChanges() {
		ducklakeSettings = clone(ducklakeSavedSettings)
	}

	// Function to check if there are unsaved changes in deploy settings
	function getDeploySettingsInitialAndModifiedValues() {
		return {
			savedValue: { deployUiSettings: initialDeployUiSettings },
			modifiedValue: { deployUiSettings: deployUiSettings }
		}
	}

	// Function to discard unsaved deploy settings changes
	function discardDeploySettingsChanges() {
		deployUiSettings = clone(initialDeployUiSettings)
	}

	// Function to check if there are unsaved changes in webhook settings
	function getWebhookSettingsInitialAndModifiedValues() {
		// Normalize empty strings to undefined for consistent comparison
		const normalizeWebhookValue = (value: string | undefined) =>
			value && value.trim() !== '' ? value : undefined

		const savedValue = {
			webhook: normalizeWebhookValue(initialWebhook),
			events: initialWebhookEvents
		}

		const modifiedValue = {
			webhook: normalizeWebhookValue(webhook),
			events: webhookEvents
		}

		return { savedValue, modifiedValue }
	}

	// Function to discard unsaved webhook settings changes
	function discardWebhookSettingsChanges() {
		webhook = initialWebhook || ''
		webhookEvents = $state.snapshot(initialWebhookEvents)
	}

	// Function to check if there are unsaved changes in encryption key settings
	function getEncryptionKeySettingsInitialAndModifiedValues() {
		const savedValue = {
			editedWorkspaceEncryptionKey: initialEditedWorkspaceEncryptionKey
		}

		const modifiedValue = {
			editedWorkspaceEncryptionKey: editedWorkspaceEncryptionKey
		}

		return { savedValue, modifiedValue }
	}

	// Function to discard unsaved encryption key settings changes
	function discardEncryptionKeySettingsChanges() {
		editedWorkspaceEncryptionKey = initialEditedWorkspaceEncryptionKey
	}

	// Function to check if there are unsaved changes in default app settings
	function getDefaultAppSettingsInitialAndModifiedValues() {
		return {
			savedValue: {
				defaultAppPath: initialWorkspaceDefaultAppPath,
				publicAppRateLimitPerMinute: initialPublicAppRateLimitPerMinute,
				guestJwtPem: initialGuestJwtPublicKey,
				guestJwtJwks: initialGuestJwtJwksUrl
			},
			modifiedValue: {
				defaultAppPath: workspaceDefaultAppPath,
				publicAppRateLimitPerMinute: publicAppRateLimitPerMinute,
				guestJwtPem: effectiveGuestJwt.pem,
				guestJwtJwks: effectiveGuestJwt.jwks
			}
		}
	}

	// Function to discard unsaved default app settings changes
	function discardDefaultAppSettingsChanges() {
		workspaceDefaultAppPath = initialWorkspaceDefaultAppPath
		publicAppRateLimitPerMinute = initialPublicAppRateLimitPerMinute
		guestJwtPublicKey = initialGuestJwtPublicKey
		guestJwtJwksUrl = initialGuestJwtJwksUrl
		guestJwtKeyType = initialGuestJwtJwksUrl ? 'jwks' : 'pem'
	}

	// Compares what Save would send, so visiting another tab and coming back is not a change.
	// The stored handler is nested because `hasUnsavedChanges` drops a top-level `path`.
	function errorHandlerSettingsValue(
		draft: HandlerDraft,
		mutedOnCancel: boolean | undefined,
		mutedOnUserPath: boolean | undefined,
		mutedOnUiRuns: boolean
	) {
		return {
			errorHandler: handlerDraftToStored(draft),
			fallbackToInstanceAlerts: draft.selected === 'instance_alerts',
			errorHandlerMutedOnCancel: mutedOnCancel,
			errorHandlerMutedOnUserPath: mutedOnUserPath,
			errorHandlerMutedOnUiRuns: mutedOnUiRuns
		}
	}

	// Function to check if there are unsaved changes in error handler settings
	function getErrorHandlerSettingsInitialAndModifiedValues() {
		return {
			savedValue: errorHandlerSettingsValue(
				initialErrorHandlerDraft,
				initialErrorHandlerMutedOnCancel,
				initialErrorHandlerMutedOnUserPath,
				initialErrorHandlerMutedOnUiRuns
			),
			modifiedValue: errorHandlerSettingsValue(
				errorHandlerDraft,
				errorHandlerMutedOnCancel,
				errorHandlerMutedOnUserPath,
				errorHandlerMutedOnUiRuns
			)
		}
	}

	// Function to discard unsaved error handler settings changes
	function discardErrorHandlerSettingsChanges() {
		errorHandlerDraft = cloneHandlerDraft(initialErrorHandlerDraft)
		errorHandlerMutedOnCancel = initialErrorHandlerMutedOnCancel
		errorHandlerMutedOnUserPath = initialErrorHandlerMutedOnUserPath
		errorHandlerMutedOnUiRuns = initialErrorHandlerMutedOnUiRuns
	}

	// Combined function to check for unsaved changes across all tabs
	function getAllUnsavedChanges() {
		if (showYaml) {
			return yamlEditor?.unsavedChanges() ?? { savedValue: {}, modifiedValue: {} }
		}
		switch (tab) {
			case 'windmill_data_tables':
				return dataTableSettingsComponent?.unsavedChanges() ?? { savedValue: {}, modifiedValue: {} }
			case 'ai':
				return hasAiSettingsChanges
					? { savedValue: { changed: false }, modifiedValue: { changed: true } }
					: { savedValue: {}, modifiedValue: {} }
			case 'windmill_lfs':
				return getStorageSettingsInitialAndModifiedValues()
			case 'volume_storage':
				return getVolumeStorageInitialAndModifiedValues()
			case 'ducklake':
				return getDucklakeSettingsInitialAndModifiedValues()
			case 'dbt':
				return getDbtSettingsInitialAndModifiedValues()
			case 'dev_workspace':
				return getDeploySettingsInitialAndModifiedValues()
			case 'webhook':
				return getWebhookSettingsInitialAndModifiedValues()
			case 'encryption':
				return getEncryptionKeySettingsInitialAndModifiedValues()
			case 'error_handler': {
				const errorValues = getErrorHandlerSettingsInitialAndModifiedValues()
				return {
					savedValue: {
						...(errorValues.savedValue ?? {}),
						successHandlerScriptPath: initialSuccessHandlerScriptPath
					},
					modifiedValue: {
						...(errorValues.modifiedValue ?? {}),
						successHandlerScriptPath: successHandlerScriptPath
					}
				}
			}
			case 'variable_expiration':
				return {
					savedValue: variableExpirationSettingsValue(
						initialVariableExpirationDraft,
						initialVariableExpirationMutedOnUserPath,
						initialVariableExpirationNotifyBeforeSecs,
						initialVariableExpirationRemindEverySecs
					),
					modifiedValue: variableExpirationSettingsValue(
						variableExpirationDraft,
						variableExpirationMutedOnUserPath,
						variableExpirationNotifyBeforeSecs,
						variableExpirationRemindEverySecs
					)
				}
			case 'critical_alerts':
				return {
					savedValue: { criticalAlertUIMuted: initialCriticalAlertUIMuted },
					modifiedValue: { criticalAlertUIMuted: criticalAlertUIMuted }
				}
			case 'default_app':
				return getDefaultAppSettingsInitialAndModifiedValues()
			default:
				return { savedValue: {}, modifiedValue: {} }
		}
	}

	// Combined function to discard changes based on current tab
	function discardAllChanges() {
		if (showYaml) {
			yamlEditor?.discard()
			return
		}
		switch (tab) {
			case 'ai':
				aiSettingsComponent?.discard()
				break
			case 'windmill_lfs':
				discardStorageSettingsChanges()
				break
			case 'volume_storage':
				discardVolumeStorageChanges()
				break
			case 'ducklake':
				discardDucklakeSettingsChanges()
				break
			case 'dev_workspace':
				discardDeploySettingsChanges()
				break
			case 'webhook':
				discardWebhookSettingsChanges()
				break
			case 'encryption':
				discardEncryptionKeySettingsChanges()
				break
			case 'error_handler':
				discardErrorHandlerSettingsChanges()
				successHandlerScriptPath = initialSuccessHandlerScriptPath
				break
			case 'variable_expiration':
				discardVariableExpirationChanges()
				break
			case 'critical_alerts':
				criticalAlertUIMuted = initialCriticalAlertUIMuted
				break
			case 'windmill_data_tables':
				dataTableSettingsComponent?.discard()
				break
			case 'dbt':
				dbtSettings = clone(dbtSavedSettings)
				break
			case 'default_app':
				discardDefaultAppSettingsChanges()
				break
		}
	}

	// A fork's creator manages its members through the same screen, but nothing else about the
	// workspace is theirs to change, so they get the Members entry alone.
	const navigationGroups = $derived(
		canAdmin
			? WORKSPACE_SETTINGS_SECTION_GROUPS
			: [
					{
						items: [
							{
								id: 'users',
								label: 'Members'
							}
						]
					}
				]
	)

	// The label of the entry the sidebar highlights, so the breadcrumb and the sidebar name the
	// same pane: both read `tab`, which resolves the URL's aliases (`teams`, `deploy_to`, …).
	const tabLabel = $derived(
		navigationGroups.flatMap((g) => g.items).find((i) => i.id === tab)?.label
	)

	const sessionSource: OpenInSessionSource = $derived({
		// Read at click time: the tab lives in the query, so the preview opens on the tab being
		// viewed. YAML mode is component state and does not carry over.
		page: () => WORKSPACE_SETTINGS_PATH + window.location.search,
		workspaceId: $workspaceStore ?? undefined
	})
	function tabHref(id: string): string {
		const params = new URLSearchParams($page.url.searchParams)
		params.set('tab', id)
		return `?${params.toString()}`
	}
	function sectionListHref(): string {
		const params = new URLSearchParams($page.url.searchParams)
		params.delete('tab')
		const query = params.toString()
		return query ? `?${query}` : WORKSPACE_SETTINGS_PATH
	}

	// Below 768px (Tailwind `md`) the sidebar would leave a phone or a session preview a sliver for
	// the settings, so the list and the section become two pages. Measured on the page's own box
	// rather than the viewport: the app's sidebar takes its share of a viewport first.
	let layoutWidth = $state(window.innerWidth)
	type SectionEntry = {
		id: WorkspaceSectionId
		label: string
		showIf?: boolean
		disabled?: boolean
	}
	const sectionGroups = $derived(
		navigationGroups.map((g) => ({
			title: g.title as string | undefined,
			items: (g.items as SectionEntry[]).filter((i) => i.showIf !== false)
		}))
	)
	const visibleSections = $derived(sectionGroups.flatMap((g) => g.items))
	const searchableItems = $derived(
		buildWorkspaceSearchableItems(sectionGroups, {
			eeFork: showDeployToTab && !!$enterpriseLicense
		})
	)
	let scrollTimeout: ReturnType<typeof setTimeout> | undefined
	let highlightTimeout: ReturnType<typeof setTimeout> | undefined
	let highlighted: Element | undefined
	function clearSearchHighlight() {
		clearTimeout(scrollTimeout)
		clearTimeout(highlightTimeout)
		highlighted?.classList.remove('setting-highlight')
		highlighted = undefined
	}
	async function handleSearchSelect(item: SearchableSettingItem) {
		clearSearchHighlight()
		await goto(tabHref(item.tabId))
		if (!item.settingKey) return
		await tick()
		// The unsaved-changes modal holds the navigation until the user answers it, so wait for the
		// section to be on screen before the 3s allowed for blocks that mount once their data loads
		// (pending invites, AI overrides). A block that never appears leaves the section at its top.
		const tabDeadline = Date.now() + 60_000
		let deadline: number | undefined
		const reveal = () => {
			if ($page.url.searchParams.get('tab') !== item.tabId) {
				if (Date.now() < tabDeadline) scrollTimeout = setTimeout(reveal, 100)
				return
			}
			deadline ??= Date.now() + 3000
			const el = document.querySelector(`[data-setting-key="${item.settingKey}"]`)
			if (!el) {
				if (Date.now() < deadline) scrollTimeout = setTimeout(reveal, 100)
				return
			}
			el.scrollIntoView({ behavior: 'smooth', block: 'center' })
			el.classList.add('setting-highlight')
			highlighted = el
			highlightTimeout = setTimeout(clearSearchHighlight, 2500)
		}
		scrollTimeout = setTimeout(reveal, 100)
	}
	onDestroy(clearSearchHighlight)
	const pagedLayout = $derived(layoutWidth < 768 && !showYaml && visibleSections.length > 1)
	// The URL says which page is on screen, so the browser's back button returns to the list and
	// a link to a section opens on it. Wide, a missing `tab` still means the default section.
	const sectionOpen = $derived($page.url.searchParams.has('tab'))
	// The list and the section slide between each other the way `PagedContent` pages do: the
	// page arriving travels a quarter of the box and fades in, the page leaving vanishes at once
	// so it never ghosts over the one arriving. `side` is where a hidden page waits.
	function slidingPage(shown: boolean, side: -1 | 1): string {
		const offset = shown ? '' : side < 0 ? '-translate-x-1/4' : 'translate-x-1/4'
		return `absolute inset-0 motion-reduce:!transition-none ${offset} ${shown ? '' : 'opacity-0 pointer-events-none'}`
	}
	function slideTransition(shown: boolean): string {
		return `transform 130ms ease-out, opacity ${shown ? '90ms' : '0s'} ease-out`
	}
	// None for a single section (a fork owner's Members): Workspace settings is admin-only, so the
	// picker has no branch to list it under.
	const subpages: PageHeaderSubpage[] | undefined = $derived(
		visibleSections.length < 2
			? undefined
			: sectionGroups.flatMap((group) =>
					group.items.map((i) => ({
						label: i.label,
						href: WORKSPACE_SETTINGS_PATH + tabHref(i.id),
						group: group.title,
						current: i.id === tab,
						disabled: i.disabled
					}))
				)
	)
	const headerSection: PageHeaderSection | undefined = $derived(
		showYaml
			? { parent: 'Workspace settings', label: 'YAML' }
			: pagedLayout
				? sectionOpen && tabLabel
					? {
							parent: 'Workspace settings',
							parentHref: sectionListHref(),
							label: tabLabel,
							subpages
						}
					: undefined
				: tabLabel
					? { parent: 'Workspace settings', label: tabLabel, subpages }
					: undefined
	)
</script>

<CenteredPage wrapperClasses="pb-0 h-full" handleOverflow={false} class="flex flex-col h-full">
	{#if nativeOAuthService}
		<NativeOAuthCallback />
	{:else if canAdmin || isForkOwner}
		<!-- No title of its own: the band already says which workspace's settings these are, and the
		     two controls that sat beside the title are the page's actions. The panes below scroll
		     inside themselves, so the bar keeps its edge at rest rather than only under a scroll. -->
		<PageHeaderContent
			section={headerSection}
			actions={settingsActions}
			{sessionSource}
			actionFolds={1}
			separator="always"
		/>

		<div class="flex grow min-h-0 pb-4" bind:clientWidth={layoutWidth}>
			<!-- One tree for both layouts, which differ only in classes: a section moved to another
			     parent would be rebuilt, losing the unsaved edits it keeps in its own state.
			     Narrow, the negative margin undoes CenteredPage's side padding, which each page puts
			     back inside its scroller: the box clips, so a scroller inside the padding would have
			     its scrollbar cut and a gap beside it. -->
			<div
				class="flex flex-1 min-w-0 h-full {pagedLayout
					? 'relative overflow-hidden -mx-4 sm:-mx-6 md:-mx-8'
					: ''}"
			>
				{#if !showYaml}
					<!-- The top padding belongs inside both scrollers, not above them: it is the gap
					     under the separator at rest, and it has to travel with the content so what
					     scrolls passes under the line rather than stopping short of it. Narrow, 8px
					     short of the page gutter: the entries carry their own. -->
					<div
						class={pagedLayout
							? `${slidingPage(!sectionOpen, -1)} overflow-auto pt-4 pb-4 px-2 sm:px-4 md:px-6`
							: 'w-60 shrink-0 h-full overflow-auto pt-6 pb-4 pr-4 -ml-2'}
						style:transition={pagedLayout ? slideTransition(!sectionOpen) : undefined}
						inert={pagedLayout && sectionOpen}
					>
						{#if visibleSections.length > 1}
							<SettingsSearchInput
								{searchableItems}
								onSelect={handleSearchSelect}
								class="mb-3 ml-2 {pagedLayout ? 'max-w-sm' : ''}"
							/>
						{/if}
						<!-- Capped narrow so a row's hover band stays the size of a menu entry. -->
						<SidebarNavigation
							class={pagedLayout ? 'max-w-sm' : ''}
							groups={navigationGroups}
							selectedId={pagedLayout && !sectionOpen ? '' : tab}
							onNavigate={(id) => goto(tabHref(id))}
							itemHref={tabHref}
							drillIn={pagedLayout}
						/>
					</div>
				{/if}
				<div
					class={pagedLayout ? `${slidingPage(sectionOpen, 1)} flex` : 'flex flex-1 min-w-0 h-full'}
					style:transition={pagedLayout ? slideTransition(sectionOpen) : undefined}
					inert={pagedLayout && !sectionOpen}
				>
					{@render sectionPane()}
				</div>
			</div>
		</div>

		{#snippet sectionPane()}
			<div class="flex-1 min-w-0 h-full flex flex-col">
				{#if pagedLayout}
					<div class="flex pt-3 px-4 sm:px-6 md:px-8">
						<Button
							variant="subtle"
							unifiedSize="xs"
							startIcon={{ icon: ArrowLeft }}
							btnClasses="text-secondary"
							href={sectionListHref()}
						>
							All settings
						</Button>
					</div>
				{/if}
				<div class="grow min-h-0 overflow-auto">
					<div
						class="h-fit {pagedLayout ? 'px-4 sm:px-6 md:px-8 pt-3' : 'px-6 pt-6'}"
						style="scrollbar-gutter: stable both-edges;"
					>
						{#if !loadedSettings}
							<Skeleton layout={[1, [40]]} />
						{:else if showYaml}
							<WorkspaceSettingsYaml bind:this={yamlEditor} onApplied={reloadAfterYamlApply} />
						{:else if tab == 'users'}
							{#if canAdmin}
								<WorkspaceUserSettings />
							{:else}
								<ForkMemberSettings />
							{/if}
						{:else if tab == 'dev_workspace'}
							<SettingsPageHeader {...sectionHeaderProps('dev_workspace')} />
							<!-- Positioned by DevWorkspaceSetting, not here — see its `deployTarget` prop. -->
							{#snippet deployTarget()}
								{#if showDeployToTab}
									<!-- The deploy filters only bite on a workspace that deploys into a
									     parent; a root workspace promotes nowhere by lineage. -->
									{#if $enterpriseLicense}
										<DeployToSetting
											bind:deployUiSettings
											hasUnsavedChanges={hasDeploySettingsChanges}
											parentWorkspaceId={currentWorkspace?.parent_workspace_id ?? undefined}
											isDevWorkspace={currentWorkspace?.is_dev_workspace ?? false}
											onSave={() => {
												initialDeployUiSettings = clone(deployUiSettings)
											}}
											onDiscard={discardDeploySettingsChanges}
										/>
									{:else}
										<div class="my-2"
											><Alert type="warning" title="Enterprise license required"
												>Deploy to staging/prod from the web UI is only available with an enterprise
												license</Alert
											></div
										>
									{/if}
								{/if}
							{/snippet}
							<DevWorkspaceSetting {deployTarget} />
							<!-- Last, and below the lineage target above: the escape hatch for a
						     destination the lineage cannot express. -->
							<div class="flex flex-col gap-2 max-w-2xl mt-8 pt-6 border-t">
								<span class="text-xs font-semibold text-emphasis"
									>Deploy into another workspace</span
								>
								<p class="text-sm text-secondary">
									Promotion normally follows the lineage, from this workspace into its parent. For a
									one-off migration you can instead point the merge UI at any workspace you
									administer; it computes a full diff over both workspaces and deploys the items you
									pick, one way.
								</p>
								<div>
									<Button
										variant="default"
										startIcon={{ icon: Target }}
										href="/forks/compare?mode=fork"
									>
										Merge into another workspace
									</Button>
								</div>
							</div>
							<!-- The other destination the lineage cannot express: a workspace on another
							     instance. Its own section, since it needs a credential per person. -->
							<div class="flex flex-col gap-2 max-w-2xl mt-8 pt-6 border-t">
								<span class="text-xs font-semibold text-emphasis">Deploy to another instance</span>
								<RemoteDeployTargetSetting />
							</div>
						{:else if tab == 'rulesets'}
							<SettingsPageHeader {...sectionHeaderProps('rulesets')} />
							<WorkspaceRulesets />
						{:else if tab == 'premium'}
							{#if currentWorkspace?.parent_workspace_id}
								<Alert type="info" title="Billing is managed on the parent workspace">
									This workspace is a fork of <b>{currentWorkspace.parent_workspace_id}</b>. It runs
									on the parent's plan and its executions count toward the parent's usage and bill,
									so it is never invoiced separately. Manage billing, seats, and quotas from the
									parent workspace's settings.
								</Alert>
								{#if plan}
									<div class="mt-4">
										<Alert type="warning" title="This workspace has its own subscription">
											It is on a paid plan that is billed on its own, so this workspace is paid for
											twice. Cancel that subscription in the customer portal to keep only
											<b>{currentWorkspace.parent_workspace_id}</b>'s plan. This workspace keeps
											running either way, on the parent's plan.
											{#if customer_id}
												<div class="mt-3 flex">
													<Button
														endIcon={{ icon: ExternalLink }}
														variant="accent"
														href={apiPath`/api/w/${$workspaceStore}/workspaces/billing_portal`}
													>
														Customer portal
													</Button>
												</div>
											{/if}
										</Alert>
									</div>
								{/if}
							{:else}
								<PremiumInfo {customer_id} {plan} />
							{/if}
						{:else if tab == 'slack'}
							<SettingsPageHeader {...sectionHeaderProps('slack')} />
							<div class="space-y-6">
								<Tabs
									selected={slack_tabs}
									on:selected={(e) => {
										const params = new URLSearchParams($page.url.searchParams)
										if (e.detail === 'teams_commands') {
											params.set('tab', 'teams')
										} else {
											params.set('tab', 'slack')
										}
										goto(`?${params.toString()}`)
									}}
								>
									<Tab value="slack_commands" label="Slack" />
									<Tab value="teams_commands" label="Teams" />
								</Tabs>

								{#if slack_tabs === 'slack_commands'}
									{#if slack_connection_notice}
										<Alert
											type="warning"
											title="Slack needs attention"
											class="mb-4"
											actions={[
												{
													label: 'Reconnect Slack',
													onClick: () => {
														window.location.href = `/api/oauth/connect_slack${slackAgents ? '?agents=true' : ''}`
													}
												}
											]}
										>
											{slack_connection_notice}
										</Alert>
									{/if}
									<ConnectionSection
										platform="slack"
										teamName={slack_team_name}
										bind:scriptPath={slackScriptPath}
										bind:initialPath={slackInitialPath}
										bind:itemKind
										onDisconnect={async () => {
											if (slackOAuthConfigLoaded) {
												deleteSlackOAuthConfig()
											} else {
												await OauthService.disconnectSlack({ workspace: $workspaceStore ?? '' })
												loadSettings()
												sendUserToast('Disconnected Slack')
											}
										}}
										onSelect={editSlackCommand}
										connectHref="/api/oauth/connect_slack{slackAgents ? '?agents=true' : ''}"
										createScriptHref="/scripts/add?hub=hub%2F28071%2Fslack%2Fexample_of_responding_to_a_slack_command_slack"
										createFlowHref="/flows/add?hub=28"
										documentationLink="https://www.windmill.dev/docs/integrations/slack"
										onLoadSettings={loadSettings}
										display_name={slack_team_name}
										hideConnectButton={useCustomSlackApp && !slackOAuthConfigLoaded}
										isOAuthEnabled={isSlackOAuthEnabled}
										workspaceSpecificConnection={slackOAuthConfigLoaded}
									>
										{#snippet workspaceConfig()}
											<!-- Workspace OAuth Configuration Section -->
											{#if !slack_team_name}
												<div class="flex flex-col gap-4 pb-3">
													<div class="flex flex-col gap-1">
														<ToggleButtonGroup bind:selected={slackAppType}>
															{#snippet children({ item })}
																<ToggleButton
																	{item}
																	value="instance"
																	label="Instance specific Slack app"
																/>
																<ToggleButton
																	{item}
																	value="workspace"
																	label="Workspace specific Slack app"
																/>
															{/snippet}
														</ToggleButtonGroup>
														<div class="text-2xs text-hint"
															>The instance app is shared by all workspaces. A workspace app is your
															own, for this workspace only.</div
														>
													</div>
													<Toggle
														size="xs"
														bind:checked={slackAgents}
														options={{
															right: 'Let AI agents answer in Slack',
															rightTooltip:
																'Lets editors share agents in Slack channels, where people ask them by mentioning the bot. Needs users:read, users:read.email and channels:read on the Slack app.'
														}}
													/>
													{#if slackAppType === 'instance' && slackAgentsStatus.current?.signing_secret_set === false}
														<Alert type="warning" size="xs" title="Agents won't answer yet">
															An instance admin needs to set the Slack app's signing secret in the
															instance settings.
														</Alert>
													{/if}
												</div>
											{/if}
											{#if slackOAuthConfigLoaded}
												<!-- Show saved config with delete button -->
												<div class="flex flex-col gap-1">
													<div class="text-xs text-primary font-normal">Client ID</div>
													<TextInput
														inputProps={{
															type: 'text',
															readonly: true
														}}
														value={slackOAuthClientId}
													/>
													<div class="text-2xs text-hint"
														>Client ID for the Slack app configured at the workspace level</div
													>
												</div>
												<div class="flex flex-col gap-1">
													<div class="text-xs text-primary font-normal">Signing secret</div>
													<div class="flex gap-2">
														<TextInput
															inputProps={{
																type: 'password',
																placeholder: slackSigningSecretSet
																	? '••••••••••••••••••••••••••••••••'
																	: 'Enter signing secret'
															}}
															bind:value={slackSigningSecret}
														/>
														<Button
															unifiedSize="md"
															variant="default"
															onclick={() => saveSlackSigningSecret()}
															disabled={!slackSigningSecret.trim() && !slackSigningSecretSet}
														>
															{slackSigningSecret.trim() || !slackSigningSecretSet
																? 'Save'
																: 'Remove'}
														</Button>
													</div>
													<div class="text-2xs text-hint"
														>Lets Windmill check that requests come from Slack. Required for AI
														agents; recommended for <code>/windmill</code> commands.</div
													>
												</div>
												{#if !isCloudHosted()}
													<div class="flex flex-col gap-1">
														<Toggle
															bind:checked={() => slackSocketMode, setSlackSocketMode}
															size="xs"
															eeOnly
															disabled={!$enterpriseLicense && !slackSocketMode}
															options={{
																right: SLACK_SOCKET_MODE_LABEL,
																rightTooltip: SLACK_SOCKET_MODE_TOOLTIP
															}}
														/>
														{#if slackSocketMode}
															<div class="text-xs text-primary font-normal">App-level token</div>
															<div class="flex gap-2">
																<TextInput
																	inputProps={{
																		type: 'password',
																		placeholder: slackAppTokenSet
																			? '••••••••••••••••••••••••••••••••'
																			: 'xapp-...'
																	}}
																	bind:value={slackAppToken}
																/>
																<Button
																	unifiedSize="md"
																	variant="default"
																	onclick={() => saveSlackAppToken()}
																	disabled={!slackAppToken.trim()}
																>
																	Save
																</Button>
															</div>
															<div class="text-2xs text-hint"
																>Generated under Basic Information in the Slack app's settings, with
																the <code>connections:write</code> scope.</div
															>
														{/if}
													</div>
												{/if}
											{:else if slackAppType === 'workspace'}
												<div class="flex flex-col gap-6">
													<label class="flex flex-col gap-1">
														<span class="text-primary font-semibold text-xs">Client ID</span>
														<TextInput
															inputProps={{
																type: 'text',
																placeholder: '1234567890.1234567890'
															}}
															bind:value={slackOAuthClientId}
														/>
													</label>

													<label class="flex flex-col gap-1">
														<span class="text-primary font-semibold text-xs">Client secret</span>
														<TextInput
															inputProps={{
																type: 'password',
																placeholder: 'Enter client secret'
															}}
															bind:value={slackOAuthClientSecret}
														/>
													</label>

													<label class="flex flex-col gap-1">
														<span class="text-primary font-semibold text-xs">Signing secret</span>
														<TextInput
															inputProps={{
																type: 'password',
																placeholder: 'Enter signing secret'
															}}
															bind:value={slackSigningSecret}
														/>
														<span class="text-2xs text-hint"
															>Lets Windmill check that requests come from Slack. Required for AI
															agents; recommended for <code>/windmill</code> commands.</span
														>
													</label>

													{#if !isCloudHosted()}
														<Toggle
															bind:checked={() => slackSocketMode, setSlackSocketMode}
															size="xs"
															eeOnly
															disabled={!$enterpriseLicense && !slackSocketMode}
															options={{
																right: SLACK_SOCKET_MODE_LABEL,
																rightTooltip: SLACK_SOCKET_MODE_TOOLTIP
															}}
														/>
													{/if}

													<CollapseLink text="Instructions">
														<SlackAppSetup socketMode={slackSocketMode} />
													</CollapseLink>

													<div class="pt-2">
														<Button
															size="xs"
															variant="accent"
															onclick={saveAndConnectSlack}
															disabled={!slackOAuthClientId ||
																!slackOAuthClientSecret ||
																(slackAgents && !slackSigningSecret.trim())}
															startIcon={{ icon: Slack }}
															btnClasses="w-fit"
														>
															Connect to Slack
														</Button>
													</div>
												</div>
											{:else if !isSlackOAuthEnabled}
												<Alert type="warning" title="Slack OAuth not configured">
													Slack OAuth is not configured at the instance level. Please ask your
													administrator to configure Slack OAuth settings in the instance settings
													before you can use Slack features.
												</Alert>
											{/if}
										{/snippet}
									</ConnectionSection>
									{#if slack_team_name && slackBotTokenReaders.current?.length}
										<Alert
											type="warning"
											title="The Slack bot token is shared beyond Windmill's own groups"
										>
											The <a href="/folders#f/slack_bot">slack_bot</a> folder, which holds this
											workspace's Slack bot token, is also shared with
											{slackBotTokenReaders.current.join(', ')}. Remove them from the folder unless
											they need to use the bot token.
										</Alert>
									{/if}
									{#if slack_team_name && $workspaceStore}
										<SlackChannelAgents workspace={$workspaceStore} />
									{/if}
								{:else if slack_tabs === 'teams_commands'}
									{#if !$enterpriseLicense}
										<div class="pt-4"></div>
										<Alert type="warning" title="Workspace Teams commands is an EE feature">
											Workspace Teams commands is a Windmill EE feature. It enables using your
											current Slack / Teams connection to run a custom script and send
											notifications.
										</Alert>
										<div class="pb-2"></div>
									{:else}
										<ConnectionSection
											platform="teams"
											teamName={teams_team_id}
											bind:scriptPath={teamsScriptPath}
											bind:initialPath={teamsInitialPath}
											bind:itemKind
											onDisconnect={async () => {
												await OauthService.disconnectTeams({ workspace: $workspaceStore ?? '' })
												loadSettings()
												sendUserToast('Disconnected Teams')
											}}
											onSelect={editTeamsCommand}
											connectHref={undefined}
											createScriptHref="/scripts/add?hub=hub%2F11591%2Fteams%2FExample%20of%20responding%20to%20a%20Microsoft%20Teams%20command"
											createFlowHref="/flows/add?hub=58"
											documentationLink="https://www.windmill.dev/docs/integrations/teams"
											onLoadSettings={loadSettings}
											display_name={teams_team_name}
											isOAuthEnabled={isTeamsOAuthEnabled}
										>
											{#snippet workspaceConfig()}
												{#if !isTeamsOAuthEnabled}
													<Alert type="warning" title="Teams OAuth not configured">
														Teams OAuth is not configured at the instance level. Please ask your
														administrator to configure Teams OAuth settings in the instance settings
														before you can use Teams features.
													</Alert>
												{/if}
											{/snippet}
										</ConnectionSection>
									{/if}
								{/if}
							</div>
						{:else if tab == 'general'}
							<SettingsPageHeader {...sectionHeaderProps('general')} />

							{#if isCloudHosted()}
								<CloudQuotas />
								<div class="my-4 border-b"></div>
							{/if}

							<div class="flex flex-col gap-6">
								<ChangeWorkspaceName />
								<ChangeWorkspaceId />
								<ChangeWorkspaceColor />
							</div>

							<div class="text-xs font-semibold text-emphasis mt-6 mb-1">
								{workspaceSetting('export_workspace').label}
							</div>
							<div class="flex justify-start" {...settingAnchor('export_workspace')}>
								{#if shouldDownloadViaClient()}
									<Button
										size="sm"
										on:click={() =>
											downloadViaClient(
												apiPath`/w/${$workspaceStore ?? ''}/workspaces/tarball?archive_type=zip`,
												`${$workspaceStore ?? 'workspace'}.zip`
											)}
									>
										Export workspace as zip file
									</Button>
								{:else}
									<Button
										size="sm"
										href={apiPath`/api/w/${$workspaceStore ?? ''}/workspaces/tarball?archive_type=zip`}
										target="_blank"
									>
										Export workspace as zip file
									</Button>
								{/if}
							</div>

							<div class="mt-12"></div>
							<Section label="Danger zone">
								<div class="flex flex-col rounded-md border border-red-300 dark:border-red-400/40">
									{#if isSpecialWorkspace}
										<p class="px-4 py-3 text-2xs text-secondary">
											This workspace cannot be archived or deleted as it has a special function.
											Consult the documentation for more information.
										</p>
									{/if}
									<div
										{...settingAnchor('archive_workspace')}
										class="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3"
									>
										<div class="flex flex-col gap-0.5 flex-1 min-w-60">
											<span class="text-xs font-semibold text-emphasis"
												>{workspaceSetting('archive_workspace').label}</span
											>
											<span class="text-xs text-secondary">
												Hides <span class="font-mono">{$workspaceStore}</span> from its members and archives
												its AI sessions. An instance superadmin can unarchive it from the workspaces
												page.
											</span>
										</div>
										<Button
											destructive
											variant="default"
											unifiedSize="md"
											disabled={isSpecialWorkspace}
											onClick={() => void openArchiveConfirm()}
										>
											Archive workspace
										</Button>
									</div>
									<div
										{...settingAnchor('delete_workspace')}
										class="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3"
									>
										<div class="flex flex-col gap-0.5 flex-1 min-w-60">
											<span class="text-xs font-semibold text-emphasis"
												>{workspaceSetting('delete_workspace').label}</span
											>
											<span class="text-xs text-secondary">
												Permanently deletes <span class="font-mono">{$workspaceStore}</span> with
												its scripts, flows, apps, resources, variables, schedules, run history and
												AI sessions. This cannot be undone.{#if !canDeleteWorkspace}
													{isCloudHosted()
														? 'Only workspace admins can delete a workspace.'
														: 'Only instance superadmins can delete a workspace.'}{/if}
											</span>
										</div>
										<Button
											destructive
											variant="default"
											unifiedSize="md"
											disabled={isSpecialWorkspace || !canDeleteWorkspace}
											onClick={() => void openDeleteConfirm()}
										>
											Delete workspace
										</Button>
									</div>
								</div>
							</Section>

							{#snippet typeWorkspaceIdToConfirm()}
								{#if requiresTypedWorkspaceId}
									<div class="flex flex-col gap-1 mt-2">
										<span class="text-xs text-primary">
											Type <span class="font-mono font-semibold">{$workspaceStore}</span> to confirm.
										</span>
										<TextInput
											bind:value={typedWorkspaceId}
											inputProps={{
												type: 'text',
												autocomplete: 'off',
												spellcheck: false,
												'aria-label': 'Workspace ID'
											}}
										/>
									</div>
								{/if}
							{/snippet}

							<ConfirmationModal
								open={archiveConfirmOpen}
								title="Archive workspace"
								confirmationText="Archive"
								confirmDisabled={!typedWorkspaceIdMatches}
								onConfirmed={async () => {
									archiveConfirmOpen = false
									await doArchiveWorkspace()
								}}
								onCanceled={() => (archiveConfirmOpen = false)}
							>
								<div class="flex flex-col gap-2">
									<span>
										Archiving this workspace also archives its AI sessions{affectedSessionCount > 0
											? ` (${affectedSessionCount})`
											: ''}. Unarchiving the workspace restores them.
									</span>
									{@render typeWorkspaceIdToConfirm()}
								</div>
							</ConfirmationModal>

							<ConfirmationModal
								open={deleteConfirmOpen}
								title="Delete workspace"
								confirmationText="Delete"
								confirmDisabled={!typedWorkspaceIdMatches}
								onConfirmed={async () => {
									deleteConfirmOpen = false
									await doDeleteWorkspace()
								}}
								onCanceled={() => (deleteConfirmOpen = false)}
							>
								<div class="flex flex-col gap-2">
									<span>
										Permanently deleting this workspace also permanently deletes its AI sessions{affectedSessionCount >
										0
											? ` (${affectedSessionCount})`
											: ''}. This cannot be undone.
									</span>
									{#if isCloudHosted()}
										<span>
											We take regular backups, so a copy of the data remains in them until it is
											permanently purged in 14 days.
										</span>
									{/if}
									{@render typeWorkspaceIdToConfirm()}
								</div>
							</ConfirmationModal>
						{:else if tab == 'webhook'}
							<SettingsPageHeader {...sectionHeaderProps('webhook')} />

							<SettingCard {...settingCardProps('webhook_url')}>
								<TextInput
									bind:value={webhook}
									inputProps={{
										placeholder: 'https://your-endpoint.com/webhook'
									}}
									error={webhookValidationError}
									class="max-w-lg"
								/>
								{#if webhookValidationError}
									<div class="text-xs text-red-600 dark:text-red-400">{webhookValidationError}</div>
								{/if}
							</SettingCard>
							<SettingCard {...settingCardProps('webhook_events')} class="mt-6">
								<ToggleButtonGroup
									selected={webhookEvents === undefined ? 'all' : 'selected'}
									onSelected={(v) => {
										webhookEvents = v === 'all' ? undefined : [...(initialWebhookEvents ?? [])]
									}}
									class="max-w-lg"
								>
									{#snippet children({ item })}
										<ToggleButton {item} value="all" label="All events" />
										<ToggleButton {item} value="selected" label="Selected events" />
									{/snippet}
								</ToggleButtonGroup>
								{#if webhookEvents !== undefined}
									<div class="grid grid-cols-2 sm:grid-cols-4 gap-x-4 gap-y-2 max-w-lg mt-3">
										{#each webhookEventPresets as preset (preset.label)}
											{@const count = webhookPresetSelectedCount(preset.events)}
											<label class="flex items-center gap-2 text-xs text-primary cursor-pointer">
												<Checkbox
													checked={count === preset.events.length}
													indeterminate={count > 0 && count < preset.events.length}
													onChange={() => toggleWebhookEventPreset(preset.events)}
												/>
												{preset.label}
											</label>
										{/each}
									</div>
									<CollapseLink
										text="Customize individual events"
										bind:open={customizeWebhookEvents}
										class="mt-3"
									>
										<MultiSelect
											items={webhookEventItems}
											bind:value={webhookEvents}
											placeholder="Select event types"
											class="max-w-lg"
										/>
									</CollapseLink>
									{#if webhookEventTypeSchema.enum.every((e) => webhookEvents?.includes(e))}
										<div class="text-xs text-secondary max-w-lg">
											Every event type is selected. Event types added in later versions are not sent
											unless you choose All events.
										</div>
									{:else if webhookEvents.length === 0}
										<div class="text-xs text-red-600 dark:text-red-400">
											Select at least one category or event type
										</div>
									{/if}
								{/if}
							</SettingCard>
							<SettingsFooter
								hasUnsavedChanges={hasWebhookChanges}
								onSave={editWebhook}
								onDiscard={discardWebhookSettingsChanges}
								saveLabel="Save webhook"
								disabled={!!webhookValidationError || webhookEvents?.length === 0}
								class="mt-8"
							/>
						{:else if tab == 'error_handler'}
							<SettingsPageHeader {...sectionHeaderProps('error_handler')} />
							{#if !$enterpriseLicense}
								<Alert type="warning" title="Workspace error/success handler is an EE feature">
									Workspace error and success handlers are Windmill EE features.
								</Alert>
							{/if}

							<Section label={workspaceSetting('error_handler').label}>
								<div class="flex flex-col gap-6" {...settingAnchor('error_handler')}>
									<ErrorOrRecoveryHandler
										noMargin
										isEditable={true}
										errorOrRecovery="error"
										showScriptHelpText={true}
										bind:draft={errorHandlerDraft}
										customScriptTemplate="/scripts/add?hub=hub%2F9083%2Fwindmill%2Fworkspace_error_handler_template"
										showInstanceAlerts={canUseInstanceAlerts}
									>
										{#snippet customTabTooltip()}
											<Tooltip>
												<div class="flex gap-20 items-start mt-3">
													<div class="text-sm">
														The following args will be passed to the error handler:
														<ul class="mt-1 ml-2">
															<li><b>path</b>: The path of the script or flow that errored.</li>
															<li>
																<b>email</b>: The email of the user who ran the script or flow that
																errored.
															</li>
															<li><b>error</b>: The error details.</li>
															<li><b>job_id</b>: The job id.</li>
															<li><b>is_flow</b>: Whether the error comes from a flow.</li>
															<li
																><b>workspace_id</b>: The workspace id of the failed script or flow.</li
															>
														</ul>
														<br />
														The error handler will be executed by the automatically created group g/error_handler.
														If your error handler requires variables or resources, you need to add them
														to the group.
													</div>
												</div>
											</Tooltip>
										{/snippet}
									</ErrorOrRecoveryHandler>

									{#if errorHandlerDraft.selected !== 'instance_alerts'}
										<SettingCard class="gap-2">
											<Toggle
												disabled={!$enterpriseLicense || errorHandlerChannelMissing}
												bind:checked={errorHandlerMutedOnCancel}
												options={{ right: workspaceSetting('error_handler_muted_on_cancel').label }}
											/>
											<Toggle
												disabled={!$enterpriseLicense || errorHandlerChannelMissing}
												bind:checked={errorHandlerMutedOnUserPath}
												options={{
													right: workspaceSetting('error_handler_muted_on_user_path').label
												}}
											/>
											<Toggle
												disabled={!$enterpriseLicense || errorHandlerChannelMissing}
												bind:checked={errorHandlerMutedOnUiRuns}
												options={{
													right: workspaceSetting('error_handler_muted_on_ui_runs').label,
													rightTooltip: workspaceSetting('error_handler_muted_on_ui_runs').tooltip
												}}
											/>
										</SettingCard>
									{/if}
								</div>

								<SettingsFooter
									class="mt-6"
									inline
									hasUnsavedChanges={hasErrorHandlerChanges}
									onSave={editErrorHandler}
									onDiscard={discardErrorHandlerSettingsChanges}
									saveLabel="Save error handler"
									disabled={!$enterpriseLicense || errorHandlerChannelMissing}
								/>
							</Section>

							<div class="pt-8 border-b mb-8"></div>

							<Section label={workspaceSetting('success_handler').label}>
								<div class="flex flex-col gap-6" {...settingAnchor('success_handler')}>
									<div class="flex flex-col gap-4">
										<div class="flex flex-row gap-2 items-center">
											<ScriptPicker
												disabled={!$enterpriseLicense}
												initialPath={successHandlerScriptPath}
												allowRefresh
												itemKind="script"
												on:select={(ev) => {
													successHandlerScriptPath = ev?.detail?.path
												}}
												clearable
											/>
											<Button
												variant="default"
												href={'/scripts/add?lang=bun#' +
													encodeState({
														path: 'f/success_handler',
														summary: 'Workspace Success Handler',
														description:
															'Called when any job in the workspace completes successfully',
														content: `//native

// Workspace Success Handler
// This script is called whenever a job completes successfully in this workspace.

export async function main(
  path: string,
  email: string,
  result: any,
  job_id: string,
  is_flow: boolean,
  workspace_id: string,
  started_at: string
) {
  console.log(\`Job \${job_id} completed successfully\`)
  console.log(\`Path: \${path}, Is Flow: \${is_flow}\`)
  console.log(\`Result:\`, result)

  // Add your success handling logic here
  // Examples:
  // - Send a notification
  // - Update an external system
  // - Log to a database
  // - Trigger another workflow

  return { handled: true }
}
`,
														language: 'bun',
														kind: 'script'
													})}
												target="_blank"
											>
												Create from template
											</Button>
										</div>
									</div>
								</div>

								<SettingsFooter
									class="mt-6"
									inline
									hasUnsavedChanges={hasSuccessHandlerChanges}
									onSave={editSuccessHandler}
									onDiscard={() => {
										successHandlerScriptPath = initialSuccessHandlerScriptPath
									}}
									saveLabel="Save success handler"
									disabled={!$enterpriseLicense}
								/>
							</Section>
						{:else if tab == 'variable_expiration'}
							<SettingsPageHeader {...sectionHeaderProps('variable_expiration')} />

							{#if !$enterpriseLicense && variableExpirationDraft.selected !== 'custom'}
								<Alert type="warning" title="Slack and Teams handlers are an EE feature">
									Connecting a workspace to Slack or Teams is a Windmill EE feature.
								</Alert>
							{/if}

							<Section label="Handler">
								<div class="flex flex-col gap-6">
									<ErrorOrRecoveryHandler
										noMargin
										isEditable={true}
										errorOrRecovery="variableExpiration"
										customRequiresEE={false}
										toggleText="Notify when a variable is about to expire"
										bind:draft={variableExpirationDraft}
										customScriptTemplate="/scripts/add?hub=hub%2F30050%2Fwindmill%2Fworkspace_variable_expiration_handler_template"
									/>

									<SettingCard
										{...settingCardProps('variable_expiration_notify_before')}
										class="gap-2"
									>
										<SecondsInput
											bind:seconds={variableExpirationNotifyBeforeSecs}
											disabled={!variableExpirationHasHandler}
											hideSeconds
											hideTotal
										/>
										<div
											class="flex flex-col gap-1 mt-4"
											{...settingAnchor('variable_expiration_remind_every')}
										>
											<span class="text-xs font-semibold text-emphasis"
												>{workspaceSetting('variable_expiration_remind_every').label}</span
											>
											<span class="text-xs text-secondary">
												{workspaceSetting('variable_expiration_remind_every').description}
											</span>
											<SecondsInput
												bind:seconds={variableExpirationRemindEverySecs}
												disabled={!variableExpirationHasHandler}
												clearable
												hideSeconds
												hideTotal
											/>
											{#if variableExpirationRemindEverySecs && variableExpirationRemindEverySecs >= variableExpirationNotifyBeforeSecs}
												<span class="text-xs text-yellow-600 dark:text-yellow-400">
													No reminder will be sent: the interval must be shorter than Notify before
													expiry.
												</span>
											{:else if variableExpirationRuns >= 24}
												<span class="text-xs text-yellow-600 dark:text-yellow-400">
													This runs the handler up to {variableExpirationRuns} times before the value
													expires.
												</span>
											{/if}
										</div>
									</SettingCard>

									<SettingCard
										settingKey={settingKey('variable_expiration_muted_on_user_path')}
										class="gap-2"
									>
										<!-- `w-fit`: the trigger is a flex item of the card, so it would otherwise
										stretch the full width and anchor the popup away from the toggle. -->
										<Popover
											notClickable
											disablePopup={variableExpirationHasHandler}
											placement="bottom-start"
											class="w-fit"
										>
											<Toggle
												bind:checked={variableExpirationMutedOnUserPath}
												disabled={!variableExpirationHasHandler}
												options={{
													right: workspaceSetting('variable_expiration_muted_on_user_path').label
												}}
											/>
											{#snippet text()}
												Select a handler first
											{/snippet}
										</Popover>
									</SettingCard>

									<Alert type="info" title="Runs as g/variable_expiration_handler">
										{#if variableExpirationDraft.selected === 'custom'}
											The handler is executed by the automatically created group
											g/variable_expiration_handler. Rotating a variable means writing to it, so
											grant that group write access to the variables it is meant to rotate. It
											starts with none. A script that carries an on-behalf-of identity is the
											exception: it runs as that user, with their permissions rather than the
											group's.
										{:else}
											The handler is executed by the automatically created group
											g/variable_expiration_handler. It only posts a message, so it needs no access
											to your variables: it is given the path and the expiry date, never the value.
											{#if variableExpirationDraft.selected === 'slack'}
												Access to the Slack bot token is granted for you.
											{/if}
										{/if}
									</Alert>
									<span class="text-xs text-secondary">
										If the handler fails to start, a critical alert is raised once and the handler
										is tried again at every check. The alert is resolved as soon as it starts.
									</span>
								</div>

								<SettingsFooter
									class="mt-6"
									inline
									hasUnsavedChanges={hasVariableExpirationChanges}
									onSave={editVariableExpirationHandler}
									onDiscard={discardVariableExpirationChanges}
									saveLabel="Save variable expiration handler"
									disabled={!$enterpriseLicense && variableExpirationDraft.selected !== 'custom'}
								/>
							</Section>
						{:else if tab == 'critical_alerts'}
							<SettingsPageHeader {...sectionHeaderProps('critical_alerts')} />
							<div class="flex flex-col gap-6 py-4">
								{#if !$enterpriseLicense}
									<Alert type="info" title="Workspace critical alerts is an EE feature">
										Workspace critical alerts is a Windmill Enterprise Edition feature that sends
										notifications to workspace admins when critical events occur.
									</Alert>
								{/if}
								<div {...settingAnchor('mute_critical_alerts')} class="w-fit">
									<Toggle
										disabled={!$enterpriseLicense}
										bind:checked={criticalAlertUIMuted}
										options={{ right: workspaceSetting('mute_critical_alerts').label }}
									/>
								</div>

								<div class="flex gap-2">
									<Button
										disabled={!$enterpriseLicense}
										on:click={() => isCriticalAlertsUIOpen.set(true)}
										btnClasses="w-fit"
									>
										Show critical alerts
									</Button>
								</div>
							</div>

							<SettingsFooter
								hasUnsavedChanges={hasCriticalAlertMuteChanges}
								onSave={editCriticalAlertMuteSetting}
								onDiscard={() => {
									criticalAlertUIMuted = initialCriticalAlertUIMuted
								}}
								saveLabel="Save mute setting"
								disabled={!$enterpriseLicense}
							/>
						{:else if tab == 'ai'}
							<AISettings
								bind:this={aiSettingsComponent}
								initialConfig={aiInitialConfig}
								bind:hasUnsavedChanges={hasAiSettingsChanges}
								{hasInstanceAiConfig}
								{usesInstanceAiConfig}
								{instanceAiSummary}
								onSave={(savedConfig, copilotSettingsState) => {
									aiInitialConfig = savedConfig
									if (!copilotSettingsState) {
										return
									}
									hasInstanceAiConfig = copilotSettingsState.has_instance_ai_config
									usesInstanceAiConfig = copilotSettingsState.uses_instance_ai_config
									instanceAiSummary = copilotSettingsState.instance_ai_summary
								}}
							/>
						{:else if tab == 'windmill_data_tables'}
							<DataTableSettings bind:dataTableSettings bind:this={dataTableSettingsComponent} />
						{:else if tab == 'windmill_lfs'}
							<StorageSettings
								bind:s3ResourceSettings
								{s3ResourceSavedSettings}
								onSave={() => {
									s3ResourceSavedSettings = clone(s3ResourceSettings)
								}}
								onDiscard={() => {
									s3ResourceSettings = clone(s3ResourceSavedSettings)
								}}
							/>
						{:else if tab == 'volume_storage'}
							<VolumeStorageSettings
								bind:s3ResourceSettings
								{s3ResourceSavedSettings}
								onSave={() => {
									s3ResourceSavedSettings = clone(s3ResourceSettings)
								}}
								onDiscard={() => {
									s3ResourceSettings = clone(s3ResourceSavedSettings)
								}}
							/>
						{:else if tab == 'dbt'}
							<DbtSettings
								bind:dbtSettings
								bind:dbtSavedSettings
								onDiscard={() => {
									dbtSettings = clone(dbtSavedSettings)
								}}
							/>
						{:else if tab == 'ducklake'}
							<DucklakeSettings
								bind:ducklakeSettings
								bind:ducklakeSavedSettings
								onSave={() => {
									ducklakeSavedSettings = clone(ducklakeSettings)
								}}
								onDiscard={() => {
									ducklakeSettings = clone(ducklakeSavedSettings)
								}}
							/>
						{:else if tab == 'git_sync'}
							{#if $workspaceStore}
								<GitSyncSection />
							{:else}
								<div class="flex items-center justify-center p-8">
									<div class="text-sm text-secondary">Loading workspace...</div>
								</div>
							{/if}
						{:else if tab == 'dependencies'}
							<WorkspaceDependenciesSettings />
						{:else if tab == 'default_app'}
							<SettingsPageHeader {...sectionHeaderProps('default_app')} />
							{#if !$enterpriseLicense}
								<Alert type="warning" title="Windmill EE only feature">
									Default app can only be set on Windmill Enterprise Edition.
								</Alert>
							{:else}
								<Alert type="info" title="Default app must be accessible to all operators">
									Make sure the default app is shared with all the operators of this workspace
									before turning this feature on.
								</Alert>
							{/if}
							<SettingCard {...settingCardProps('default_app')} class="mt-6">
								<ScriptPicker bind:scriptPath={workspaceDefaultAppPath} itemKind="app" clearable />
							</SettingCard>

							<SettingCard {...settingCardProps('app_rate_limiting')} class="mt-6">
								<TextInput
									inputProps={{ type: 'number', placeholder: '0 (disabled)' }}
									bind:value={publicAppRateLimitPerMinute}
									class="w-48"
								/>
								<span class="text-hint text-2xs">executions per minute per server</span>
							</SettingCard>

							<SettingCard {...settingCardProps('app_guests')} class="mt-6">
								{#if !guestsAvailable}
									<Alert type="info" title="Not available on Windmill Cloud" size="xs">
										Guests require a self-hosted instance or a dedicated Windmill Cloud deployment.
									</Alert>
									{#if initialGuestJwtPublicKey || initialGuestJwtJwksUrl}
										<div class="mt-3 flex flex-row items-center gap-3">
											<span class="text-hint text-2xs">
												A guest JWT verification key is stored for this workspace and cannot be
												used.
											</span>
											<Button unifiedSize="xs" variant="default" onclick={clearGuestJwtKey}>
												Clear stored key
											</Button>
										</div>
									{/if}
								{:else}
									{#if guestUsage}
										<span class="text-hint text-2xs">
											{guestUsage.guest_count} of {guestUsage.free_allowance} free guests used across
											this instance in the last {guestUsage.window_days} days.
											{#if guestUsage.metered}
												Beyond that, every four guests count as one seat{guestUsage.guest_seats > 0
													? ` (${guestUsage.guest_seats} now)`
													: ''}.
											{:else}
												Beyond that, new guests are refused until the count drops; an Enterprise
												license meters them instead.
											{/if}
										</span>
									{/if}
									<div class="mt-4 flex flex-col gap-2 border-t pt-4">
										<div class="text-xs font-semibold text-emphasis">
											Guest JWT verification key
										</div>
										<div class="text-2xs text-hint">
											A guest can also enter through a JWT your own backend mints and signs, with no
											identity-provider round-trip, for iframe embedding. The token must carry
											<code>email</code>, <code>workspace_id</code>, <code>app_path</code> and
											<code>exp</code> (lifetime capped at 24h); it opens only the app named by
											<code>app_path</code>. Accepted algorithms: RS256/384/512, PS256/384/512,
											ES256/384. Symmetric algorithms (HS*) are refused. Configure one key, a PEM
											public key or a JWKS URL (which must be https). Point it at an issuer you
											control: any token that key signs carrying these claims is accepted, so a
											shared multi-tenant issuer is not a good fit.
										</div>
										<ToggleButtonGroup bind:selected={guestJwtKeyType}>
											{#snippet children({ item })}
												<ToggleButton {item} value="pem" label="PEM public key" />
												<ToggleButton {item} value="jwks" label="JWKS URL" />
											{/snippet}
										</ToggleButtonGroup>
										{#if guestJwtKeyType === 'pem'}
											<TextInput
												underlyingInputEl="textarea"
												class="font-mono text-xs"
												autosizeParams={{ minHeight: 128 }}
												inputProps={{
													placeholder: '-----BEGIN PUBLIC KEY-----\n...\n-----END PUBLIC KEY-----'
												}}
												bind:value={guestJwtPublicKey}
											/>
										{:else}
											<TextInput
												inputProps={{
													placeholder: 'https://issuer.example.com/.well-known/jwks.json'
												}}
												bind:value={guestJwtJwksUrl}
											/>
										{/if}
										<div class="text-2xs text-hint">
											Leave empty to fall back to the instance's configured JWT issuer (<code
												>JWT_EXT_JWKS_URL</code
											>), if one is set. Set a key here to trust a different issuer for this
											workspace.
										</div>
									</div>
								{/if}
							</SettingCard>

							<SettingsFooter
								class="mt-8"
								hasUnsavedChanges={hasDefaultAppChanges}
								onSave={saveDefaultAppSettings}
								onDiscard={discardDefaultAppSettingsChanges}
								saveLabel="Save app settings"
								disabled={!$enterpriseLicense &&
									effectiveGuestJwt.pem === initialGuestJwtPublicKey &&
									effectiveGuestJwt.jwks === initialGuestJwtJwksUrl}
							/>
						{:else if tab == 'native_triggers'}
							{#if $workspaceStore}
								{#await import('$lib/components/workspaceSettings/WorkspaceIntegrations.svelte') then { default: WorkspaceIntegrations }}
									<WorkspaceIntegrations />
								{/await}
							{:else}
								<div class="flex items-center justify-center p-8">
									<div class="text-sm text-secondary">Loading workspace...</div>
								</div>
							{/if}
						{:else if tab == 'encryption'}
							<SettingsPageHeader {...sectionHeaderProps('encryption')} />
							<SettingCard {...settingCardProps('encryption_key')} class="mt-6">
								<div class="flex gap-2">
									<TextInput
										inputProps={{
											id: 'workspace-encryption-key',
											placeholder: '*'.repeat(64)
										}}
										bind:value={editedWorkspaceEncryptionKey}
										error={encryptionKeyValidationError}
									/>
									<Button
										variant="default"
										unifiedSize="md"
										on:click={() => {
											loadWorkspaceEncryptionKey()
										}}>Load current key</Button
									>
								</div>
								{#if encryptionKeyValidationError}
									<div class="text-xs text-red-600">
										{encryptionKeyValidationError}
									</div>
								{/if}
							</SettingCard>

							<SettingsFooter
								class="mt-8"
								hasUnsavedChanges={hasEncryptionKeyChanges}
								onSave={setWorkspaceEncryptionKey}
								onDiscard={discardEncryptionKeySettingsChanges}
								saveLabel="Save & Re-encrypt workspace"
								disabled={!!encryptionKeyValidationError || workspaceReencryptionInProgress}
							/>
						{:else if tab == 'shared_ui'}
							<SharedUiSettings />
						{:else if tab == 'trashbin'}
							<SettingsPageHeader {...sectionHeaderProps('trashbin')} />
							<div class="mt-4">
								<Trashbin />
							</div>
						{/if}
					</div>
				</div>
			</div>
		{/snippet}
	{:else}
		<PageHeaderContent separator="always" />
		<MemberWorkspaceSettings />
	{/if}
</CenteredPage>

<UnsavedConfirmationModal
	getInitialAndModifiedValues={getAllUnsavedChanges}
	onDiscardChanges={discardAllChanges}
	triggerOnSearchParamsChange={true}
	tabMode={true}
/>

<ConfirmationModal
	open={confirmSigningSecretRemoval}
	title="Remove the signing secret"
	confirmationText="Remove and disconnect"
	onConfirmed={() => saveSlackSigningSecret(true)}
	onCanceled={() => {
		confirmSigningSecretRemoval = false
	}}
>
	<span>
		Slack is connected to {slack_team_name} through this workspace's Slack app, and that connection needs
		the app's signing secret. Removing it disconnects Slack. You can connect again afterwards.
	</span>
</ConfirmationModal>

<ConfirmationModal
	open={confirmSlackAppDelete}
	title="Delete the workspace's Slack app"
	confirmationText="Delete and disconnect"
	onConfirmed={() => deleteSlackOAuthConfig(true)}
	onCanceled={() => {
		confirmSlackAppDelete = false
	}}
>
	<span>
		This deletes this workspace's Slack app settings and disconnects Slack{slack_team_name
			? ` from ${slack_team_name}`
			: ''}: its command script, Slack bot token and agent channels are removed. You can connect
		again afterwards.
	</span>
</ConfirmationModal>

<ConfirmationModal
	open={yamlConfirm !== undefined}
	title="Unsaved changes detected"
	confirmationText="Discard changes"
	onConfirmed={confirmYamlSwitch}
	onCanceled={() => {
		yamlConfirm = undefined
	}}
>
	<span>
		{yamlConfirm === 'enter'
			? 'Switching to YAML mode discards the changes you made in this pane.'
			: 'Leaving YAML mode discards the changes you made in the editor.'}
	</span>
</ConfirmationModal>

{#snippet settingsActions()}
	{#if canAdmin}
		{#key yamlToggleKey}
			<Toggle bind:checked={() => yamlMode, setYamlMode} options={{ right: 'YAML' }} size="sm" />
		{/key}
	{/if}
	{#if $superadmin}
		<!-- Goes into a menu on a phone, where the AI session button that ends the row would
		     otherwise squeeze the breadcrumb under these controls. -->
		{#if pageHeader.actionFold >= 1}
			<DropdownV2
				size="sm"
				items={[{ displayName: 'Instance settings', href: '#superadmin-settings' }]}
			/>
		{:else}
			<Button variant="default" unifiedSize="sm" href="#superadmin-settings">
				Instance settings
			</Button>
		{/if}
	{/if}
	<!-- No main action on this page: the session button ends the row. -->
	<OpenInSessionButton source={sessionSource} />
{/snippet}

<style>
</style>
