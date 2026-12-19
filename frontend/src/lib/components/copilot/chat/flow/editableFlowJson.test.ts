import { describe, expect, it, vi } from 'vitest'
import { validateFlowModules } from './editableFlowJson'

vi.mock('../shared', () => ({
	SPECIAL_MODULE_IDS: {
		PREPROCESSOR: 'preprocessor',
		FAILURE: 'failure'
	}
}))

describe('AI agent tool names', () => {
	function makeAgentFlow(toolSummary: string, extraTools: unknown[] = []) {
		return {
			modules: [
				{
					id: 'support_agent',
					value: {
						type: 'aiagent',
						input_transforms: {
							provider: {
								type: 'static',
								value: { kind: 'openai', resource: '$res:f/ai/openai', model: 'gpt-4o' }
							},
							output_type: { type: 'static', value: 'text' },
							user_message: { type: 'static', value: 'hi' }
						},
						tools: [
							{
								id: 'search_docs',
								summary: toolSummary,
								value: {
									tool_type: 'flowmodule',
									type: 'rawscript',
									language: 'bun',
									content: 'export async function main() { return 1 }',
									input_transforms: {}
								}
							},
							...extraTools
						]
					}
				}
			]
		}
	}

	it('rejects a tool name the worker would refuse at run time', () => {
		expect(() => validateFlowModules(makeAgentFlow('Search documentation').modules)).toThrow(
			/Invalid AI agent tool name\(s\).*letters, numbers and underscores/s
		)
	})

	it('accepts an underscored tool name', () => {
		expect(() => validateFlowModules(makeAgentFlow('search_documentation').modules)).not.toThrow()
	})

	it('leaves mcp and websearch summaries alone - the worker never reads them as names', () => {
		const flow = makeAgentFlow('search_documentation', [
			{ id: 'mcp_tool', summary: '', value: { tool_type: 'mcp', resource_path: 'f/mcp/server' } },
			{ id: 'websearch_tool', summary: 'Web Search', value: { tool_type: 'websearch' } }
		])
		expect(() => validateFlowModules(flow.modules)).not.toThrow()
	})
})
