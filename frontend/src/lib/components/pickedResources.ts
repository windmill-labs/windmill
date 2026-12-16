// A dynamic select helper runs its author's code as the viewer, and may read the resource held
// by an input the schema types as a resource. The form fills inputs from links, schema
// defaults and stored args too, so a helper is sent only the resources the viewer picked
// themselves in this page.
const picked = new Set<string>()

export function notePickedResource(path: string | undefined | null) {
	if (path) picked.add(`$res:${path}`)
}

export function withPickedResourcesOnly(args: Record<string, any>): Record<string, any> {
	return Object.fromEntries(
		Object.entries(args).filter(
			([, v]) => !(typeof v === 'string' && v.startsWith('$res:') && !picked.has(v))
		)
	)
}
