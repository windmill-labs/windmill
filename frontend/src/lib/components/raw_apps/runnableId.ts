import { forbiddenIds } from '$lib/components/flows/idUtils'
import { isHubFlowPath } from '$lib/utils'

export function runnableIdFromPath(
	path: string,
	runnables: Record<string, unknown> = {},
	summary?: string
): string {
	let segment = path.split('/').filter(Boolean).pop() ?? ''
	if (isHubFlowPath(path) && summary && summary !== path) {
		const words = summary.toLowerCase().match(/[a-z0-9]+/g)
		if (words) segment = words.slice(0, 3).join('_')
	}
	const cleaned = segment.replace(/[^A-Za-z0-9_]/g, '_')
	const identifier = /^[A-Za-z_]/.test(cleaned) ? cleaned : `run_${cleaned}`
	const base = cleaned === '' || forbiddenIds.includes(identifier) ? 'a' : identifier
	let id = base
	for (let suffix = 2; id in runnables; suffix++) {
		id = `${base}_${suffix}`
	}
	return id
}
