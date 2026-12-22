import { FlowService, ScriptService, type OpenFlow } from '$lib/gen'
import { loadHubFlowPreview } from '$lib/hub'
import { getHubFlowIdFromPath, isObject } from '$lib/utils'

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
): Promise<{ description?: string; inputs?: string[]; required?: boolean; flow?: OpenFlow }> {
	if (kind === 'hub') {
		const { schema } = await ScriptService.getHubScriptByPath({ path })
		return inputNames(schema)
	}

	if (kind === 'flow') {
		const hubFlowId = getHubFlowIdFromPath(path)
		const flow =
			hubFlowId === undefined
				? await FlowService.getFlowByPath({ workspace, path })
				: await loadHubFlowPreview(hubFlowId)
		if (!flow) return {}
		return { description: flow.description?.trim() || undefined, ...inputNames(flow.schema), flow }
	}

	const { description, schema } = await ScriptService.getScriptByPath({ workspace, path })
	return { description: description?.trim() || undefined, ...inputNames(schema) }
}
