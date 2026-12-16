import { isCloudHosted } from '$lib/cloud'
import { WORKSPACE_SHOW_SLACK_CMD, WORKSPACE_SHOW_WEBHOOK_CLI_SYNC } from '$lib/consts'
import type { PageHeaderSubpage } from '$lib/components/pageHeaderRegistry.svelte'
import { WORKSPACE_SETTINGS_PATH } from '$lib/components/sessions/previewPaths'

export type WorkspaceSectionId =
	| 'general'
	| 'users'
	| 'ai'
	| 'labels'
	| 'premium'
	| 'git_sync'
	| 'dev_workspace'
	| 'rulesets'
	| 'slack'
	| 'webhook'
	| 'native_triggers'
	| 'error_handler'
	| 'variable_expiration'
	| 'critical_alerts'
	| 'windmill_data_tables'
	| 'windmill_lfs'
	| 'volume_storage'
	| 'ducklake'
	| 'dbt'
	| 'default_app'
	| 'shared_ui'
	| 'dependencies'
	| 'encryption'
	| 'trashbin'

export type WorkspaceSettingsSection = {
	id: WorkspaceSectionId
	label: string
	showIf?: boolean
	isEE?: boolean
}

/** The sections an admin sees in workspace settings, in sidebar order. Read outside the page as
 * well, by the session preview's picker, which lists them before the page has loaded. */
export const WORKSPACE_SETTINGS_SECTION_GROUPS: {
	title?: string
	items: WorkspaceSettingsSection[]
}[] = [
	{
		items: [
			{
				id: 'general',
				label: 'General'
			},
			{
				id: 'users',
				label: 'Users'
			},
			{
				id: 'ai',
				label: 'Windmill AI'
			},
			{
				id: 'labels',
				label: 'Labels',
				aiId: 'workspace-settings-labels',
				aiDescription: 'Colors for the labels used across this workspace'
			},
			{
				id: 'premium',
				label: 'Premium plans',
				showIf: isCloudHosted()
			}
		]
	},
	{
		title: 'Git & deployment',
		items: [
			{
				id: 'git_sync',
				label: 'Git sync',
				isEE: true
			},
			{
				id: 'dev_workspace',
				label: 'Dev workspace'
			},
			{
				id: 'rulesets',
				label: 'Rulesets',
				isEE: true
			}
		]
	},
	{
		title: 'Integrations',
		items: [
			{
				id: 'slack',
				label: 'Slack / Teams',
				showIf: WORKSPACE_SHOW_SLACK_CMD
			},
			{
				id: 'webhook',
				label: 'Webhook',
				showIf: WORKSPACE_SHOW_WEBHOOK_CLI_SYNC && !isCloudHosted()
			},
			{
				id: 'native_triggers',
				label: 'Integration triggers'
			}
		]
	},
	{
		title: 'Hooks',
		items: [
			{
				id: 'error_handler',
				label: 'Error / success handler',
				isEE: true
			},
			{
				id: 'variable_expiration',
				label: 'Variable expiration'
			},
			{
				id: 'critical_alerts',
				label: 'Critical alerts',
				isEE: true
			}
		]
	},
	{
		title: 'Data & storage',
		items: [
			{
				id: 'windmill_data_tables',
				label: 'Data tables'
			},
			{
				id: 'windmill_lfs',
				label: 'Object storage (S3)'
			},
			{
				id: 'volume_storage',
				label: 'Volumes'
			},
			{
				id: 'ducklake',
				label: 'Ducklake'
			},
			{
				id: 'dbt',
				label: 'dbt'
			}
		]
	},
	{
		title: 'Advanced',
		items: [
			{
				id: 'default_app',
				label: 'Apps',
				isEE: true
			},
			{
				id: 'shared_ui',
				label: 'Shared UI folder'
			},
			{
				id: 'dependencies',
				label: 'Dependencies'
			},
			{
				id: 'encryption',
				label: 'Encryption'
			},
			{
				id: 'trashbin',
				label: 'Trashbin'
			}
		]
	}
]

/** Older `tab` values that open a section under another id. */
const SECTION_ALIASES: Record<string, string> = {
	teams: 'slack',
	success_handler: 'error_handler',
	// The Deployment UI tab was folded into Dev workspace; its links keep working.
	deploy_to: 'dev_workspace'
}

/** The section a `tab` query value opens. */
export function workspaceSettingsSectionId(tab: string): string {
	return SECTION_ALIASES[tab] ?? tab
}

/** The sections as picker subpages, each a link to `/workspace_settings?tab=<id>`. */
export function workspaceSettingsSubpages(currentTab?: string): PageHeaderSubpage[] {
	return WORKSPACE_SETTINGS_SECTION_GROUPS.flatMap((group) =>
		group.items
			.filter((i) => i.showIf !== false)
			.map((i) => ({
				label: i.label,
				href: `${WORKSPACE_SETTINGS_PATH}?tab=${i.id}`,
				group: group.title,
				current: i.id === currentTab
			}))
	)
}
