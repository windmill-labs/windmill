import { FlowService, ScriptService } from '$lib/gen'
import { isObject } from '$lib/utils'

function inputNames(schema: unknown) {
	if (!isObject(schema) || !isObject(schema.properties)) return {}
	const inputs = Object.keys(schema.properties)
	const required = Array.isArray(schema.required)
		? inputs.filter((key) => schema.required.includes(key))
		: []
	return required.length ? { inputs: required, required: true } : { inputs, required: false }
}

export async function loadStepDetails(
	kind: 'hub' | 'script' | 'flow',
	path: string,
	workspace: string
): Promise<{ description?: string; inputs?: string[]; required?: boolean }> {
	if (kind === 'hub') {
		const { schema } = await ScriptService.getHubScriptByPath({ path })
		return inputNames(schema)
	}

	const { description, schema } =
		kind === 'flow'
			? await FlowService.getFlowByPath({ workspace, path })
			: await ScriptService.getScriptByPath({ workspace, path, getDraft: true })
	return { description: description?.trim() || undefined, ...inputNames(schema) }
}
