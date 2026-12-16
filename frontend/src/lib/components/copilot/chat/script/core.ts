import { ResourceService } from '$lib/gen'
import type { ResourceType, ScriptLang } from '$lib/gen/types.gen'
import { capitalize, toCamel } from '$lib/utils'
import { compile, phpCompile, pythonCompile } from '../../utils'
import type { ChatCompletionFunctionTool } from 'openai/resources/index.mjs'
import { type DBSchema, dbSchemas } from '$lib/stores'
import { NONE, RUN_PREVIEW, type SessionTool } from '../sessionCapabilities'
import { HUB_SYNC_INSTRUCTIONS } from '../shared'
import { setupTypeAcquisition, type DepsToGet } from '$lib/ata'
import { getEffectiveModelContextWindow } from '../../modelConfig'
import { copilotInfo, getCurrentModel, type SessionAi } from '$lib/aiStore'
import { get } from 'svelte/store'
import { getDbSchemas } from '$lib/components/apps/components/display/dbtable/metadata'
import { getScriptPrompt, getWorkflowAsCodePrompt } from '$system_prompts'

// The registry's best match is kept, and the runner-up only when it scores this share of it:
// the scores have no fixed scale (a descriptive query's right answer can score a few hundred, a
// package's own name thousands), so a match is judged against the best one.
const NPM_RUNNER_UP_SHARE = 0.6
// percentage of the context window for documentation of npm packages
const DOCS_CONTEXT_PERCENTAGE = 1
// percentage of the context window for types of npm packages
const TYPES_CONTEXT_PERCENTAGE = 1

export function formatResourceTypes(
	allResourceTypes: Pick<ResourceType, 'name' | 'schema'>[],
	lang: 'python3' | 'php' | 'bun' | 'deno' | 'nativets' | 'bunnative'
) {
	if (lang === 'python3') {
		const result = allResourceTypes.map((resourceType) => {
			return `class ${resourceType.name}(TypedDict):\n${pythonCompile(resourceType.schema as any)}`
		})
		return '\n**Make sure to rename conflicting imported modules**\n' + result.join('\n\n')
	} else if (lang === 'php') {
		const result = allResourceTypes.map((resourceType) => {
			return `class ${toCamel(capitalize(resourceType.name))} {\n${phpCompile(
				resourceType.schema as any
			)}\n}`
		})
		return '\n' + result.join('\n\n')
	} else {
		let resultStr = 'namespace RT {\n'
		const result = allResourceTypes.map((resourceType) => {
			return `  type ${toCamel(capitalize(resourceType.name))} = ${compile(
				resourceType.schema as any
			).replaceAll('\n', '\n  ')}`
		})
		return resultStr + result.join('\n\n') + '\n}'
	}
}

// The hub publishes hundreds of resource types and an instance seeds only a few of its own,
// so fewer than this means the instance never synced with the hub.
const UNSYNCED_RESOURCE_TYPE_COUNT = 20

/**
 * The note on an unsynced instance cannot wait for an empty result: the similarity search
 * still returns the nearest of the few types there are (the instance's own `ai_skill` scores
 * about 0.8 for "confluence").
 */
export async function searchResourceTypes(
	query: string,
	workspace: string,
	limit: number
): Promise<{ resourceTypes: Pick<ResourceType, 'name' | 'schema'>[]; note?: string }> {
	const [resourceTypes, names] = await Promise.all([
		ResourceService.queryResourceTypes({ workspace, text: query, limit }),
		ResourceService.listResourceTypeNames({ workspace }).catch(() => [])
	])
	const count = new Set(names).size
	return {
		resourceTypes,
		note:
			count > 0 && count < UNSYNCED_RESOURCE_TYPE_COUNT
				? `Only ${count} resource types exist on this instance, so it has most likely never synced with the Windmill Hub, which has types for most services. ${HUB_SYNC_INSTRUCTIONS}`
				: undefined
	}
}

export type ResourceTypeSync = 'unsynced' | 'now_synced'

