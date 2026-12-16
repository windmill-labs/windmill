import type { SearchableSettingItem } from '$lib/components/instanceSettings'
import type { WorkspaceSectionId, WorkspaceSettingsSection } from './workspaceSettingsSections'

/** The text of workspace settings, written once: the page renders it and the settings search
 * matches it. A section's header and a setting's card read theirs with `sectionHeaderProps` and
 * `settingCardProps`, so a setting shown on the page without an entry here does not compile. */

type SectionHeader = {
	title: string
	/** May hold HTML: it is rendered with `{@html}`. */
	description?: string
	link?: string
	/** Words a user may type that the text does not contain. Matched, never displayed. */
	keywords?: string
}

export const WORKSPACE_SECTION_HEADERS: Record<WorkspaceSectionId, SectionHeader> = {
	general: {
		title: 'General',
		description: 'Configure general workspace settings.',
		link: 'https://www.windmill.dev/docs/core_concepts/workspace_settings'
	},
	users: {
		title: 'Members',
		description:
			'Add members to your workspace and manage their roles. You can also auto-add users to join your workspace.',
		link: 'https://www.windmill.dev/docs/core_concepts/roles_and_permissions',
		keywords: 'users permissions'
	},
	ai: {
		title: 'Windmill AI',
		description: 'Windmill AI integrates with your favorite AI providers and models.',
		link: 'https://www.windmill.dev/docs/core_concepts/ai_generation',
		keywords: 'copilot llm'
	},
	labels: {
		title: 'Labels',
		description:
			'Labels mark scripts, flows, apps, resources, variables, schedules and folders. A group gathers labels an item takes one of, such as the environment it runs in, and gives its color to those without one of their own.',
		keywords: 'tags colors'
	},
	premium: { title: 'Premium plans', keywords: 'billing subscription' },
	git_sync: {
		title: 'Git Sync',
		description:
			'Connect the Windmill workspace to a Git repository: each deploy commits scripts, flows, and apps to the repository, and new commits to the repository can automatically deploy into the workspace.',
		link: 'https://www.windmill.dev/docs/advanced/git_sync',
		keywords: 'github gitlab'
	},
	dev_workspace: {
		title: 'Dev workspace',
		description:
			'Pair this workspace with a dev workspace: the same code with a different environment. Edits are made in the dev workspace and promoted to prod.',
		link: 'https://www.windmill.dev/docs/core_concepts/staging_prod',
		keywords: 'staging deploy'
	},
	rulesets: {
		title: 'Workspace Protection Rulesets',
		description:
			'Create and manage protection rules that define restrictions and specify which groups and users can bypass those restrictions. Users not in any bypass list will be subject to the configured rules.'
	},
	slack: {
		title: 'Workspace connections to Slack and Teams',
		description:
			"With workspace connections, you can trigger scripts or flows with a '/windmill' command with your Slack or Teams bot or set the workspace error handler to send notifications to your Slack or Teams channel.",
		link: 'https://www.windmill.dev/docs/core_concepts/error_handling#workspace-error-handler',
		keywords: 'bot'
	},
	webhook: {
		title: 'Workspace webhook',
		description:
			'Connect your Windmill workspace to an external service to sync or get notified about any change.',
		link: 'https://www.windmill.dev/docs/core_concepts/webhooks#workspace-webhook'
	},
	native_triggers: {
		title: 'Integration triggers',
		description:
			'Configure the OAuth app of each service. Members connect their own account when creating a trigger, or use the shared account, and each trigger acts as the account it was created with.',
		link: 'https://www.windmill.dev/docs/core_concepts/native_triggers',
		keywords: 'nextcloud google'
	},
	error_handler: {
		title: 'Workspace error / success handler',
		description:
			'Configure handlers that automatically execute when scripts or flows in the workspace fail or succeed.',
		link: 'https://www.windmill.dev/docs/core_concepts/error_handling#workspace-error-handler',
		keywords: 'failure'
	},
	variable_expiration: {
		title: 'Variable expiration handler',
		description:
			'Run a script or flow ahead of the date the value of a workspace variable expires, so it can be rotated before it stops working.',
		link: 'https://www.windmill.dev/docs/core_concepts/variables_and_secrets',
		keywords: 'rotate secret'
	},
	critical_alerts: {
		title: 'Workspace critical alerts',
		description:
			'Critical alerts within the scope of a workspace are sent to the workspace admins through a UI notification.',
		link: 'https://www.windmill.dev/docs/core_concepts/critical_alerts'
	},
	windmill_data_tables: {
		title: 'Data tables',
		description:
			"Relational storage the whole workspace shares under one name. Scripts, flows and apps address it as <span class='font-mono'>datatable://main</span> instead of picking a PostgreSQL resource, so nobody needs access to the credentials to query it, and you can point that name at another database without touching a line of code. Browse and edit tables, and version schema changes as migrations, from here.",
		link: 'https://www.windmill.dev/docs/core_concepts/persistent_storage/data_tables',
		keywords: 'sql'
	},
	windmill_lfs: {
		title: 'Workspace object storage (S3/Azure Blob/GCS)',
		description:
			'Connect your Windmill workspace to your S3 bucket, Azure Blob storage, or Google Cloud Storage to enable users to read and write from object storage without having to have access to the credentials.',
		link: 'https://www.windmill.dev/docs/core_concepts/object_storage_in_windmill#workspace-object-storage'
	},
	volume_storage: {
		title: 'Volume storage',
		description:
			'Select which storage volumes should use. If disabled, scripts with volumes will fail with an error.',
		link: 'https://www.windmill.dev/docs/core_concepts/volumes'
	},
	ducklake: {
		title: 'Ducklake',
		description:
			'Windmill has first class support for Ducklake. You can use and explore ducklakes like a normal SQL database, even though the data is actually stored in parquet files in S3 !',
		link: 'https://www.windmill.dev/docs/core_concepts/persistent_storage/ducklake',
		keywords: 'lake catalog'
	},
	dbt: {
		title: 'dbt warehouses',
		description:
			"Where dbt projects in this workspace run. A project picks a warehouse by name with <span class='font-mono'>profile.warehouse</span> in its descriptor, and gets <span class='font-mono'>main</span> when it names none. Point each warehouse at a Windmill connection resource, or at a <span class='font-mono'>dbt_profile</span> resource holding a <span class='font-mono'>profiles.yml</span> target for any other adapter. Anyone who can run a dbt script builds with these warehouses without being granted the resource.",
		link: 'https://www.windmill.dev/docs/getting_started/scripts_quickstart/dbt'
	},
	default_app: {
		title: 'Workspace default app',
		description:
			'If configured, users who are operators in this workspace will be redirected to this app automatically when logging into this workspace. Make sure the default app is shared with all the operators of this workspace before turning this feature on.',
		link: 'https://www.windmill.dev/docs/apps/default_app'
	},
	shared_ui: {
		title: 'Shared UI folder',
		description:
			"Workspace-shared frontend files (components, styles, helpers) that the raw app bundler merges under the <code>/ui/</code> path. Raw apps can import shared components with <code>import { Button } from '/ui/Button'</code>.",
		keywords: 'raw app components'
	},
	dependencies: {
		title: 'Enforced Dependencies',
		description:
			'Enforced Dependencies define dependency specifications for scripts by language. Unnamed dependencies serve as workspace defaults, while named dependencies can be referenced by scripts using #raw_reqs annotations.',
		link: 'https://www.windmill.dev/docs/core_concepts/workspace_dependencies',
		keywords: 'requirements packages lockfile'
	},
	encryption: {
		title: 'Workspace secret encryption',
		description:
			"When updating the encryption key of a workspace, all secrets will be re-encrypted with the new key and the previous key will be replaced by the new one. If you're manually updating the key to match another workspace key from another Windmill instance, make sure not to use the 'SECRET_SALT' environment variable or, if you're using it, make sure it the salt matches across both instances.",
		link: 'https://www.windmill.dev/docs/core_concepts/workspace_secret_encryption'
	},
	trashbin: {
		title: 'Trashbin',
		description:
			'When scripts, flows, apps, resources, variables, schedules, or triggers are deleted, they are moved to the trashbin and kept for 3 days before being permanently removed. Admins can restore or permanently delete items from here.',
		keywords: 'deleted restore'
	}
}

