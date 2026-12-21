import { forbiddenIds } from '$lib/components/flows/idUtils'

export function runnableIdFromPath(path: string, runnables: Record<string, unknown> = {}): string {
	const segment = path.split('/').filter(Boolean).pop() ?? ''
	const cleaned = segment.replace(/[^A-Za-z0-9_]/g, '_')
	const identifier = /^[A-Za-z_]/.test(cleaned) ? cleaned : `run_${cleaned}`
	const base = cleaned === '' || forbiddenIds.includes(identifier) ? 'a' : identifier
	let id = base
	for (let suffix = 2; id in runnables; suffix++) {
		id = `${base}_${suffix}`
	}
	return id
}