const NOT_SYNCED_HEADING = '## RESOURCE TYPES NOT SYNCED'
const SYNCED_HEADING = '## RESOURCE TYPES SYNCED'

// An instance does not go back to unsynced, so one seen synced is never asked again.
const syncedWorkspaces = new Set<string>()

/**
 * Whether the next user message has to say the instance lacks the hub's types, or that an
 * earlier such note no longer holds. It rides in the user message, not the system prompt,
 * so a sync during a conversation leaves the cached prefix untouched; `history` is what
 * tells a sync that happened mid-conversation from an instance that was always synced.
 */
export async function resolveResourceTypeSync(
	workspace: string,
	history: readonly { role: string; content?: unknown }[]
): Promise<ResourceTypeSync | undefined> {
	if (!syncedWorkspaces.has(workspace)) {
		const count = await ResourceService.listResourceTypeNames({ workspace })
			.then((names) => new Set(names).size)
			.catch(() => 0)
		if (count === 0) {
			return undefined
		}
		if (count < UNSYNCED_RESOURCE_TYPE_COUNT) {
			return 'unsynced'
		}
		syncedWorkspaces.add(workspace)
	}
	const lastNote = history
		.filter((m) => m.role === 'user')
		.map((m) => (typeof m.content === 'string' ? m.content : JSON.stringify(m.content ?? '')))
		.findLast((text) => text.includes(NOT_SYNCED_HEADING) || text.includes(SYNCED_HEADING))
	return lastNote?.includes(NOT_SYNCED_HEADING) ? 'now_synced' : undefined
}

export function resourceTypeSyncBlock(state: ResourceTypeSync): string {
	return state === 'unsynced'
		? `${NOT_SYNCED_HEADING}\nThis instance has not synced the Windmill Hub's resource types, so no hub type exists here yet (stripe, slack, postgresql, ...), including the one a hub script takes. ${HUB_SYNC_INSTRUCTIONS}\n\n`
		: `${SYNCED_HEADING}\nThe instance now holds the Windmill Hub's resource types: the earlier "not synced" note no longer applies.\n\n`
}

export const SUPPORTED_CHAT_SCRIPT_LANGUAGES = [
	'bunnative',
	'nativets',
	'bun',
	'deno',
	'python3',
	'php',
	'rust',
	'go',
	'bash',
	'postgresql',
	'mysql',
	'bigquery',
	'snowflake',
	'mssql',
	'graphql',
	'powershell',
	'csharp',
	'java',
	'duckdb',
	'ansible'
]

export function getLangContext(
	lang: ScriptLang | 'bunnative' | 'jsx' | 'tsx' | 'json',
	{
		allowResourcesFetch = false,
		workflowAsCode = false
	}: {
		allowResourcesFetch?: boolean
		workflowAsCode?: boolean
	} = {}
): string {
	// Get base language context from centralized prompts
	let context = workflowAsCode ? getWorkflowAsCodePrompt(lang) : getScriptPrompt(lang)

	// Fallback to the regular script prompt if WAC context is requested for an unsupported language.
	if (!context) {
		context = getScriptPrompt(lang)
	}

	// Add tool usage instructions for applicable languages
	if (['python3', 'php', 'bun', 'deno', 'nativets', 'bunnative'].includes(lang)) {
		if (allowResourcesFetch) {
			context += '\n\nTo query available resource types, use the `search_resource_types` tool.'
		}
	}

	return context
}

export async function getFormattedResourceTypes(
	lang: ScriptLang | 'bunnative',
	prompt: string,
	workspace: string
) {
	switch (lang) {
		case 'deno':
		case 'bun':
		case 'nativets':
		case 'bunnative':
		case 'python3':
		case 'php': {
			const { resourceTypes, note } = await searchResourceTypes(prompt, workspace, 5)

			const found =
				resourceTypes.length > 0
					? `RESOURCE_TYPES:\n${formatResourceTypes(resourceTypes, lang)}`
					: `No resource type found for "${prompt}".`

			return note ? `${found}\n\n${note}` : found
		}
		default:
			return ''
	}
}

