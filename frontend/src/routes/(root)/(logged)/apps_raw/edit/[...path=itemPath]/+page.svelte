<script lang="ts">
	import { onDestroy, tick, untrack } from 'svelte'
	import { stripNewDraftFlag, stripNewDraftFlagOnSave, shouldSeedNewDraft } from '$lib/newDraftFlag'

	import { AppService } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { useRoleCapabilities, workspaceListLoaded } from '$lib/operatorWriteRights'
	import { readFieldsRecursively } from '$lib/utils'
	import { goto } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import DiffDrawer from '$lib/components/DiffDrawer.svelte'
	import type { HiddenRunnable } from '$lib/components/apps/types'
	import RawAppEditor from '$lib/components/raw_apps/RawAppEditor.svelte'
	import AppRenderTrustGate from '$lib/components/apps/AppRenderTrustGate.svelte'
	import { copilotInfo, copilotWorkspace } from '$lib/aiStore'
	import { loadCopilot } from '$lib/components/copilot/loadCopilot'
	import { get } from 'svelte/store'
	import { openEditorInSession } from '$lib/components/sessions/sessionSwitch.svelte'
	import { stateSnapshot } from '$lib/svelte5Utils.svelte'
	import { page } from '$app/state'
	import { recentItems } from '$lib/components/home/recentItems.svelte'
	import {
		type RawAppData,
		DEFAULT_DATA,
		extractDataConfig
	} from '$lib/components/raw_apps/dataTableRefUtils'
	import { importStore } from '$lib/components/apps/store'
	import { seedKey, takeSeedConsent } from '$lib/components/apps/seedConsent'
	import { UserDraft, draftValuesEqual } from '$lib/userDraft.svelte'
	import { withoutSharedPolicySettings } from '$lib/components/apps/editor/appDraftSettings'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { usePageDraftSync } from '$lib/components/usePageDraftSync.svelte'
	import { OtherUserDraftLoad } from '$lib/components/otherUserDraftLoad.svelte'
	import { armRestartOnFirstInteraction, runResetToDeployed } from '$lib/userDraftToast'
	import DraftEditorModals from '$lib/components/common/confirmationModal/DraftEditorModals.svelte'
	import { asAppIcon, draftIcon, type AppIcon } from '$lib/components/apps/appIcon'
	import UnsavedConfirmationModal from '$lib/components/common/confirmationModal/UnsavedConfirmationModal.svelte'
	import { type OtherDraftUser } from '$lib/components/common/confirmationModal/OtherUsersDraftsModal.svelte'
	import RawAppTemplatePicker, {
		type RawAppBuildMode,
		type RawAppTemplatePickerResult
	} from '$lib/components/raw_apps/RawAppTemplatePicker.svelte'
	import {
		BUILDER_FRAMEWORK_TEMPLATES,
		react19Template,
		STARTER_RUNNABLES
	} from '$lib/components/raw_apps/templates'

	type RawAppDraft = {
		files: Record<string, string>
		runnables: Record<string, any>
		data: RawAppData
		summary: string
		policy?: any
		custom_path?: string
		labels?: string[]
		/** `null` for none; absent in a draft that predates the icon, which keeps the deployed one. */
		icon?: AppIcon | null
		/** User-typed path the home list renders, set only when it differs
		 *  from the deployed/seeded `savedApp.path`. */
		draft_path?: string
		/** The app_version the draft forked from; the server derives `draft.base`
		 *  from it. */
		parent_version?: number
	}

	let files: Record<string, string> | undefined = $state(undefined)
	let runnables = $state({})
	/** Data configuration including tables and creation policy */
	let data: RawAppData = $state({ ...DEFAULT_DATA })
	let newPath = $state('')
	// let lastVersion = 0
	let policy: any = $state({})
	let summary = $state('')
	let labels = $state<string[] | undefined>(undefined)
	let icon = $state.raw<AppIcon | undefined>(undefined)
	/** User-typed path from `RawAppEditorHeader` when it differs from
	 *  `savedApp.path`; mirrored into the draft below as `draft_path` for the
	 *  home list's friendly name. */
	let pendingDraftPath = $state<string | undefined>(undefined)
	/** The labels and icon the header is editing, mirrored into the draft. */
	let pendingDraftSettings = $state<{ labels: string[]; icon: AppIcon | null } | undefined>(
		undefined
	)

	let savedApp:
		| {
				value: {
					files: Record<string, { code: string }>
					runnables: Record<string, HiddenRunnable>
				}
				path: string
				summary: string
				policy: any
				custom_path?: string
				labels?: string[]
				icon?: AppIcon
				no_deployed?: boolean
		  }
		| undefined = $state(undefined)
	let redraw = $state(0)
	let path = page.params.path ?? ''
	/** Opens the new-app picker on a brand-new draft (`new_draft=true`): build with AI, or pick
	 * React/Svelte + data config before the editor goes live. */
	let templatePicker = $state(false)
	/** Where this load's content came from when it is not a saved app, draft or a built-in
	 * template (an import, another app's version): the editor mounts it only once the user runs
	 * it. */
	let seedSource = $state<string | undefined>(undefined)
	/** Remounts the gate per seeded load, so running one seed does not run the next. */
	let seedLoad = $state(0)
	/** The deployed version this page's last load read, which the trust gate asks about. Only a
	 * load sets it, not this editor's own deploys, which must not remount it. */
	let loadedVersion = $state<number | undefined>(undefined)
	/** The deployed app may turn isolation off; a draft alone never decides it. */
	let sandboxOptional = $state(false)
	/** Whose draft the last load put in the editor, when it is another member's. */
	let draftOwner = $state<string | undefined>(undefined)
	function seededFrom(source: string, consentKey?: string) {
		// The product's own fork control was the user's action already.
		if (consentKey && takeSeedConsent(consentKey)) return
		seedSource = source
		seedLoad++
	}

	/** Deployed raw-app bundle this load, the baseline the autosave `discardIf`
	 * compares against. `undefined` for draft-only paths so they never
	 * self-destruct by matching a non-existent baseline. */
	let deployedBaseline = $state<RawAppDraft | undefined>(undefined)

	// Page-level draft orchestration. Keyed on the REACTIVE `page.params.path`,
	// not the mount-scoped `path` `let`: this page is not remounted on a
	// same-route navigation, so the post-deploy `goto` (draft_{uuid} → the
	// chosen path) must re-key the autosave handle onto the new path. Keying on
	// the non-reactive `path` left the handle stuck on the old draft path, so
	// edits to the just-deployed app autosaved to a dead key (autosave appeared
	// broken). See /scripts/edit, which derives its draft path the same way.
	// effectivePath omitted: the live-editor-draft entry is owned by RawAppEditor.
	const roleCaps = useRoleCapabilities()
	const composeOnlyApps = $derived($roleCaps.apps === 'compose')

	const draftSync = usePageDraftSync<RawAppDraft>({
		itemKind: 'raw_app',
		path: () => page.params.path ?? '',
		workspace: () => $workspaceStore,
		// Autosaves landing back on the deployed raw app become deletes, so
		// reverting edits clears the draft instead of leaving a no-op behind.
		discardIf: (val) => deployedBaseline !== undefined && draftValuesEqual(val, deployedBaseline)
	})

	// Persist the bundle whenever any of the four pieces of state changes.
	$effect(() => {
		const currentFiles = files
		if (!currentFiles) return
		readFieldsRecursively(currentFiles)
		readFieldsRecursively(runnables)
		readFieldsRecursively(data)
		readFieldsRecursively(policy)
		void summary
		void pendingDraftPath
		void pendingDraftSettings
		// Who can open a deployed app is set from the Share dialog, not drafted; the custom URL is
		// the deployed one.
		const deployed = deployedBaseline !== undefined
		draftSync.draft = {
			files: currentFiles,
			runnables,
			data,
			summary,
			policy: deployed ? withoutSharedPolicySettings(policy) : policy,
			custom_path: savedApp?.custom_path,
			labels: pendingDraftSettings ? pendingDraftSettings.labels : (labels ?? []),
			icon: pendingDraftSettings ? pendingDraftSettings.icon : (icon ?? null),
			parent_version: parentVersion,
			// Persist the typed path as `draft_path` only when it actually differs
			// from the current path — a `draft_path` equal to the baseline is a
			// no-op that would block the draft from deduping against the deployed
			// app (which carries none). Drops back out on a revert or deploy.
			...(pendingDraftPath && pendingDraftPath !== (savedApp?.path ?? '')
				? { draft_path: pendingDraftPath }
				: {})
		} as RawAppDraft
	})

	/** Normalize a raw-app `value` into the editor's `data` config, supporting
	 * the old nested `creation` / `datatables` shapes. `undefined` when the
	 * value carries no data config (caller keeps the current/default `data`). */
	function extractRawApp(app: any) {
		runnables = app.value.runnables
		// Support old formats and new format
		const extractedData = extractDataConfig(app.value)
		if (extractedData) data = extractedData
		files = app.value.files
		summary = app.summary
		labels = app.labels
		icon = asAppIcon(app.icon)
		// lastVersion = app.version
		policy = app.policy
		// Prefer the saved `draft_path` so the topbar shows the pending name, not
		// the `draft_{uuid}` URL. See /flows/edit's loader.
		newPath = (app as any).draft_path ?? app.path
	}

	/** Increments per `loadApp` call. Stale loads (e.g. when picker
	 * navigation races a draft-discard reload) bail at the next checkpoint
	 * after their captured token no longer matches. */
	let loadAppToken = 0
	/** Drops the previous load's `new_draft` strip-on-save listener. */
	let cleanupNewDraftFlag: (() => void) | undefined
	onDestroy(() => cleanupNewDraftFlag?.())
	/** No deployed row at the URL path; flips RawAppEditor's deploy from
	 * `updateApp` to `createApp`. See /apps/edit's `isNewApp`. */
	let isNewApp = $state(false)
	let otherDraftsUsers = $state<OtherDraftUser[]>([])
	let loadedFromDraft = $state(false)
	let othersModalOpen = $state(false)
	let draftSavedAt = $state<string | undefined>(undefined)
	let deployedAt = $state<string | undefined>(undefined)
	// The app_version the draft forked from, and the deployed head, for the exact
	// staleness check (vs the drifting timestamps). `parentVersion` is what the
	// bundle carries: an own draft keeps the version it forked from; a fresh
	// checkout forks from the head.
	let parentVersion = $state<number | undefined>(undefined)
	let draftBaseVersion = $state<string | undefined>(undefined)
	let deployedHeadVersion = $state<string | undefined>(undefined)
	let deployedBy = $state<string | undefined>(undefined)
	async function loadApp(opts: { getDraft?: boolean } = {}): Promise<void> {
		const getDraft = opts.getDraft ?? true
		const tok = ++loadAppToken
		seedSource = undefined
		cleanupNewDraftFlag?.()
		cleanupNewDraftFlag = undefined
		// `?new_draft=true` (from `/apps_raw/add`'s redirect): a fresh, never-saved
		// `draft_{uuid}` path. Skip the backend fetch (would 404) and seed every
		// piece of state RawAppEditor needs — rendering gates on `files`, so an
		// unset `files` blanks the page. `path = ''` for the friendly auto-name.
		// Skip the seed branch once the draft is persisted this session so a stale
		// `?new_draft` loads the saved draft instead of blanking it — see
		// shouldSeedNewDraft.
		if (shouldSeedNewDraft(page.url.searchParams, $workspaceStore, 'raw_app', path)) {
			await workspaceListLoaded()
			if (tok !== loadAppToken) return
			isNewApp = true
			// Page reused across same-route nav: clear the previous path's
			// draft-presence state so it doesn't bleed onto the fresh draft.
			otherDraftsUsers = []
			loadedFromDraft = false
			// Nothing is deployed at the new path: the trust gate asks about nothing.
			loadedVersion = undefined
			draftOwner = undefined
			draftSavedAt = undefined
			deployedAt = undefined
			parentVersion = undefined
			draftBaseVersion = undefined
			deployedHeadVersion = undefined
			deployedBy = undefined
			// `labels` is route-level state; reset it too so a fresh draft doesn't
			// inherit (and then deploy) the previously-opened app's labels. The
			// import branch re-seeds it via extractRawApp below.
			labels = undefined
			icon = undefined
			// Brand-new raw app: no deployed baseline, so never discard-on-equal.
			deployedBaseline = undefined
			// Must be read before autosave is suspended below: the first interaction resumes it, and
			// a version landing after that would be saved as the user's first edit.
			const templateId = page.url.searchParams.get('template_id')
			let forkedVersion: { path: string; value: any } | undefined
			if (templateId) {
				try {
					forkedVersion = await AppService.getAppByVersion({
						workspace: $workspaceStore!,
						id: parseInt(templateId)
					})
					if (tok !== loadAppToken) return
					// Rendering gates on `files`, which a low-code app's version lacks.
					if (!forkedVersion.value?.files) throw new Error('this version has no source files')
				} catch (err: any) {
					if (tok !== loadAppToken) return
					forkedVersion = undefined
					console.error('Error loading template', err)
					sendUserToast('Error loading template: ' + (err.body ?? err.message), true)
				}
			}
			// Suspend autosave across the bootstrap: the seed template and the
			// picker's `onStart` are programmatic writes that must not POST as the
			// first edit. Resume on first interaction (the template-card click or
			// picker X) so the choice persists but earlier mutations don't.
			if ($workspaceStore) {
				UserDraft.stopSync('raw_app', path, { workspace: $workspaceStore })
				armRestartOnFirstInteraction($workspaceStore, 'raw_app', path)
				// Keep `?new_draft=true` until the backend confirms the first autosave,
				// so a refresh before any edit re-seeds here instead of 404-ing on the
				// never-persisted `draft_{uuid}` path.
				cleanupNewDraftFlag = stripNewDraftFlagOnSave({
					workspace: $workspaceStore,
					itemKind: 'raw_app',
					path
				})
			}
			// No run-as user: the deploy dialog resolves it, the folder's default first.
			const defaultPolicy = {
				execution_mode: 'publisher',
				sandbox: true
			} as any
			// Explicit path seed: the fork-a-draft handoff re-homes the source
			// path into the forker's namespace and passes it here.
			const pathParam = page.url.searchParams.get('seed_path')
			// One-shot YAML/JSON import handoff, carried via $importStore or
			// sessionStorage. Wrapped exports carry { summary, value, policy }; bare ones the value.
			let importRaw: any = $importStore
			if ($importStore) {
				$importStore = undefined
			}
			if (!importRaw) {
				const sessionData = sessionStorage.getItem('rawAppImport')
				if (sessionData) {
					sessionStorage.removeItem('rawAppImport')
					try {
						importRaw = JSON.parse(sessionData)
					} catch {
						importRaw = undefined
					}
				}
			}
			const importedValue = importRaw && 'value' in importRaw ? importRaw.value : importRaw
			// Rendering gates on `files`; only honor imports that carry them.
			if (importedValue?.files) {
				sendUserToast('Loaded from YAML/JSON')
				seededFrom('an import')
				const importedSummary = ('value' in importRaw ? importRaw.summary : '') ?? ''
				const statedPolicy = 'value' in importRaw ? importRaw.policy : undefined
				// The import becomes a new app, which runs isolated whatever the file says.
				const importedPolicy = statedPolicy ? { ...statedPolicy, sandbox: true } : defaultPolicy
				savedApp = {
					summary: importedSummary,
					value: importedValue,
					path: '',
					policy: importedPolicy,
					custom_path: undefined
				}
				extractRawApp({ summary: importedSummary, value: importedValue, policy: importedPolicy })
				newPath = pathParam ?? ''
				// Imported content is the starting state — skip the picker.
				templatePicker = false
				if (importRaw.openInAiSession && files) {
					const app = { files, runnables, data, summary, policy }
					void tick().then(() => handOffToSession(app))
				}
				return
			}
			if (forkedVersion) {
				sendUserToast('App loaded from template')
				seededFrom(
					`version ${templateId} of the app ${forkedVersion.path}`,
					seedKey('template_id', templateId!, $workspaceStore!)
				)
				// Not the source's policy: it names the user the source's runnables run as.
				savedApp = {
					summary: '',
					value: forkedVersion.value,
					path: '',
					policy: defaultPolicy,
					custom_path: undefined
				}
				extractRawApp({ summary: '', value: forkedVersion.value, policy: defaultPolicy })
				newPath = pathParam ?? ''
				templatePicker = false
				return
			}
			// Seed the React 19 template so the editor has a usable state even if the
			// user dismisses the picker without selecting.
			const seedFiles = {
				...(composeOnlyApps ? BUILDER_FRAMEWORK_TEMPLATES.react19 : react19Template)
			}
			const seedRunnables = starterRunnables()
			savedApp = {
				summary: '',
				value: { files: seedFiles as any, runnables: seedRunnables as any },
				path: '',
				policy: defaultPolicy,
				custom_path: undefined
			}
			files = seedFiles
			runnables = seedRunnables
			data = { ...DEFAULT_DATA }
			summary = ''
			policy = defaultPolicy
			newPath = ''
			templatePicker = true
			return
		}
		// Falling through with `?new_draft=true` still set means the draft is
		// already persisted (see shouldSeedNewDraft) — drop the now-meaningless
		// flag so it doesn't linger in the URL / remembered nav route.
		stripNewDraftFlag()
		const backendApp = (await AppService.getAppByPath({
			path: page.params.path ?? '',
			workspace: $workspaceStore!,
			getDraft,
			rawApp: true
		})) as any
		if (tok !== loadAppToken) return
		// A draft-only app has no page for Home's card to open.
		if (!backendApp.no_deployed) {
			recentItems.record($workspaceStore!, {
				kind: 'raw_app',
				path: backendApp.path,
				summary: backendApp.summary,
				via: 'edit'
			})
		}
		// `other_drafts_users` only computed when `getDraft`; don't clobber the
		// known list on a `getDraft:false` reload. See /scripts/edit's loader.
		if (getDraft) {
			otherDraftsUsers = (backendApp.other_drafts_users ?? []) as OtherDraftUser[]
		}
		draftSync.recordRemoteSync(backendApp.draft_saved_at as string | undefined)
		isNewApp = !!backendApp.no_deployed
		sandboxOptional = !backendApp.no_deployed && backendApp.sandbox_optional === true
		// Per-response, NOT sticky: a later no-own-draft load in the same editor
		// must reset this so it can't wrongly force overlay mode.
		const hasOwnDraft = !!backendApp.is_draft
		loadedFromDraft = hasOwnDraft
		// Deploy timestamp is `backendApp.created_at`; skip when `no_deployed`.
		// See /apps/edit's loader.
		draftSavedAt = backendApp.draft_saved_at as string | undefined
		deployedAt = backendApp.no_deployed ? undefined : (backendApp.created_at as string | undefined)
		deployedBy = backendApp.no_deployed ? undefined : (backendApp.created_by as string | undefined)
		// Head = the last entry of the deployed `versions`. The base the bundle
		// carries is the draft's own; a draft that predates the base keeps none
		// (stamping the head would hide whatever it is behind), and only a fresh
		// checkout forks from the head.
		const versions = backendApp.versions as number[] | undefined
		const headVersion =
			backendApp.no_deployed || !Array.isArray(versions) ? undefined : versions[versions.length - 1]
		deployedHeadVersion = headVersion != null ? String(headVersion) : undefined
		loadedVersion = headVersion ?? undefined
		draftBaseVersion = backendApp.draft_base as string | undefined
		parentVersion = hasOwnDraft
			? draftBaseVersion != null
				? Number(draftBaseVersion)
				: undefined
			: headVersion
		// Deployed baseline for the autosave `discardIf`, captured BEFORE the swap
		// below mutates `backendApp`. Mirrors the bundle `$effect`'s shape (minus
		// the edit-only `draft_path`) so an unedited draft compares equal.
		// `undefined` when there's no deployed row.
		deployedBaseline = backendApp.no_deployed
			? undefined
			: (structuredClone(
					stateSnapshot({
						files: backendApp.value?.files ?? {},
						runnables: backendApp.value?.runnables ?? {},
						data: extractDataConfig(backendApp.value) ?? { ...DEFAULT_DATA },
						summary: backendApp.summary ?? '',
						policy: withoutSharedPolicySettings(backendApp.policy),
						custom_path: backendApp.custom_path,
						labels: backendApp.labels ?? [],
						icon: asAppIcon(backendApp.icon) ?? null,
						parent_version: parentVersion
					})
				) as RawAppDraft)
		// The raw-app autosave stores a flat `RawAppDraft`, but this loader (and
		// `extractRawApp`) needs the deployed shape with `files`/`runnables`/`data`
		// under `.value` and the rest top-level. Re-wrap the saved draft (`.draft`):
		//   - `no_deployed`: no deployed row — synthesize the wrapper.
		//   - deployed + draft: keep deployed metadata, swap in the editable fields.
		const savedRawAppDraft = backendApp.draft as
			| {
					files?: any
					runnables?: any
					data?: any
					summary?: string
					policy?: any
					custom_path?: string
					labels?: string[]
					icon?: AppIcon | null
					draft_path?: string
			  }
			| undefined
		// Surface the saved `draft_path` on `backendApp` so `extractRawApp` seeds
		// `newPath` with the friendly name, not the `draft_{uuid}` URL.
		if (savedRawAppDraft?.draft_path) {
			;(backendApp as any).draft_path = savedRawAppDraft.draft_path
		}
		if (backendApp.no_deployed) {
			backendApp.value = {
				files: savedRawAppDraft?.files ?? {},
				runnables: savedRawAppDraft?.runnables ?? {},
				data: savedRawAppDraft?.data
			}
			backendApp.summary = savedRawAppDraft?.summary ?? ''
			backendApp.policy = savedRawAppDraft?.policy ?? { execution_mode: 'publisher', sandbox: true }
			backendApp.custom_path = savedRawAppDraft?.custom_path
			backendApp.labels = savedRawAppDraft?.labels
			backendApp.icon = savedRawAppDraft?.icon ?? undefined
			backendApp.path = page.params.path ?? ''
		} else if (savedRawAppDraft) {
			backendApp.value = {
				...(backendApp.value ?? {}),
				files: savedRawAppDraft.files ?? backendApp.value?.files ?? {},
				runnables: savedRawAppDraft.runnables ?? backendApp.value?.runnables ?? {},
				data: savedRawAppDraft.data ?? backendApp.value?.data
			}
			if (savedRawAppDraft.summary !== undefined) backendApp.summary = savedRawAppDraft.summary
			// Who can open the app and its custom URL stay the deployed ones: a draft saved before
			// a Share change must not revert it.
			if (savedRawAppDraft.policy !== undefined)
				backendApp.policy = {
					...savedRawAppDraft.policy,
					execution_mode: backendApp.policy.execution_mode
				}
			if (savedRawAppDraft.labels !== undefined) backendApp.labels = savedRawAppDraft.labels
			backendApp.icon = draftIcon(savedRawAppDraft, backendApp.icon)
		}
		const backendApp_ = structuredClone(stateSnapshot(backendApp))
		savedApp = {
			summary: backendApp_.summary,
			value: backendApp_.value as any,
			path: backendApp_.path,
			// The deployed policy, not the draft's swapped in above: the header and the settings
			// measure what a deploy changes against it. A deployed app's custom path is never
			// swapped in, so the row's is the deployed one.
			policy: deployedBaseline
				? structuredClone(stateSnapshot(deployedBaseline.policy))
				: backendApp_.policy,
			custom_path: backendApp_.custom_path,
			labels: backendApp_.labels,
			icon: asAppIcon(backendApp_.icon),
			no_deployed: backendApp_.no_deployed
		}
		// Extract the effective raw app into the editor's local pieces. The bundle
		// $effect re-mirrors them into `draftSync.draft`; the first write is
		// swallowed by `acquireEntry`'s seed guard, so no POST.
		extractRawApp(backendApp)
		// "Load another user's draft" handoff: their value is a flat RawAppDraft
		// bundle. Override the local pieces with it; overlay mode (we have our own
		// draft) hard-locks saves until the user confirms overwriting. The bundle
		// $effect's write to `draftSync.draft` is blocked by the lock. See /scripts.
		const pendingLoad = getDraft
			? OtherUserDraftLoad.takePending($workspaceStore!, 'raw_app', path)
			: undefined
		draftOwner = pendingLoad?.ownerLabel
		// Revisiting a path whose overlay was never confirmed/reset: drop the stale
		// lock so editing our own draft works again. See /scripts/edit's loader.
		if (!pendingLoad && OtherUserDraftLoad.isActive($workspaceStore!, 'raw_app', path)) {
			OtherUserDraftLoad.clear($workspaceStore!, 'raw_app', path)
		}
		if (pendingLoad) {
			const v = pendingLoad.value as RawAppDraft
			files = v.files ?? {}
			runnables = v.runnables ?? {}
			data = extractDataConfig(v) ?? { ...DEFAULT_DATA }
			summary = v.summary ?? ''
			policy = v.policy ?? {}
			labels = v.labels ?? labels
			icon = draftIcon(v, icon)
			// Their draft's own fork base: the bundle is rebuilt from these pieces, so
			// leaving `parentVersion` on ours would deploy their content claiming a base
			// it never had.
			parentVersion = v.parent_version
			draftBaseVersion = v.parent_version != null ? String(v.parent_version) : undefined
			newPath = v.draft_path ?? savedApp?.path ?? path
			if (hasOwnDraft) {
				OtherUserDraftLoad.beginOverlay({
					workspace: $workspaceStore!,
					itemKind: 'raw_app',
					path,
					ownerLabel: pendingLoad.ownerLabel,
					// Mirror the bundle the persist-$effect produces from these pieces,
					// so the cascade write that re-mirrors them isn't seen as an edit.
					loadedValue: {
						files,
						runnables,
						data,
						summary,
						policy: deployedBaseline ? withoutSharedPolicySettings(policy) : policy,
						custom_path: savedApp?.custom_path,
						labels: labels ?? [],
						icon: icon ?? null,
						parent_version: parentVersion,
						...(pendingDraftPath ? { draft_path: pendingDraftPath } : {})
					} as RawAppDraft,
					onResetToOwnDraft: () => loadApp({ getDraft: true })
				})
			}
		}
	}

	$effect(() => {
		// Re-run on workspace OR path change so navigating from one raw app editor
		// to another (e.g. via the workspace picker) reloads the new app.
		const currentPath = page.params.path
		if ($workspaceStore && currentPath !== undefined) {
			// untrack so loadApp's reactive reads (the draft-hint SvelteMap via
			// shouldSeedNewDraft) don't subscribe this effect — else the first
			// autosave's optimistic hint flip re-fires loadApp mid-bootstrap and
			// 404s on the not-yet-POSTed draft. Depend only on path/workspace above.
			untrack(() => {
				// Clear files so RawAppEditor unmounts; it remounts when loadApp
				// completes with fresh data, re-initializing its internal stores.
				files = undefined
				path = currentPath
				loadApp()
			})
		}
	})

	// Single source for "reset the editor to the deployed app": drop the live
	// draft handle and reload without the draft overlay. Shared by the diff
	// drawer's restore, the conflict modal's "load latest deploy", and the
	// AutosaveIndicator's "Reset to deployed" so the three can't drift. A stray
	// `redraw++` here previously remounted RawAppEditor mid-reset (inside the
	// runResetToDeployed stopSync bracket), and the fresh mount's draft write
	// resurrected the draft — so only the diff-drawer restore appeared to do
	// nothing while the AutosaveIndicator path (no remount) worked.
	async function reloadDeployed() {
		draftSync.draft = undefined
		await loadApp({ getDraft: false })
	}

	async function restoreDeployed() {
		if (!savedApp || !$workspaceStore) {
			sendUserToast('Could not restore to deployed', true)
			return
		}
		diffDrawer?.closeDrawer()
		goto(`/apps_raw/edit/${savedApp.path}`)
		// stopSync-bracketed delete + getDraft:false reload; a bare `remove()` +
		// `loadApp()` loses the race. See /scripts/edit's restoreDeployed.
		await runResetToDeployed({
			workspace: $workspaceStore,
			itemKind: 'raw_app',
			path,
			onResetToDeployed: reloadDeployed
		})
	}

	let diffDrawer: DiffDrawer | undefined = $state(undefined)

	function onRestore(restoredApp: any, version?: number) {
		// The gate asks again, about who deployed the version now in the editor.
		if (version !== undefined) loadedVersion = version
		sendUserToast('App restored from previous deployment')
		let prev = restoredApp
		extractRawApp(prev)
		savedApp = {
			summary: prev.summary,
			value: structuredClone(stateSnapshot(prev.value)),
			path: prev.path,
			policy: structuredClone(stateSnapshot(policy)),
			custom_path: prev.custom_path,
			labels: prev.labels
		}
		redraw++
	}

	let rawAppEditor: RawAppEditor | undefined = $state()

	// The starter runnables are inline scripts, which the backend refuses from a role that only
	// composes apps: seeding them would make their very first deploy fail.
	function starterRunnables() {
		return composeOnlyApps ? {} : structuredClone(STARTER_RUNNABLES)
	}

	/** Opens the app in an AI session when sessions are how this user gets AI; false when the
	 *  editor should keep it instead. */
	async function handOffToSession(app: Omit<RawAppDraft, 'draft_path'>): Promise<boolean> {
		const workspace = $workspaceStore
		// Inside a session's preview the sessions page refuses to render, so the editor keeps it.
		if (window.self !== window.top) return false
		if (!workspace) return false
		if (get(copilotWorkspace) !== workspace) await loadCopilot(workspace)
		if (get(copilotWorkspace) !== workspace || !get(copilotInfo).enabled) return false
		// The session loads the app by path, so it is saved before it opens. `new_draft` tells
		// it the app is still the starter template.
		try {
			draftSync.draft = {
				...app,
				...(pendingDraftPath ? { draft_path: pendingDraftPath } : {})
			} as RawAppDraft
			// The autosave this write queues would otherwise land after the session has
			// read the draft, leaving it a baseline older than the row.
			await tick()
			await UserDraftDbSyncer.flush({ workspace, itemKind: 'raw_app', path })
			await UserDraft.forcePersist('raw_app', path, { workspace })
			// A failed save is recorded, not thrown, and the session would open on nothing.
			const saved = UserDraftDbSyncer.getState({ workspace, itemKind: 'raw_app', path })
			if (saved.state === 'failed') {
				throw new Error(saved.failureMessage ?? 'the app could not be saved')
			}
			await openEditorInSession(
				{ kind: 'raw_app', path },
				workspace,
				{ new_draft: 'true' },
				{ untilStarted: true }
			)
			return true
		} catch (e) {
			sendUserToast(`Could not open the AI session: ${e?.body ?? e?.message ?? e}`, true)
			return false
		}
	}

	async function onTemplatePickerStart(result: RawAppTemplatePickerResult, mode: RawAppBuildMode) {
		const picked = {
			files: { ...result.files },
			runnables: { ...result.runnables, ...starterRunnables() },
			data: result.data,
			summary: '',
			policy: result.policy
		}
		if (mode === 'ai' && (await handOffToSession(picked))) return
		files = picked.files
		runnables = picked.runnables
		data = picked.data
		summary = picked.summary
		policy = picked.policy
		// Remount RawAppEditor so the iframe picks up the new files.
		redraw++
	}
