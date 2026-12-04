<script lang="ts">
	/**
	 * The flow chat's model button: the same ChatModelSettings the session chat renders,
	 * over whatever the flow exposes.
	 *
	 * The agent takes one `provider` object, but an author can expose it field by field —
	 * fixing the resource in the step and letting the chat pick only the model, say. A field
	 * the flow fixes stays on screen greyed out, so a chat never offers a knob whose value it
	 * could not write back; a flow that fixes every field opens no menu at all.
	 */
	import ChatModelSettings from '$lib/components/copilot/ChatModelSettings.svelte'
	import {
		carriedReasoning,
		type ChatModelSettingsConfig
	} from '$lib/components/copilot/chatModelSettings'
	import AppConnect from '$lib/components/AppConnectDrawer.svelte'
	import {
		AI_PROVIDERS,
		aiProviderDetails,
		fetchAvailableModels
	} from '$lib/components/copilot/lib'
	import {
		explicitOffToken,
		getReasoningCapability
	} from '$lib/components/copilot/reasoningRegistry'
	import { ResourceService, type AIProvider } from '$lib/gen'
	import type { Item } from '$lib/utils'
	import { Plus } from 'lucide-svelte'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { getWorkspaceCopilotInfo } from '$lib/aiStore'
	import {
		WORKSPACE_MODELS_RESOURCE,
		isWorkspaceModels,
		workspaceModels
	} from '$lib/components/copilot/workspaceModels'
	import { SourceBrowsing } from '$lib/components/copilot/sourceBrowsing.svelte'
	import { resource } from 'runed'
	import {
		composerDrivenFields,
		wiredFieldValue,
		type AgentModelWiring,
		type ProviderField
	} from './agentChatInputs'

	interface Props {
		wiring: AgentModelWiring
		/** Every flow input value the composer holds for this conversation. */
		values: Record<string, any>
		setValue: (name: string, value: any) => void
		workspace?: string
	}

	let { wiring, values, setValue, workspace }: Props = $props()

	function fieldValue(field: ProviderField): any {
		return wiredFieldValue(wiring, values, field)
	}

	const driven = $derived(composerDrivenFields(wiring))

	function editable(field: ProviderField): boolean {
		return driven.has(field)
	}

	/** Written together, because choosing a resource also invalidates the model. */
	function setFields(patch: Partial<Record<ProviderField, any>>) {
		if (wiring.whole) {
			setValue(wiring.whole, { ...(values[wiring.whole] ?? {}), ...patch })
			return
		}
		for (const [field, value] of Object.entries(patch)) {
			const name = wiring.fields[field as ProviderField]
			if (name) setValue(name, value)
		}
	}

	const resourceEditable = $derived(editable('resource'))
	const modelEditable = $derived(editable('model'))
	const effortEditable = $derived(editable('reasoning_effort'))
	// Wired, but left to the Configure-inputs modal: the button has no model to place it on.
	const effortInModal = $derived(wiring.fields.reasoning_effort !== undefined && !effortEditable)
	// Nothing to write: the flow fixes the lot, so the button names it and opens nothing.
	const readOnly = $derived(!resourceEditable && !modelEditable && !effortEditable)

	const AI_RESOURCE_TYPES = Object.keys(AI_PROVIDERS)
	const FIXED_REASON = 'Set in the flow'
	const NOT_ENABLED = 'is not enabled in the AI settings'

	const onWorkspace = $derived(isWorkspaceModels(fieldValue('resource')))
	// `$res:` is the stored form; the picker works in bare paths.
	const resourcePath = $derived(
		typeof fieldValue('resource') === 'string' && !onWorkspace
			? fieldValue('resource').replace(/^\$res:/, '') || undefined
			: undefined
	)

	const browsing = new SourceBrowsing(() => onWorkspace)

	const info = $derived(workspace ? getWorkspaceCopilotInfo(workspace) : undefined)
	// The workspace turned workspace models off for flows and agents: only AI resources are offered.
	const workspaceOff = $derived(info?.workspaceModelsDisabled === true)
	const viewWorkspace = $derived(!workspaceOff && browsing.showsWorkspace)
	// The workspace's models an agent can use, within the provider the flow fixes if it fixes one.
	const usableWorkspaceModels = $derived.by(() => {
		const fixedKind = editable('kind') ? undefined : fieldValue('kind')
		return workspaceModels(info).filter(
			(m) => !m.unavailable && (!fixedKind || m.provider === fixedKind)
		)
	})
	const model = $derived(fieldValue('model'))
	const effort = $derived(fieldValue('reasoning_effort'))

	let appConnect: AppConnect | undefined = $state(undefined)
	// Bumped after the connect drawer creates one, to re-list.
	let resourcesVersion = $state(0)
	// Set when a resource is created here: it can only be selected once the re-listing
	// that follows tells us which provider it speaks.
	let pendingResourcePath = $state<string | undefined>(undefined)

	// A flow that fixes `kind` but exposes `resource` accepts resources of that kind only:
	// `setFields` drops a `kind` it cannot write, so any other provider's resource would be
	// listed, selected, and then run against the kind the flow still fixes.
	const allowedResourceTypes = $derived.by(() => {
		const fixedKind = editable('kind') ? undefined : (fieldValue('kind') as string | undefined)
		return fixedKind && AI_RESOURCE_TYPES.includes(fixedKind) ? [fixedKind] : AI_RESOURCE_TYPES
	})

	const resources = resource(
		() =>
			resourceEditable ? { workspace, version: resourcesVersion, allowedResourceTypes } : undefined,
		async (args) => {
			const ws = args?.workspace
			if (!ws) return []
			const rows = await ResourceService.listResource({
				workspace: ws,
				resourceType: (args?.allowedResourceTypes ?? AI_RESOURCE_TYPES).join(',')
			})
			return rows.map((r) => ({
				path: r.path,
				// The row's own type is the provider; an unrecognised one is a custom endpoint.
				provider: (AI_RESOURCE_TYPES.includes(r.resource_type ?? '')
					? r.resource_type
					: 'customai') as AIProvider
			}))
		}
	)

	const provider = $derived(
		(onWorkspace ? (fieldValue('kind') as AIProvider | undefined) : undefined) ??
			resources.current?.find((r) => r.path === resourcePath)?.provider ??
			(fieldValue('kind') as AIProvider | undefined)
	)
	// The resource the AI resource side lists models for: the one browsed, else the chosen one.
	const listedPath = $derived(browsing.resource?.path ?? resourcePath)
	const listedProvider = $derived(browsing.resource?.provider ?? provider)

	// Models the resource actually serves, asked of the provider. Its own catalogue is the
	// fallback, so a listing that fails or is unsupported still offers real ids rather than
	// an empty menu.
	const models = resource(
		() => ({ workspace, resourcePath: listedPath, provider: listedProvider, modelEditable }),
		async ({ workspace, resourcePath, provider, modelEditable }, _prev, { onCleanup }) => {
			if (!modelEditable || !provider) return []
			const fallback = AI_PROVIDERS[provider]?.defaultModels ?? []
			if (!workspace || !resourcePath) return fallback
			const controller = new AbortController()
			onCleanup(() => controller.abort())
			try {
				const listed = await fetchAvailableModels(
					resourcePath,
					workspace,
					provider,
					controller.signal
				)
				return listed.length > 0 ? listed : fallback
			} catch {
				return fallback
			}
		}
	)

	$effect(() => {
		if (!pendingResourcePath) return
		const created = resources.current?.find((r) => r.path === pendingResourcePath)
		if (created) {
			pendingResourcePath = undefined
			selectResource(created.path, created.provider)
		}
	})

	/**
	 * The effort to write alongside a new model: `''` — the agent's "no effort" — wherever
	 * that model has no such level, so the composer never leaves behind a level the provider
	 * would reject. Writes nothing where the registry cannot speak for the model, since
	 * clearing a value on a guess would destroy the author's own default.
	 */
	function effortPatch(
		nextModel: string | undefined,
		nextProvider: AIProvider | undefined = provider
	): Partial<Record<ProviderField, any>> {
		if (!nextProvider || !nextModel) return {}
		const capability = getReasoningCapability(nextProvider, nextModel)
		if (!capability.known) return {}
		const carried = carriedReasoning(
			typeof effort === 'string' ? effort : undefined,
			explicitOffToken(nextProvider, nextModel) ?? '',
			capability
		)
		return { reasoning_effort: carried ?? '' }
	}

	function selectResource(path: string, picked: AIProvider) {
		// With a model to pick, a resource only lists its models; picking one writes both.
		if (modelEditable) {
			browsing.browseResource(path, picked)
			return
		}
		setFields({
			kind: picked,
			resource: `$res:${path}`,
			// The models of one provider mean nothing to another, and the new list only
			// arrives async, so there is nothing to carry the current one against — nor the
			// effort, which only means something against a model. Cleared only where the
			// registry can speak for the new provider, for the same reason as `effortPatch`.
			// `''`, not `undefined`: storage drops an undefined key, and the schema's default
			// model would then come back under the new provider on reload.
			model: '',
			...(getReasoningCapability(picked, '').known ? { reasoning_effort: '' } : {})
		})
	}

	function selectWorkspaceModel(picked: AIProvider, nextModel: string) {
		setFields({
			kind: picked,
			resource: WORKSPACE_MODELS_RESOURCE,
			model: nextModel,
			...effortPatch(nextModel, picked)
		})
		browsing.stop()
	}

	function selectResourceModel(nextModel: string) {
		setFields({
			...(listedPath ? { kind: listedProvider, resource: `$res:${listedPath}` } : {}),
			model: nextModel,
			...effortPatch(nextModel, listedProvider)
		})
		browsing.stop()
	}

	// The switch shows only where the workspace has something to offer; a person chatting
	// cannot set up the AI settings. Where the flow fixes the source it stays, greyed out.
	const showSource = $derived(!workspaceOff && (usableWorkspaceModels.length > 0 || onWorkspace))

	// A model the flow fixes runs on the workspace only if its AI settings enable it: the
	// proxy refuses any other, so the switch must not lead there.
	const fixedModel = $derived(
		!modelEditable && typeof model === 'string' && model ? model : undefined
	)
	// The list is already narrowed to a kind the flow fixes; where the chat may change the kind,
	// another provider serving the same model id works too, the current one preferred.
	const servedFixedModel = $derived.by(() => {
		const serving = usableWorkspaceModels.filter((m) => m.model === fixedModel)
		return serving.find((m) => m.provider === fieldValue('kind')) ?? serving[0]
	})
	const fixedModelRefused = $derived(
		!!fixedModel && info !== undefined && servedFixedModel === undefined
	)

	const workspaceSections = $derived.by(() => {
		// A model the flow fixes is the one row to pick: picking it moves the chat to the workspace.
		const offered = modelEditable
			? usableWorkspaceModels
			: servedFixedModel
				? [servedFixedModel]
				: []
		const groups = new Map<AIProvider, typeof usableWorkspaceModels>()
		for (const m of offered) groups.get(m.provider)?.push(m) ?? groups.set(m.provider, [m])
		return [...groups].map(([kind, list]) => ({
			label: aiProviderDetails(kind).label,
			options: list.map((m) => ({
				key: `${m.provider}:${m.model}`,
				label: m.model,
				icon: appIconComponent(m.provider),
				selected: onWorkspace && m.model === model && m.provider === provider,
				onSelect: () => selectWorkspaceModel(m.provider, m.model)
			}))
		}))
	})

	// Resources are per user: the workspace may well hold some this person cannot use. Repeated
	// as the tooltip, the only way a cut-off disabled row shows its full text.
	const noResourceLabel = $derived(
		allowedResourceTypes.length === 1
			? `No ${aiProviderDetails(allowedResourceTypes[0] as AIProvider).label} resource you can use`
			: 'No AI resource you can use'
	)

	function resourceItem(close: () => void): Item {
		const rows: Item[] = resources.loading
			? [{ displayName: 'Loading resources...', disabled: true }]
			: (resources.current ?? []).length === 0
				? [{ displayName: noResourceLabel, tooltip: noResourceLabel, disabled: true }]
				: (resources.current ?? []).map((r) => ({
						displayName: r.path,
						icon: appIconComponent(r.provider),
						iconProps: { width: '14px', height: '14px' },
						selected: r.path === listedPath,
						action: () => selectResource(r.path, r.provider)
					}))
		return {
			displayName: listedPath ?? 'Select a resource',
			icon: listedPath ? appIconComponent(listedProvider) : undefined,
			iconProps: { width: '14px', height: '14px' },
			submenuItems: [
				...rows,
				{
					// The same reach the form's ResourcePicker gives: create one without
					// leaving for workspace settings first.
					displayName: 'Add a resource',
					icon: Plus,
					separatorTop: true,
					action: () => {
						close()
						appConnect?.open()
					}
				}
			]
		}
	}

	const config = $derived<ChatModelSettingsConfig>({
		label: typeof model === 'string' && model ? model : 'Select a model',
		title: 'Model & reasoning settings',
		onClose: () => browsing.stop(),
		readOnly,
		readOnlyReason: FIXED_REASON,
		source: showSource
			? {
					onWorkspace: viewWorkspace,
					onSelect: (toWorkspace) => browsing.show(toWorkspace),
					fixedReason: resourceEditable ? undefined : FIXED_REASON,
					workspaceDisabledReason:
						!onWorkspace && fixedModelRefused ? `${fixedModel} ${NOT_ENABLED}` : undefined
				}
			: undefined,
		warning: !onWorkspace
			? undefined
			: workspaceOff
				? `Workspace models are turned off for flows and agents in the AI settings. Messages will fail${resourceEditable ? ': pick an AI resource' : ''}.`
				: fixedModelRefused
					? `${fixedModel} ${NOT_ENABLED}. Messages will fail${resourceEditable ? ': switch to an AI resource' : ''}.`
					: undefined,
		topItems: viewWorkspace
			? undefined
			: resourceEditable
				? (close) => [resourceItem(close)]
				: resourcePath
					? () => [
							{
								displayName: resourcePath,
								icon: appIconComponent(provider),
								iconProps: { width: '14px', height: '14px' },
								disabled: true,
								tooltip: FIXED_REASON
							}
						]
					: undefined,
		sections: viewWorkspace
			? workspaceSections
			: // A model picked here would still run on the workspace models the flow fixes.
				!modelEditable || (workspaceOff && onWorkspace && !resourceEditable)
				? undefined
				: [
						{
							label: 'Model',
							// Nothing to list until a resource is picked: the catalogue would offer models no
							// key stands behind.
							options: (resourceEditable && !listedPath ? [] : (models.current ?? [])).map((m) => ({
								key: m,
								label: m,
								selected: !onWorkspace && listedPath === resourcePath && m === model,
								onSelect: () => selectResourceModel(m)
							})),
							loading: models.loading,
							emptyMessage:
								listedProvider && listedPath ? 'No model listed' : 'Pick a resource first',
							// The step's own provider picker takes any model id, and the modal does not
							// ask for this input: without a typed entry, an endpoint that lists nothing
							// leaves the run with no model.
							custom:
								listedProvider && (listedPath || !resourceEditable)
									? {
											placeholder: 'Custom model id',
											onCommit: selectResourceModel
										}
									: undefined
						}
					],
		// Present whatever we can say about it, since the run uses an effort either way: a ladder,
		// a typed token, why there is none, or what the flow fixed. Absent only when the modal
		// is the effort's editor.
		reasoning: effortInModal
			? undefined
			: {
					provider,
					model: typeof model === 'string' && model ? model : undefined,
					value: typeof effort === 'string' ? effort : undefined,
					// An agent writes the provider-native token straight into its step, so there is no
					// sentinel to translate later. Where a model disables by omission instead, the empty
					// string is that off: the run reads an empty `reasoning_effort` as absent
					// (types.rs `get_reasoning_effort`).
					offToken:
						provider && typeof model === 'string' && model
							? (explicitOffToken(provider, model) ?? '')
							: '',
					// An agent step omits `reasoning_effort` when it is unset, so the provider picks —
					// naming a level would claim something the run does not do.
					sendsDefaultWhenUnset: false,
					writable: effortEditable,
					typedWhenUnknown: true,
					onSelect: (token) => setFields({ reasoning_effort: token })
				}
	})
</script>

{#if resourceEditable}
	<AppConnect
		bind:this={appConnect}
		{workspace}
		on:refresh={(e) => {
			resourcesVersion++
			if (e.detail) {
				pendingResourcePath = e.detail
			}
		}}
	/>
{/if}

<ChatModelSettings {config} />