const DB_SCHEMA_FUNCTION_DEF: ChatCompletionFunctionTool = {
	type: 'function',
	function: {
		name: 'get_db_schema',
		description: 'Gets the schema of the database',
		parameters: {
			type: 'object',
			properties: {
				resourcePath: { type: 'string', description: 'The path of the database resource' }
			},
			required: ['resourcePath']
		}
	}
}

export const MAX_SCHEMA_LENGTH = 100000 * 3.5

async function formatDBSchema(dbSchema: DBSchema) {
	let { stringified } = dbSchema
	if (dbSchema.lang === 'graphql') {
		if (stringified.length > MAX_SCHEMA_LENGTH) {
			stringified = stringified.slice(0, MAX_SCHEMA_LENGTH) + '...'
		}
		return 'GRAPHQL SCHEMA:\n' + stringified
	} else {
		if (stringified.length > MAX_SCHEMA_LENGTH) {
			stringified = stringified.slice(0, MAX_SCHEMA_LENGTH) + '...'
		}
		return (
			'DATABASE SCHEMA (each column is in the format [name, type, required, default?]):\n' +
			stringified
		)
	}
}

// Generic DB schema tool factory shared by the flow and global modes
export function createDbSchemaTool<T>(
	opts: { description?: string; updateEditorCache?: boolean } = {}
): SessionTool<T> {
	const { description, updateEditorCache = true } = opts
	return {
		// `getDbSchemas` below introspects by running a query job through /jobs/run/preview,
		// which jobs.rs refuses operators — so this reads like a lookup but gates like a run.
		requires: RUN_PREVIEW,
		def: description
			? {
					...DB_SCHEMA_FUNCTION_DEF,
					function: { ...DB_SCHEMA_FUNCTION_DEF.function, description }
				}
			: DB_SCHEMA_FUNCTION_DEF,
		// The one safe tool that starts a job: the job runs a fixed introspection query this
		// codebase authors, never the user's code, and writes nothing. Planning a change to a
		// database is not possible without its schema.
		planModeSafe: true,
		lookup: true,
		fn: async ({ args, workspace, toolCallbacks, toolId }) => {
			if (!args.resourcePath) {
				throw new Error('Database path not provided')
			}
			toolCallbacks.setToolStatus(toolId, {
				content: 'Getting database schema for ' + args.resourcePath + '...'
			})
			const resource = await ResourceService.getResource({
				workspace: workspace,
				path: args.resourcePath
			})
			const dbSchema = await getDbSchemas(
				resource.resource_type,
				args.resourcePath,
				workspace,
				(error) => {
					console.error(error)
				}
			)
			if (!dbSchema) {
				throw new Error('Database not found')
			}
			// The dbSchemas store is an editor cache keyed by resource path with no
			// workspace dimension: a chat that may operate on a different workspace than
			// the navigation one (global/session) must not write into it.
			if (updateEditorCache) {
				dbSchemas.update((schemas) => ({ ...schemas, [args.resourcePath]: dbSchema }))
			}
			const stringSchema = await formatDBSchema(dbSchema)
			toolCallbacks.setToolStatus(toolId, {
				content: 'Retrieved database schema for ' + args.resourcePath
			})
			return stringSchema
		}
	}
}

type PackageSearchQuery = {
	package: {
		name: string
		version: string
		links: {
			npm: string
			homepage: string
			repository: string
			bugs: string
		}
	}
	searchScore: number
}

type PackageSearchResult = {
	package: string
	documentation: string
	types: string
}

