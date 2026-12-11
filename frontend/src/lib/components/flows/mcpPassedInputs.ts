import type { InputTransform } from '$lib/gen'
import { AGENT_FIELD_BY_KEY } from './agentFormFields'

/**
 * An MCP tool can take its server from a step input rather than from a fixed resource, so each
 * person running the agent acts with their own credentials. The worker reads the resource from the
 * step's args, and a saved agent's runs map each such input to the run input of the same name
 * (`agent_step_flow`), so the name is the whole contract between the tool, the step and the form.
 */

type ToolLike = { value?: any } | undefined

/** The inputs the MCP tools of `tools` take their server from. */
export function mcpPassedInputs(tools: readonly ToolLike[] | undefined): string[] {
	const names = (tools ?? [])
		.filter((t) => t?.value?.tool_type === 'mcp' && typeof t.value.input === 'string')
		.map((t) => t!.value.input as string)
	return [...new Set(names)]
}

/** The input name a tool on `resourcePath` takes its server from, unused by `taken`. */
export function mcpInputName(resourcePath: string, taken: Iterable<string>): string {
	const used = new Set(taken)
	const last =
		resourcePath
			.replace(/^\$res:/, '')
			.split('/')
			.pop() ?? ''
	let base = last.replace(/[^A-Za-z0-9_]/g, '_').replace(/^(\d)/, '_$1') || 'mcp'
	if (!base.endsWith('mcp')) base = `${base}_mcp`
	let name = base
	for (let i = 2; used.has(name) || name in AGENT_FIELD_BY_KEY; i++) name = `${base}_${i}`
	return name
}

/** The step input expression reading `input` from the flow inputs. An API-authored name need
 *  not be an identifier, as `agent_step_flow` also allows. */
export function mcpInputExpr(input: string): string {
	return /^[A-Za-z_$][\w$]*$/.test(input)
		? `flow_input.${input}`
		: `flow_input[${JSON.stringify(input)}]`
}

/** The schema of an input a person passes their own MCP server in. */
export function mcpInputSchema(): Record<string, any> {
	return {
		type: 'object',
		format: 'resource-mcp',
		description: 'Your own MCP server, so the agent acts with your credentials'
	}
}

/** The properties of `schema` a person passes their own MCP server in. */
export function mcpSchemaInputs(schema: Record<string, any> | undefined): string[] {
	return Object.entries(schema?.properties ?? {})
		.filter(([, p]) => (p as any)?.format === 'resource-mcp')
		.map(([name]) => name)
}

/** What to call the server of `input`: the summary of the MCP tool reading it, else the input's
 *  name without its `_mcp` suffix. A linked agent's tools are not in `modules`, hence the name. */
export function mcpInputLabel(
	modules: readonly { value?: any }[] | undefined,
	input: string
): string {
	for (const m of modules ?? []) {
		const tool = (m.value?.tools ?? []).find(
			(t: any) => t?.value?.tool_type === 'mcp' && t.value.input === input && t.summary
		)
		if (tool) return tool.summary
	}
	const name = input.replace(/_mcp$/, '').replace(/_/g, ' ')
	return name.charAt(0).toUpperCase() + name.slice(1)
}

/** Who serves the server the author picked for `input` (`McpToolValue.provider`), when recorded. */
export function mcpInputProvider(
	modules: readonly { value?: any }[] | undefined,
	input: string
): string | undefined {
	for (const m of modules ?? []) {
		const tool = (m.value?.tools ?? []).find(
			(t: any) => t?.value?.tool_type === 'mcp' && t.value.input === input && t.value.provider
		)
		if (tool) return tool.value.provider
	}
	return undefined
}

/**
 * The MCP server to suggest for `username` in `input`: one of their own from the same provider as
 * the author's server, the one named like the input first. Without a recorded provider, only their
 * own server named like the input, which is named after the author's. Anyone else's server could
 * carry another person's credentials, so the reader picks it themselves.
 */
export function preferredMcpResource(
	servers: readonly { path: string; provider?: string | null }[],
	username: string | undefined,
	input: string,
	provider?: string
): string | undefined {
	if (!username) return undefined
	const own = servers.filter(
		(s) => s.path.startsWith(`u/${username}/`) && (!provider || s.provider === provider)
	)
	const names = [input, input.replace(/_mcp$/, '')]
	const named = own.find((s) => names.some((n) => s.path === `u/${username}/${n}`))
	return (named ?? (provider ? own[0] : undefined))?.path
}

/** `schema` with a required MCP resource property for each of `inputs` it lacks. */
export function withMcpInputs<S extends Record<string, any>>(schema: S, inputs: string[]): S {
	const missing = inputs.filter((i) => !(i in (schema.properties ?? {})))
	if (missing.length === 0) return schema
	return {
		...schema,
		properties: {
			...(schema.properties ?? {}),
			...Object.fromEntries(missing.map((i) => [i, mcpInputSchema()]))
		},
		required: [...(schema.required ?? []), ...missing],
		...(schema.order ? { order: [...schema.order, ...missing] } : {})
	}
}

/**
 * Wires each MCP input of `tools` that a flow step does not set yet to the flow input of the same
 * name, adding that input to the flow, so it reaches the run form and the chat. One the step
 * already sets is the author's choice and is left alone. Returns whether anything changed.
 */
export function wireMcpInputs(
	flow: { schema?: Record<string, any> },
	inputTransforms: Record<string, InputTransform>,
	tools: readonly ToolLike[] | undefined
): boolean {
	const missing = mcpPassedInputs(tools).filter((i) => {
		const t = inputTransforms[i]
		return !t || (t.type === 'static' && (t.value == undefined || t.value === ''))
	})
	if (missing.length === 0) return false
	for (const input of missing) {
		inputTransforms[input] = { type: 'javascript', expr: mcpInputExpr(input) }
	}
	flow.schema = withMcpInputs(flow.schema ?? { type: 'object', properties: {} }, missing)
	return true
}

/** Undoes `wireMcpInputs` for one input, leaving alone a step input or flow input someone has
 *  since pointed elsewhere or uses in another step. */
export function unwireMcpInput(
	flow: { schema?: Record<string, any>; value?: { modules?: unknown } },
	inputTransforms: Record<string, InputTransform>,
	input: string
): void {
	const expr = mcpInputExpr(input)
	const t = inputTransforms[input]
	if (t?.type !== 'javascript' || t.expr !== expr) return
	delete inputTransforms[input]
	// Any access to the input (`.x`, `?.x`, `["x"]`, `?.['x']`) keeps it.
	const used = new RegExp(`flow_input[\\s?.\\[\\\\"'\`]*${input}\\b`)
	if (used.test(JSON.stringify(flow.value?.modules ?? []))) return
	const schema = flow.schema
	if (schema?.properties?.[input]?.format !== 'resource-mcp') return
	delete schema.properties[input]
	if (Array.isArray(schema.required)) {
		schema.required = schema.required.filter((r: string) => r !== input)
	}
}
