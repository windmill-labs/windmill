import { get } from 'svelte/store'
import type { Schema, SupportedLanguage } from './common'
import {
	FlowService,
	type Script,
	ScriptService,
	ScheduleService,
	type WorkspaceDefaultScripts
} from './gen'
import { hubBaseUrlStore, workspaceStore } from './stores'
import { getHubFlowIdFromPath } from './utils'

export function scriptLangToEditorLang(
	lang:
		| Script['language']
		| 'bunnative'
		| 'javascript'
		| 'frontend'
		| 'jsx'
		| 'tsx'
		| 'text'
		| 'json'
		| undefined
) {
	if (lang == 'deno') {
		return 'typescript'
	} else if (lang == 'bun' || lang == 'bunnative' || lang == 'frontend' || lang == 'tsx') {
		return 'typescript'
	} else if (lang == 'nativets') {
		return 'typescript'
	} else if (lang == 'text') {
		return 'text'
	} else if (lang == 'javascript' || lang == 'jsx') {
		return 'javascript'
	} else if (lang == 'postgresql') {
		return 'sql'
	} else if (lang == 'mysql') {
		return 'sql'
	} else if (lang == 'bigquery') {
		return 'sql'
	} else if (lang == 'oracledb') {
		return 'sql'
	} else if (lang == 'snowflake') {
		return 'sql'
	} else if (lang == 'mssql') {
		return 'sql'
	} else if (lang == 'duckdb') {
		return 'sql'
	} else if (lang == 'python3') {
		return 'python'
	} else if (lang == 'bash') {
		return 'shell'
	} else if (lang == 'powershell') {
		return 'powershell'
	} else if (lang == 'php') {
		return 'php'
	} else if (lang == 'rust') {
		return 'rust'
	} else if (lang == 'graphql') {
		return 'graphql'
	} else if (lang == 'ansible') {
		return 'yaml'
	} else if (lang == 'csharp') {
		return 'csharp'
	} else if (lang == 'nu') {
		return 'nu'
	} else if (lang == 'java') {
		return 'java'
	} else if (lang == 'rlang') {
		return 'r'
	} else if (lang == 'dbt') {
		// the script content is the YAML descriptor; the project's own files ride
		// with it as its module bundle
		return 'yaml'
		// for related places search: ADD_NEW_LANG
	} else if (lang == undefined) {
		return 'typescript'
	} else {
		return lang
	}
}

export function extToScriptLang(lang: string): 'bun' | 'python3' | undefined {
	switch (lang) {
		case 'ts':
			return 'bun'
		case 'py':
			return 'python3'
	}
	return undefined
}
export type ScriptSchedule = {
	summary: string | undefined
	args: Record<string, any>
	cron: string
	timezone: string
	enabled: boolean
}

// Load the schedule of a flow given its path and the workspace
export async function loadScriptSchedule(
	path: string,
	workspace: string
): Promise<ScriptSchedule | undefined> {
	const existsSchedule = await ScheduleService.existsSchedule({
		workspace,
		path
	})

	if (!existsSchedule) {
		return undefined
	}

	const schedule = await ScheduleService.getSchedule({
		workspace,
		path
	})

	return {
		summary: schedule.summary ?? undefined,
		enabled: schedule.enabled,
		cron: schedule.schedule,
		timezone: schedule.timezone,
		args: schedule.args ?? {}
	}
}

export async function loadSchemaFlow(
	path: string,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
): Promise<Schema> {
	const flow = await FlowService.getFlowByPath({
		workspace: workspace ?? get(workspaceStore)!,
		path: path ?? ''
	})
	return flow.schema as any
}

export function scriptPathToHref(path: string, hubBaseUrl: string): string {
	if (path.startsWith('hub/')) {
		return hubBaseUrl + '/from_version/' + path.substring(4)
	} else {
		return `/scripts/get/${path}?workspace=${get(workspaceStore)}`
	}
}

export function flowPathToHref(path: string, hubBaseUrl: string = get(hubBaseUrlStore)): string {
	if (path.startsWith('hub/flows/')) {
		const hubFlowId = getHubFlowIdFromPath(path)
		return hubFlowId ? `${hubBaseUrl}/flows/${hubFlowId}` : hubBaseUrl
	}

	return `/flows/get/${path}?workspace=${get(workspaceStore)}`
}

