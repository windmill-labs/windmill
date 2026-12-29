import { ScriptService } from '$lib/gen'
import { sentAllowed, type HubPicks } from '$lib/hubPicks'
import { createCache } from '$lib/utils'

type HubStep = {
	path: string
	app: string
	description?: string | null
	read_only?: boolean
}

let picked: HubStep | undefined

export function rememberHubStep({ path, app, description, read_only }: HubStep) {
	picked = { path, app, description, read_only }
}

// The full-script endpoint has source and schema, but descriptions live in the catalog.
const listSteps = createCache(
	async ({ app, allowed, limit }: { app: string; allowed?: string; limit: number }) => {
		const { asks } = await ScriptService.getTopHubScripts({ app, allowed, limit })
		return asks ?? []
	},
	{ invalidateMs: 60_000 }
)

export async function hubStepDescription(path: string, picks: HubPicks) {
	const [, version, app] = path.split('/')
	if (!app || !version || !picks.hub || !picks.allows(app, true)) return
	if (picked?.path === path && picks.allows(app, picked.read_only)) {
		return picked.description?.trim()
	}

	const allowed = await sentAllowed(picks.allowed)
	for (let limit = 100; ; limit *= 2) {
		const steps = await listSteps({ app, allowed, limit })
		const step = steps.find((s) => s.app === app && String(s.version_id) === version)
		if (step) return picks.allows(app, step.read_only) ? step.description?.trim() : undefined
		if (steps.length < limit) return
	}
}