</script>

<DiffDrawer bind:this={diffDrawer} {restoreDeployed} />
<!-- Auto-save off: edits aren't persisted on leave, so warn before navigating
	away (and on tab close). Inert while auto-save is on. -->
<UnsavedConfirmationModal
	showAutosaveTips
	hasUnsavedChanges={() =>
		UserDraftDbSyncer.hasUnsavedDisabledChanges({
			workspace: $workspaceStore ?? '',
			itemKind: 'raw_app',
			path
		})}
	onDiscardChanges={() =>
		UserDraftDbSyncer.dropPending({
			workspace: $workspaceStore ?? '',
			itemKind: 'raw_app',
			path
		})}
/>
<DraftEditorModals
	workspace={$workspaceStore ?? ''}
	itemKind="raw_app"
	{path}
	{otherDraftsUsers}
	draftOnly={isNewApp}
	hasOwnDraft={loadedFromDraft}
	onLoadFromServer={() => loadApp()}
	getLocalDraft={() => draftSync.draft}
	bind:othersModalOpen
	{draftSavedAt}
	{deployedAt}
	{draftBaseVersion}
	{deployedHeadVersion}
	{deployedBy}
	onViewDiff={() => rawAppEditor?.openDiffDrawer()}
	onLoadLatestDeploy={async () => {
		// stopSync-bracketed; see /scripts/edit's restoreDeployed for the race.
		if (!$workspaceStore) return
		await runResetToDeployed({
			workspace: $workspaceStore,
			itemKind: 'raw_app',
			path,
			onResetToDeployed: reloadDeployed
		})
	}}