const scriptLanguagesArray: [SupportedLanguage | 'docker' | 'bunnative', string][] = [
	['bun', 'TypeScript (Bun)'],
	['python3', 'Python'],
	['bash', 'Bash'],
	['go', 'Go'],
	['nativets', 'REST'],
	['bunnative', 'REST'],
	['postgresql', 'PostgreSQL'],
	['mysql', 'MySQL'],
	['bigquery', 'BigQuery'],
	['oracledb', 'Oracle Database'],
	['snowflake', 'Snowflake'],
	['mssql', 'MS SQL Server'],
	['graphql', 'GraphQL'],
	['powershell', 'PowerShell'],
	['php', 'PHP'],
	['rust', 'Rust'],
	['ansible', 'Ansible'],
	['csharp', 'C#'],
	['docker', 'Docker'],
	['nu', 'Nu'],
	['java', 'Java'],
	['duckdb', 'DuckDB'],
	['ruby', 'Ruby'],
	['rlang', 'R'],
	['dbt', 'dbt'],
	// Not offered for new scripts (see `processLangs`); listed for the label of
	// existing ones.
	['deno', 'Deno']
	// for related places search: ADD_NEW_LANG
]
/**
 * Languages a MODULE-LESS script cannot be written in.
 *
 * A dbt script IS its module bundle — `dbt_project.yml` and the models — and a
 * flow step's or an app's inline script is a raw body with nowhere to carry
 * one, so choosing it there produces a job that fails when the worker looks for
 * the project. A flow reaches dbt the same way it reaches any other script: by
 * path, to a deployed one.
 */
const LANGS_NEEDING_MODULES = ['dbt']

/** `processLangs` for a surface whose scripts have no module bundle. */
export function processInlineLangs(selected: string | undefined, langs: string[]): string[] {
	return processLangs(selected, langs).filter((l) => !LANGS_NEEDING_MODULES.includes(l))
}

export function processLangs(selected: string | undefined, langs: string[]): string[] {
	// Only a script already written in deno keeps the option, whether or not the
	// workspace's saved order still carries it.
	langs = langs.filter((lang) => lang !== 'deno')
	if (selected === 'deno') {
		langs = [...langs, 'deno']
	}
	if (selected === 'nativets') {
		return langs
	} else {
		let ls = langs.filter((lang) => lang !== 'nativets')

		//those languages are newer and may not be in the saved list
		let nl = [
			'bunnative',
			'rust',
			'ansible',
			'csharp',
			'nu',
			'java',
			'duckdb',
			'ruby',
			'rlang',
			'dbt'
		]
		// for related places search: ADD_NEW_LANG
		nl.forEach((lang) => {
			if (!ls.includes(lang)) {
				ls.push(lang)
			}
		})
		return ls
	}
}

export const defaultScriptLanguages = Object.fromEntries(scriptLanguagesArray)

export function inlineScriptChoices(
	settings?: WorkspaceDefaultScripts
): [string, SupportedLanguage | 'docker'][] {
	return processInlineLangs(undefined, settings?.order ?? Object.keys(defaultScriptLanguages))
		.filter((lang) => defaultScriptLanguages[lang] && !settings?.hidden?.includes(lang))
		.map((lang) => [defaultScriptLanguages[lang], lang as SupportedLanguage | 'docker'])
}

export async function getScriptByPath(
	path: string,
	// The acting workspace when called from a session live editor; defaults to
	// the navigation workspace for full-page callers.
	workspace?: string
): Promise<{
	content: string
	language: SupportedLanguage
	schema: any
	description: string
	tag: string | undefined
	concurrent_limit: number | undefined
	concurrency_time_window_s: number | undefined
	lock?: string
	created_at?: string
	hash?: string
	on_behalf_of?: string
	on_behalf_of_email?: string
}> {
	if (path.startsWith('hub/')) {
		const { content, language, schema, lockfile } = await ScriptService.getHubScriptByPath({ path })

		return {
			content,
			language: language as SupportedLanguage,
			schema,
			description: '',
			tag: undefined,
			concurrent_limit: undefined,
			concurrency_time_window_s: undefined,
			lock: lockfile
		}
	} else {
		const script = await ScriptService.getScriptByPath({
			workspace: workspace ?? get(workspaceStore)!,
			path: path ?? ''
		})
		return {
			content: script.content,
			language: script.language,
			schema: script.schema,
			description: script.description,
			tag: script.tag,
			concurrent_limit: script.concurrent_limit,
			concurrency_time_window_s: script.concurrency_time_window_s,
			lock: script.lock,
			hash: script.hash,
			created_at: script.created_at,
			on_behalf_of: script.on_behalf_of,
			on_behalf_of_email: script.on_behalf_of_email
		}
	}
}

export async function getLatestHashForScript(path: string, workspace?: string): Promise<string> {
	const script = await ScriptService.getScriptByPath({
		workspace: workspace ?? get(workspaceStore)!,
		path: path ?? ''
	})
	return script.hash
}
