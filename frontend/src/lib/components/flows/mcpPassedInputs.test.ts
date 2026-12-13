import { describe, expect, it } from 'vitest'
import {
	mcpInputExpr,
	mcpInputLabel,
	mcpInputName,
	preferredMcpResource,
	unwireMcpInput,
	wireMcpInputs
} from './mcpPassedInputs'

describe('mcpPassedInputs', () => {
	it('names an input that is a valid identifier and clashes with no agent field', () => {
		expect(mcpInputName('$res:u/alice/github-mcp', [])).toBe('github_mcp')
		expect(mcpInputName('u/a/9linear', [])).toBe('_9linear_mcp')
		expect(mcpInputName('u/a/github_mcp', ['github_mcp'])).toBe('github_mcp_2')
		expect(mcpInputName('u/a/memory_id', [])).toBe('memory_id_mcp')
		expect(mcpInputExpr('gh_mcp')).toBe('flow_input.gh_mcp')
		const modules = [
			{ value: { tools: [{ summary: 'GitHub', value: { tool_type: 'mcp', input: 'gh_mcp' } }] } }
		]
		expect(mcpInputLabel(modules, 'gh_mcp')).toBe('GitHub')
		expect(mcpInputLabel(modules, 'linear_mcp')).toBe('Linear')
		expect(mcpInputExpr('github-mcp')).toBe('flow_input["github-mcp"]')
	})

	it('wires a missing input to a required flow input, and leaves one the step sets', () => {
		const tools = [
			{ value: { tool_type: 'mcp', resource_path: 'u/a/gh', input: 'gh_mcp' } },
			{ value: { tool_type: 'mcp', resource_path: 'u/a/ln', input: 'ln_mcp' } }
		]
		const flow: { schema?: Record<string, any> } = {
			schema: { type: 'object', properties: { user_message: { type: 'string' } }, required: [] }
		}
		const transforms: Record<string, any> = { ln_mcp: { type: 'static', value: '$res:f/x/ln' } }
		expect(wireMcpInputs(flow, transforms, tools)).toBe(true)
		expect(transforms.gh_mcp).toEqual({ type: 'javascript', expr: 'flow_input.gh_mcp' })
		expect(transforms.ln_mcp.type).toBe('static')
		expect(flow.schema?.properties.gh_mcp.format).toBe('resource-mcp')
		expect(flow.schema?.properties.ln_mcp).toBeUndefined()
		expect(flow.schema?.required).toEqual(['gh_mcp'])
		expect(wireMcpInputs(flow, transforms, tools)).toBe(false)

		unwireMcpInput(flow, transforms, 'gh_mcp')
		expect(transforms.gh_mcp).toBeUndefined()
		expect(flow.schema?.properties.gh_mcp).toBeUndefined()
		expect(flow.schema?.required).toEqual([])

		wireMcpInputs(flow, transforms, tools)
		const shared = {
			...flow,
			value: {
				modules: [{ input_transforms: { x: { type: 'javascript', expr: 'flow_input?.gh_mcp' } } }]
			}
		}
		unwireMcpInput(shared, transforms, 'gh_mcp')
		expect(transforms.gh_mcp).toBeUndefined()
		expect(shared.schema?.properties.gh_mcp.format).toBe('resource-mcp')
	})

	it('suggests the reader only own server of the author provider', () => {
		const servers = [
			{ path: 'u/admin/gh', provider: 'github' },
			{ path: 'u/alice/notes', provider: 'notion' },
			{ path: 'u/alice/gh', provider: 'github' },
			{ path: 'u/alice/work', provider: 'github' },
			{ path: 'f/x/ln', provider: 'linear' },
			{ path: 'u/bob/ln', provider: 'linear' }
		]
		expect(preferredMcpResource(servers, 'alice', 'notion')).toBe('u/alice/notes')
		expect(preferredMcpResource(servers, 'alice', 'github')).toBeUndefined()
		expect(preferredMcpResource(servers, 'alice', 'linear')).toBeUndefined()
		expect(preferredMcpResource(servers, 'alice', undefined)).toBeUndefined()
	})
})