const packagesSearchCache = new Map<string, PackageSearchResult[]>()
export async function searchExternalIntegrationResources(
	args: { query: string },
	sessionAi?: SessionAi
): Promise<string> {
	try {
		if (packagesSearchCache.has(args.query)) {
			return JSON.stringify(packagesSearchCache.get(args.query))
		}

		const result = await fetch(
			`https://registry.npmjs.org/-/v1/search?text=${encodeURIComponent(args.query)}&size=2`
		)
		const data = await result.json()
		const best = Math.max(0, ...data.objects.map((r: PackageSearchQuery) => r.searchScore))
		const filtered = data.objects.filter(
			(r: PackageSearchQuery) => r.searchScore >= best * NPM_RUNNER_UP_SHARE
		)

		const model = sessionAi ? sessionAi.model : getCurrentModel()
		if (!model) {
			throw new Error('No model selected')
		}
		const modelContextWindow = getEffectiveModelContextWindow(
			model.provider,
			model.model,
			(sessionAi ? sessionAi.info : get(copilotInfo))?.contextWindowPerModel
		)
		const results: PackageSearchResult[] = await Promise.all(
			filtered.map(async (r: PackageSearchQuery) => {
				let documentation = ''
				let types = ''
				try {
					const docResponse = await fetch(`https://unpkg.com/${r.package.name}/readme.md`)
					const docLimit = Math.floor((modelContextWindow * DOCS_CONTEXT_PERCENTAGE) / 100)
					documentation = await docResponse.text()
					documentation = documentation.slice(0, docLimit)
				} catch (error) {
					console.error('Error getting documentation for package:', error)
					documentation = ''
				}
				try {
					const typesResponse = await fetchNpmPackageTypes(r.package.name, r.package.version)
					const typesLimit = Math.floor((modelContextWindow * TYPES_CONTEXT_PERCENTAGE) / 100)
					types = typesResponse.types.slice(0, typesLimit)
				} catch (error) {
					console.error('Error getting types for package:', error)
					types = ''
				}
				return {
					package: r.package.name,
					documentation: documentation,
					types: types
				}
			})
		)
		packagesSearchCache.set(args.query, results)
		return JSON.stringify(results)
	} catch (error) {
		console.error('Error searching external integration resources:', error)
		return 'Error searching external integration resources'
	}
}

const SEARCH_NPM_PACKAGES_TOOL: ChatCompletionFunctionTool = {
	type: 'function',
	function: {
		name: 'search_npm_packages',
		description: 'Search for npm packages and their documentation',
		parameters: {
			type: 'object',
			properties: {
				query: {
					type: 'string',
					description: 'The query to search for'
				}
			},
			required: ['query']
		}
	}
}

export const searchNpmPackagesTool: SessionTool<{}> = {
	requires: NONE,
	def: SEARCH_NPM_PACKAGES_TOOL,
	planModeSafe: true,
	lookup: true,
	fn: async ({ args, toolId, toolCallbacks, helpers }) => {
		toolCallbacks.setToolStatus(toolId, { content: 'Searching for relevant packages...' })
		const sessionAi = (helpers as { sessionAi?: () => SessionAi } | undefined)?.sessionAi
		const result = await searchExternalIntegrationResources(args, sessionAi?.())
		toolCallbacks.setToolStatus(toolId, { content: 'Retrieved relevant packages' })
		return result
	}
}

export async function fetchNpmPackageTypes(
	packageName: string,
	version: string = 'latest'
): Promise<{ success: boolean; types: string; error?: string }> {
	try {
		const typeDefinitions = new Map<string, string>()

		const ata = setupTypeAcquisition({
			projectName: 'NPM-Package-Types',
			depsParser: () => [],
			root: '',
			delegate: {
				receivedFile: (code: string, path: string) => {
					if (path.endsWith('.d.ts')) {
						typeDefinitions.set(path, code)
					}
				},
				localFile: () => {}
			}
		})

		const depsToGet: DepsToGet = [
			{
				raw: packageName,
				module: packageName,
				version: version
			}
		]

		await ata(depsToGet)

		if (typeDefinitions.size === 0) {
			return {
				success: false,
				types: '',
				error: `No type definitions found for ${packageName}`
			}
		}

		const formattedTypes = Array.from(typeDefinitions.entries())
			.map(([path, content]) => `// ${path}\n${content}`)
			.join('\n\n')

		return {
			success: true,
			types: formattedTypes
		}
	} catch (error) {
		console.error('Error fetching NPM package types:', error)
		return {
			success: false,
			types: '',
			error: `Error fetching package types: ${error instanceof Error ? error.message : 'Unknown error'}`
		}
	}
}
