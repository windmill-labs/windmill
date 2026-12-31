/**
 * Tools defined in shared modules, run on the server like every other session tool.
 */
import { NONE, RUN_PREVIEW, type SessionTool } from '../sessionCapabilities'
import { searchHubScriptsSchema, searchHubScriptsToolDef } from '../shared'
import { readDocsPageTool, searchDocsTool } from '../docs/core'
import { runOnServer } from './backendSessionTools'

export const searchHubScriptsServerTool: SessionTool<{}> = {
	requires: NONE,
	def: searchHubScriptsToolDef,
	planModeSafe: true,
	lookup: true,
	fn: async ({ args, workspace, toolId, toolCallbacks }) => {
		const { query, integration } = searchHubScriptsSchema.parse(args)
		const subject = query ? `"${query}"` : `the ${integration} integration`
		if (query || integration) {
			toolCallbacks.setToolStatus(toolId, { content: `Searching hub scripts for ${subject}...` })
		}
		const { text } = await runOnServer('search_hub_scripts', workspace, args)
		if (query || integration) {
			const found = JSON.parse(text).results.length
			toolCallbacks.setToolStatus(toolId, {
				content:
					found === 0
						? `No hub script found for ${subject}`
						: `Found ${found} hub script${found === 1 ? '' : 's'} for ${subject}`
			})
		}
		return text
	}
}

export const searchDocsServerTool: SessionTool<{}> = {
	...searchDocsTool,
	fn: async ({ args, workspace, toolId, toolCallbacks }) => {
		const query = typeof args?.query === 'string' ? args.query.trim() : ''
		toolCallbacks.setToolStatus(toolId, {
			content: query ? `Searching documentation for "${query}"...` : 'Searching documentation...'
		})
		const { text, effects } = await runOnServer('search_docs', workspace, args)
		if (text.startsWith('Failed to search documentation:')) {
			toolCallbacks.setToolStatus(toolId, {
				content: 'Error searching documentation',
				error: 'Error searching documentation'
			})
		} else if (query) {
			const count = Number(
				effects.flatMap((e) => (e.type === 'facts' ? [e.result_count] : []))[0] ?? 0
			)
			toolCallbacks.setToolStatus(toolId, {
				content: count > 0 ? `Found ${count} matching page(s)` : 'No matching pages found'
			})
		}
		return text
	}
}

export const readDocsPageServerTool: SessionTool<{}> = {
	...readDocsPageTool,
	fn: async ({ args, workspace, toolId, toolCallbacks }) => {
		const url = typeof args?.url === 'string' ? args.url : ''
		const section =
			typeof args?.section === 'string' && args.section.trim() ? args.section : undefined
		toolCallbacks.setToolStatus(toolId, {
			content: section ? `Reading docs section "${section}"...` : 'Reading documentation page...'
		})
		const { text } = await runOnServer('read_docs_page', workspace, args)
		if (text.startsWith('Failed to read documentation page:')) {
			toolCallbacks.setToolStatus(toolId, {
				content: 'Error reading documentation page',
				error: 'Error reading documentation page'
			})
		} else if (url.trim()) {
			toolCallbacks.setToolStatus(toolId, { content: 'Read documentation page' })
		}
		return text
	}
}

export function dbSchemaServerTool(description: string): SessionTool<{}> {
	return {
		// The server introspects by running a query job through /jobs/run/preview, which
		// jobs.rs refuses operators, so this reads like a lookup but gates like a run.
		requires: RUN_PREVIEW,
		def: {
			type: 'function',
			function: {
				name: 'get_db_schema',
				description,
				parameters: {
					type: 'object',
					properties: {
						resourcePath: { type: 'string', description: 'The path of the database resource' }
					},
					required: ['resourcePath']
				}
			}
		},
		// The one safe tool that starts a job: the job runs a fixed introspection query this
		// codebase authors, never the user's code, and writes nothing. Planning a change to a
		// database is not possible without its schema.
		planModeSafe: true,
		lookup: true,
		fn: async ({ args, workspace, toolId, toolCallbacks }) => {
			if (!args.resourcePath) {
				throw new Error('Database path not provided')
			}
			toolCallbacks.setToolStatus(toolId, {
				content: 'Getting database schema for ' + args.resourcePath + '...'
			})
			const { text } = await runOnServer('get_db_schema', workspace, args)
			toolCallbacks.setToolStatus(toolId, {
				content: 'Retrieved database schema for ' + args.resourcePath
			})
			return text
		}
	}
}