/>

<RawAppTemplatePicker bind:open={templatePicker} onStart={onTemplatePickerStart} />

{#if files}
	{#key `${seedLoad}:${loadedVersion}:${draftOwner}`}
		<AppRenderTrustGate
			workspace={$workspaceStore ?? ''}
			path={page.params.path ?? ''}
			version={loadedVersion}
			draftOf={draftOwner}
			{seedSource}
			inline="isolate"
		>
			{#snippet children(gate)}
				{#if files}
					{#key redraw}
						<div class="h-full">
							<RawAppEditor
								forceSandbox={gate.isolated}
								{sandboxOptional}
								waitToRun={gate.waitToRun}
								bind:this={rawAppEditor}
								ownsPageHeader
								compact={page.url.searchParams.get('view') === 'preview'}
								detailsHref={(path) => `/apps_raw/get/${path}?workspace=${$workspaceStore}`}
								onSavedNewAppPath={(savedPath) => {
									draftSync.remove()
									goto(`/apps_raw/edit/${savedPath}`)
									newPath = savedPath
								}}
								{onRestore}
								bind:files
								bind:runnables
								bind:data
								bind:summary
								bind:pendingDraftPath
								bind:pendingDraftSettings
								{newPath}
								{labels}
								{icon}
								path={page.params.path ?? ''}
								liveEditorDraftStoragePath={path}
								bind:policy
								bind:savedApp
								{diffDrawer}
								newApp={isNewApp}
								version={parentVersion ??
									(deployedHeadVersion != null ? Number(deployedHeadVersion) : undefined)}
								{draftBaseVersion}
								onTakeLatest={draftBaseVersion
									? async (shown?: string) => {
											// The version the drawer showed as head; see /scripts/edit.
											const head = Number(shown ?? deployedHeadVersion)
											if (!Number.isFinite(head)) return
											parentVersion = head
											if (deployedBaseline)
												deployedBaseline = { ...deployedBaseline, parent_version: head }
											draftBaseVersion = String(head)
											// See /scripts/edit: the head this page knows moves with the base.
											deployedHeadVersion = String(head)
											// Persisted explicitly, as the script and flow routes do: the reactive
											// bundle mirror is parked while auto-save is off, and a parked write is
											// dropped on pagehide, so the new base would not survive a reload.
											if (draftSync.draft) {
												draftSync.draft = { ...draftSync.draft, parent_version: head }
												if ($workspaceStore) {
													await UserDraft.forcePersist('raw_app', page.params.path ?? '', {
														workspace: $workspaceStore
													})
												}
											}
										}
									: undefined}
								onDeploy={({ version, head, headBy, headAt }) => {
									// The version this deploy wrote is what the next autosave forks from, so the
									// editor carries it; the prompt's own pair is what the loader knows, and this
									// deploy consumed the draft it described, so the route holds no base until it
									// loads again (the deploy guard covers that window).
									parentVersion = version
									// Keep the base the editor just pinned when this deploy is the head: the
									// prompt has no draft to describe either way, and the drawer needs it to
									// keep offering Take latest. A raced deploy leaves it unknown, since the
									// pair would then differ and open the prompt on a draft that is gone.
									draftBaseVersion =
										version != null && version === head ? String(version) : undefined
									draftSavedAt = undefined
									if (head != null) {
										// Named by whoever deployed the head, not by the page load's author.
										deployedHeadVersion = String(head)
										deployedBy = headBy
										deployedAt = headAt
									}
									// Another deploy landed on top of this one: there is no draft for the prompt
									// to talk about, so say what happened instead.
									if (version != null && head != null && version !== head) {
										sendUserToast(`Version ${head} was deployed on top of yours (${version})`)
									}
								}}
								onResetToDeployed={reloadDeployed}
								{loadedFromDraft}
								othersDraftsCount={otherDraftsUsers.length}
								onOpenOthersDrafts={() => (othersModalOpen = true)}
							/>
						</div>
					{/key}
				{/if}
			{/snippet}
		</AppRenderTrustGate>
	{/key}
{/if}