type SettingText = {
	section: WorkspaceSectionId
	label: string
	/** May hold HTML: `SettingCard` renders it with `{@html}`. */
	description?: string
	tooltip?: string
	keywords?: string
	/** The entry whose element a search pick scrolls to, when this one has none of its own (a
	 * toggle inside another entry's card). */
	anchor?: string
	/** The page renders this entry only in that context; the search leaves it out elsewhere. */
	onlyIn?: 'ee_fork'
}

/** Every setting, in the order the search lists them. The key is the `data-setting-key` of the
 * element that renders it. */
export const WORKSPACE_SETTINGS = {
	workspace_name: { section: 'general', label: 'Workspace name', description: 'Displayable name' },
	workspace_id: {
		section: 'general',
		label: 'Workspace ID',
		description: 'Slug to uniquely identify your workspace'
	},
	workspace_color: {
		section: 'general',
		label: 'Workspace color',
		description: 'Color to identify the current workspace in the list of workspaces'
	},
	export_workspace: {
		section: 'general',
		label: 'Export workspace',
		keywords: 'download zip tarball backup'
	},
	archive_workspace: { section: 'general', label: 'Archive workspace', keywords: 'hide unarchive' },
	delete_workspace: {
		section: 'general',
		label: 'Delete workspace',
		keywords: 'remove permanently'
	},

	auto_add_members: {
		section: 'users',
		label: 'Who joins without an invite',
		keywords: 'auto-add auto-invite domain instance group'
	},
	invites: {
		section: 'users',
		label: 'Invites',
		description: 'Manage invites on your workspace.',
		keywords: 'pending'
	},

	ai_providers: { section: 'ai', label: 'AI Providers', keywords: 'openai anthropic key' },
	ai_default_chat_model: { section: 'ai', label: 'Default chat model' },
	ai_metadata_model: {
		section: 'ai',
		label: 'Metadata generation model',
		description: 'Used for automatic summaries, descriptions, and tool names.',
		tooltip: 'If unset, the default chat model is used.'
	},
	ai_code_completion: { section: 'ai', label: 'Code completion', keywords: 'autocomplete' },
	ai_code_completion_model: { section: 'ai', label: 'Code completion model' },
	ai_output_limits: {
		section: 'ai',
		label: 'Model output limits',
		description: 'The maximum output tokens for each model.',
		tooltip: 'These limits apply to all AI chat interactions in the workspace.'
	},
	ai_context_windows: {
		section: 'ai',
		label: 'Model context windows',
		description: 'The context size AI chat plans for with each model.',
		tooltip:
			'Older messages are summarized as a conversation nears it. Set it for models the built-in list does not know, such as local models served through Custom AI.'
	},
	ai_model_pricing: {
		section: 'ai',
		label: 'Model pricing',
		description: 'Rates in USD per million tokens, used to cost AI usage.',
		tooltip:
			'Built-in list prices are a best-effort snapshot you can adjust. Rates apply only where the provider returned no cost of its own; a cost it returned is used as is. A model with no built-in price starts empty and reports usage without a cost until you set one. An empty cache rate uses the figure shown in the field, and a rate of 0 prices those tokens as free.'
	},
	ai_system_prompts: {
		section: 'ai',
		label: 'Custom system prompts',
		description: 'Customize AI behavior with your own system prompts.',
		tooltip: 'These apply to all workspace members, after any instance-level prompts.'
	},
	ai_web_search: {
		section: 'ai',
		label: 'Web search',
		description: 'The search API AI chat uses when the model has no web search of its own.',
		tooltip:
			"Also used when the provider's native web search is turned off above. Members search with the key of the resource picked here, without needing access to it."
	},
	ai_workspace_models: {
		section: 'ai',
		label: 'Workspace models in flows, agents and scripts',
		description:
			'Let AI agent and decision steps, saved agents, eval judges and scripts run on these models, with no AI resource of their own.',
		tooltip:
			"Once turned off, these can only use AI resources, and those already on workspace models fail until they are changed. Otherwise every flow and script author can spend the workspace's AI budget, within the output limits above. Scripts reach these models through the SDK's AI settings connection; those that call the AI proxy without it are not affected by this setting."
	},
	ai_hide_sessions: {
		section: 'ai',
		label: 'Hide AI sessions',
		description: 'Hide AI sessions and the AI assistant buttons from every member.',
		tooltip:
			'Covers chat, code generation and completion, and AI fix. AI agent steps and the AI sandbox in flows keep working. This hides the assistant in the UI only: it does not restrict API access to the configured providers.'
	},
	ai_session_backups: {
		section: 'ai',
		label: 'AI session backups',
		description:
			"Back AI sessions up to the workspace's object storage, so they follow members across devices.",
		tooltip:
			"Encrypted with the workspace key, and restored on a new device or after clearing site data. Without workspace object storage, the instance's stands in if it has one and allows it; otherwise nothing is stored. Turn it off to keep sessions in the browser only."
	},
	ai_session_retention: {
		section: 'ai',
		label: 'AI session retention',
		description: 'Delete AI sessions left untouched for this many days. Empty keeps them.',
		tooltip:
			"The backup in the workspace's object storage counts from the last push that reached it. A member's browser copy counts from its last use there, and is deleted the next time that browser loads Windmill in a single tab over https. Archived sessions count too."
	},
	ai_usage: {
		section: 'ai',
		label: 'AI usage',
		description: "Token spend across this workspace's AI sessions, agents and scripts.",
		tooltip:
			"Grouped by day, user, model or origin. Agents counts AI agent and decision steps on these workspace models, including saved agents, their evaluations and conversations with flows and agents, under the user they run as. Steps on an AI resource of their own and AI Sandbox steps are not counted. Scripts counts the calls scripts, flow steps and app runnables make on these models through the SDK's AI settings connection, under the user they run as. A script run locally is not counted. Costs are estimated from the workspace's effective model rates unless the provider reported one."
	},

	deploy_target: {
		section: 'dev_workspace',
		label: 'Workspace this one deploys into',
		onlyIn: 'ee_fork'
	},
	deployable_items: {
		section: 'dev_workspace',
		label: 'Deployable items',
		onlyIn: 'ee_fork',
		description:
			'You can filter which items can be deployed to the production workspace. By default everything is deployable.',
		keywords: 'promote filter'
	},
	remote_deploy_target: {
		section: 'dev_workspace',
		label: 'Workspace on another instance',
		description:
			'Deploy the same items to a workspace on a different Windmill instance. Each person deploying connects with their own token for that instance, from the deploy drawer.'
	},

	slack_command_script: {
		section: 'slack',
		label: 'Script or flow to run on /windmill command',
		description:
			'Pick a script or flow meant to be triggered when the `/windmill` command is invoked.'
	},
	slack_channel_agents: {
		section: 'slack',
		label: 'Agents shared in Slack',
		description:
			"Bot mentions that name no agent go to the channel's default agent. Share an agent or change its channels from its settings."
	},

	webhook_url: {
		section: 'webhook',
		label: 'URL to send requests to',
		description:
			'This URL will be POSTed to with a JSON body depending on the type of event. The type is indicated by the type field. The other fields are dependent on the type.'
	},
	webhook_events: {
		section: 'webhook',
		label: 'Events to send',
		description: 'Send every event, or only the categories you select.'
	},

	error_handler: { section: 'error_handler', label: 'Error handler' },
	error_handler_muted_on_cancel: {
		section: 'error_handler',
		label: 'Do not run error handler for canceled jobs',
		anchor: 'error_handler'
	},
	error_handler_muted_on_user_path: {
		section: 'error_handler',
		label: 'Do not run error handler for u/ scripts and flows',
		anchor: 'error_handler'
	},
	error_handler_muted_on_ui_runs: {
		section: 'error_handler',
		label: 'Do not run error handler for jobs started from the UI',
		tooltip:
			'The person who started them sees the error. Schedules, triggers, webhooks, apps, and API or CLI runs still run the handler. Applies once every worker runs 1.776 or later.',
		anchor: 'error_handler'
	},
	success_handler: { section: 'error_handler', label: 'Success handler' },

	variable_expiration_notify_before: {
		section: 'variable_expiration',
		label: 'Notify before expiry',
		description: "How long before a variable's value expires the handler runs"
	},
	variable_expiration_remind_every: {
		section: 'variable_expiration',
		label: 'Remind every',
		description:
			'Run the handler again at this interval until the value expires. Expiries are checked every 5 minutes, so shorter intervals act as 5 minutes. Leave empty or at 0 for a single notice.'
	},
	variable_expiration_muted_on_user_path: {
		section: 'variable_expiration',
		label: 'Do not run the handler for variables in u/ paths'
	},

	mute_critical_alerts: {
		section: 'critical_alerts',
		label: 'Mute critical alerts UI for this workspace'
	},

	default_app: { section: 'default_app', label: 'App', keywords: 'default app operator redirect' },
	app_rate_limiting: {
		section: 'default_app',
		label: 'Rate limiting',
		description:
			'Limit the number of public (anonymous) app executions per minute per server. Set to 0 or leave empty to disable. This is a per-server limit, not a global limit.'
	},
	app_guests: {
		section: 'default_app',
		label: 'Guests',
		description:
			"An app set to Guests can be opened by anyone your identity provider authenticates, or by a JWT your own backend signs (configured below), without a Windmill account. They join no workspace, see nothing else, and take no seat. To limit who may set an app to Guests, add the 'Restrict guest app access' rule to a protection ruleset.",
		keywords: 'jwt jwks'
	},

	encryption_key: { section: 'encryption', label: 'Workspace encryption key', keywords: 'salt' }
} as const satisfies Record<string, SettingText>

