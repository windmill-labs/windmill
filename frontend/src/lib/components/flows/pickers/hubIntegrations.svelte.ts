import { fromStore } from 'svelte/store'
import { listHubIntegrationsShared } from '$lib/components/displayNameLoaders'
import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
import { byPopularity, localCountsByIntegration } from '$lib/components/pickerPopularity'
import type { HubScriptKind } from '$lib/gen'
import { useHubPicks } from '$lib/hubPicks'
import { usePromise } from '$lib/svelte5Utils.svelte'

export function useHubIntegrations(
	kinds: () => HubScriptKind[],
	refreshCount: () => number,
	enabled: () => boolean
) {
	const workspace = fromStore(useOperatingWorkspace())
	const access = fromStore(useHubPicks())
	const picks = $derived(access.current)
	const catalog = usePromise(
		async () => {
			const ws = workspace.current
			const filters = kinds()
			// The Hub accepts one kind or all kinds. In restricted pickers, omit
			// integrations that offer only steps the user cannot insert.
			const requests = filters.length === 4 ? [undefined] : filters
			const [integrations, local] = await Promise.all([
				Promise.all(requests.map((kind) => listHubIntegrationsShared(kind, refreshCount()))),
				ws ? localCountsByIntegration(ws) : {}
			])
			return { integrations: integrations.flat(), local }
		},
		{ loadInit: false }
	)
	$effect(() => {
		if (!enabled() || !picks.hub) {
			catalog.clear()
			return
		}
		;[kinds(), refreshCount(), workspace.current]
		catalog.refresh()
	})
	const names = $derived.by(() => {
		if (!catalog.value) return []
		const { integrations, local } = catalog.value
		// Pick counts are per integration even when it occurs in multiple lists.
		const counts = Object.fromEntries(integrations.map((app) => [app.name, app.picks ?? 0]))
		return Object.keys(counts)
			.filter((app) => picks.allows(app, true))
			.sort(byPopularity(counts, local))
	})
	const defaultNames = $derived(names.filter((name) => name.toLowerCase() !== 'windmill'))
	return {
		get names() {
			return names
		},
		get defaultNames() {
			return defaultNames
		},
		get status() {
			return catalog.status
		},
		get picks() {
			return picks
		}
	}
}
