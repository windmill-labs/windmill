import { AppService, FlowService, type Script } from './gen'
import type { Schema } from './common'
import hubPathsData from './hubPaths.json'
import { emptySchema, encodeState } from './utils'
import {
	replacePlaceholderForSignatureScriptTemplate,
	SIGNATURE_TEMPLATE_FLOW_HUB_ID,
	SIGNATURE_TEMPLATE_SCRIPT_HUB_PATH
} from './components/triggers/http/utils'

export const DEFAULT_HUB_BASE_URL = 'https://hub.windmill.dev'
export const PRIVATE_HUB_MIN_VERSION = 10_000_000

export const HubScript = {
	SIGNATURE_TEMPLATE: SIGNATURE_TEMPLATE_SCRIPT_HUB_PATH
} as const

export const HubFlow = {
	SIGNATURE_TEMPLATE: SIGNATURE_TEMPLATE_FLOW_HUB_ID
} as const

/**
 * The Hub's script submission form, prefilled with this script. The Hub decodes the
 * hash, so the code never reaches its server until the user submits. Flows and apps
 * reach the Hub inside a project, published from a folder, so only scripts have this.
 */
export function scriptToHubUrl(
	script: Pick<
		Script,
		'content' | 'summary' | 'description' | 'kind' | 'language' | 'schema' | 'lock'
	>,
	hubBaseUrl: string
): URL {
	const { content, summary, kind, language, schema } = script
	const url = new URL(hubBaseUrl + '/scripts/add')
	url.hash = encodeState({
		content,
		summary,
		description: script.description ?? '',
		kind,
		language,
		schema,
		lock: script.lock ?? ''
	})
	return url
}

export function replaceScriptPlaceholderWithItsValues(id: string, content: string) {
	switch (id) {
		case HubScript.SIGNATURE_TEMPLATE:
		case HubFlow.SIGNATURE_TEMPLATE:
			return replacePlaceholderForSignatureScriptTemplate(content)
		default:
			return content
	}
}

export async function loadHubFlowPreview(id: number) {
	const { flow } = await FlowService.getHubFlowById({ id })
	if (!flow) return
	const preview = structuredClone(flow)
	const preprocessor = preview.value.preprocessor_module?.value
	if (preprocessor?.type === 'rawscript') {
		preprocessor.content = replaceScriptPlaceholderWithItsValues(String(id), preprocessor.content)
	}
	const schema = preview.schema
	return {
		...preview,
		path: `hub/flows/${id}`,
		schema:
			schema && typeof schema === 'object' && Object.keys(schema).length
				? (schema as Schema)
				: emptySchema()
	}
}

export async function loadHubFlows() {
	try {
		const flows = (await FlowService.listHubFlows()).flows ?? []
		const processed = flows.sort((a, b) => b.votes - a.votes)
		return processed
	} catch {
		console.error('Hub is not available')
	}
}

export async function loadHubApps() {
	try {
		const apps = (await AppService.listHubApps()).apps ?? []
		const processed = apps.sort((a, b) => b.votes - a.votes)
		return processed
	} catch {
		console.error('Hub is not available')
	}
}

type HubPaths = {
	gitSyncTest: string
	gitInitRepo: string
	slackErrorHandler: string
	slackRecoveryHandler: string
	slackSuccessHandler: string
	slackReport: string
	discordReport: string
	smtpReport: string
	teamsErrorHandler: string
	teamsRecoveryHandler: string
	teamsSuccessHandler: string
	slackVariableExpirationHandler: string
	teamsVariableExpirationHandler: string
	emailErrorHandler: string
	cloneRepoToS3forGitRepoViewer: string
	appReport: string
}

export const hubPaths = hubPathsData as HubPaths
