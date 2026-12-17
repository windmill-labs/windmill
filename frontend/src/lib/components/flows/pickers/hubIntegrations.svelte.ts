import { fromStore } from 'svelte/store'
import { listHubIntegrationsShared } from '$lib/components/displayNameLoaders'
import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
import { byPopularity, localCountsByIntegration } from '$lib/components/pickerPopularity'
import type { HubScriptKind } from '$lib/gen'
import { useHubPicks } from '$lib/hubPicks'
import { usePromise } from '$lib/svelte5Utils.svelte'

export function useHubIntegrations(
	kind: () => HubScriptKind,
	refreshCount: () => number,
	enabled: () => boolean,
	includeTriggers: () => boolean
) {
	const workspace = fromStore(useOperatingWorkspace())
	const access = fromStore(useHubPicks())
	const picks = $derived(access.current)
	const catalog = usePromise(
		async () => {
			const ws = workspace.current
			const [integrations, local] = await Promise.all([
				listHubIntegrationsShared(kind(), refreshCount()),
				ws ? localCountsByIntegration(ws) : {}
			])
			return { integrations, local }
		},
		{ loadInit: false }
	)
	const triggers = usePromise(() => listHubIntegrationsShared('trigger', refreshCount()), {
		loadInit: false
	})
	$effect(() => {
		refreshCount()
		if (enabled() && picks.hub && includeTriggers()) triggers.refresh()
		else triggers.clear()
	})
	$effect(() => {
		if (!enabled() || !picks.hub) {
			catalog.clear()
			return
		}
		;[kind(), refreshCount(), workspace.current]
		catalog.refresh()
	})
	const triggerApps = $derived(new Set(triggers.value?.map((app) => app.name)))
	const names = $derived.by(() => {
		if (!catalog.value) return []
		const { integrations, local } = catalog.value
		// Some integrations only provide triggers. Picks are totals per app in both lists.
		const counts = Object.fromEntries(
			[...integrations, ...(includeTriggers() ? (triggers.value ?? []) : [])].map((app) => [
				app.name,
				app.picks ?? 0
			])
		)
		return Object.keys(counts)
			.filter((app) => picks.allows(app, true))
			.sort(byPopularity(counts, local))
	})
	const defaultNames = $derived(names.filter((name) => name.toLowerCase() !== 'windmill'))
	const defaultTriggerNames = $derived(defaultNames.filter((name) => triggerApps.has(name)))
	return {
		hasTriggers(app: string) {
			return includeTriggers() && (triggers.status === 'error' || triggerApps.has(app))
		},
		get triggersLoading() {
			return includeTriggers() && (triggers.status === 'idle' || triggers.status === 'loading')
		},
		get names() {
			return names
		},
		get defaultNames() {
			return defaultNames
		},
		get defaultTriggerNames() {
			return defaultTriggerNames
		},
		get status() {
			return catalog.status
		},
		get picks() {
			return picks
		}
	}
}