export type WorkspaceSettingKey = keyof typeof WORKSPACE_SETTINGS

export function workspaceSetting(key: WorkspaceSettingKey): SettingText {
	return WORKSPACE_SETTINGS[key]
}

/** Spread on a `SettingCard`. */
export function settingCardProps(key: WorkspaceSettingKey) {
	const s: SettingText = WORKSPACE_SETTINGS[key]
	return { settingKey: key, label: s.label, description: s.description, tooltip: s.tooltip }
}

/** For a `SettingCard` that draws its own label, such as a toggle's. */
export function settingKey(key: WorkspaceSettingKey): string {
	return key
}

/** Spread on an element that renders a setting outside a `SettingCard`. */
export function settingAnchor(key: WorkspaceSettingKey) {
	return { 'data-setting-key': key }
}

/** Spread on a `SettingsPageHeader`. */
export function sectionHeaderProps(section: WorkspaceSectionId) {
	const { title, description, link } = WORKSPACE_SECTION_HEADERS[section]
	return { title, description, link }
}

const stripHtml = (s: string | undefined) => s?.replace(/<[^>]*>/g, '') ?? ''

/** The search items for the sections in `groups`, then for their settings. Settings of a section
 * absent from `groups` (hidden on this instance) are left out. */
export function buildWorkspaceSearchableItems(
	groups: { title?: string; items: Pick<WorkspaceSettingsSection, 'id' | 'label'>[] }[],
	context: { eeFork: boolean }
): SearchableSettingItem[] {
	const sectionLabels = new Map<string, string>()
	const items: SearchableSettingItem[] = []
	for (const group of groups) {
		for (const section of group.items) {
			const header = WORKSPACE_SECTION_HEADERS[section.id]
			sectionLabels.set(section.id, section.label)
			items.push({
				label: section.label,
				tabId: section.id,
				category: group.title ?? 'Workspace',
				description: [header.title, stripHtml(header.description), header.keywords].join(' ')
			})
		}
	}
	for (const [key, s] of Object.entries(WORKSPACE_SETTINGS) as [string, SettingText][]) {
		const category = sectionLabels.get(s.section)
		if (!category) continue
		if (s.onlyIn === 'ee_fork' && !context.eeFork) continue
		items.push({
			label: s.label,
			tabId: s.section,
			settingKey: s.anchor ?? key,
			category,
			description: [stripHtml(s.description), s.tooltip, s.keywords].join(' ')
		})
	}
	return items
}
