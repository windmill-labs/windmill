import {
	Webhook,
	Mail,
	Calendar,
	Route,
	Unplug,
	Database,
	Terminal,
	Timer,
	Zap,
	LayoutDashboard,
	MousePointerClick
} from 'lucide-svelte'
import KafkaIcon from '$lib/components/icons/KafkaIcon.svelte'
import { describeCron } from '$lib/utils/describeCron'
import NatsIcon from '$lib/components/icons/NatsIcon.svelte'
import MqttIcon from '$lib/components/icons/MqttIcon.svelte'
import AmqpIcon from '$lib/components/icons/AmqpIcon.svelte'
import AwsIcon from '$lib/components/icons/AwsIcon.svelte'
import GoogleCloudIcon from '$lib/components/icons/GoogleCloudIcon.svelte'
import AzureIcon from '$lib/components/icons/AzureIcon.svelte'
import KafkaMonoIcon from '$lib/components/icons/triggers/KafkaIcon.svelte'
import NatsMonoIcon from '$lib/components/icons/triggers/NatsIcon.svelte'
import MqttMonoIcon from '$lib/components/icons/triggers/MqttIcon.svelte'
import AmqpMonoIcon from '$lib/components/icons/triggers/AmqpIcon.svelte'
import AwsMonoIcon from '$lib/components/icons/triggers/AwsIcon.svelte'
import GoogleCloudMonoIcon from '$lib/components/icons/triggers/GoogleCloudIcon.svelte'
import AzureMonoIcon from '$lib/components/icons/triggers/AzureIcon.svelte'
import NextcloudMonoIcon from '$lib/components/icons/triggers/NextcloudIcon.svelte'
import GoogleMonoIcon from '$lib/components/icons/triggers/GoogleIcon.svelte'
import GithubMonoIcon from '$lib/components/icons/triggers/GithubIcon.svelte'
import type {
	CaptureTriggerKind,
	Flow,
	JobTriggerKind,
	NewScript,
	TriggersCount
} from '$lib/gen/types.gen'
import type { Writable } from 'svelte/store'
import SchedulePollIcon from '../icons/SchedulePollIcon.svelte'
import type { TriggerKind } from '../triggers'
import { saveScheduleFromCfg } from '$lib/components/flows/scheduleUtils'
import { saveHttpRouteFromCfg } from './http/utils'
import { saveWebsocketTriggerFromCfg } from './websocket/utils'
import { savePostgresTriggerFromCfg } from './postgres/utils'
import { saveKafkaTriggerFromCfg } from './kafka/utils'
import { saveSqsTriggerFromCfg } from './sqs/utils'
import { saveNatsTriggerFromCfg } from './nats/utils'
import { saveMqttTriggerFromCfg } from './mqtt/utils'
import { saveAmqpTriggerFromCfg } from './amqp/utils'
import { saveGcpTriggerFromCfg } from './gcp/utils'
import { saveAzureTriggerFromCfg } from './azure/utils'
import type { Triggers } from './triggers.svelte'
import { emptyString } from '$lib/utils'
import { saveEmailTriggerFromCfg } from './email/utils'
import NextcloudIcon from '$lib/components/icons/NextcloudIcon.svelte'
import GoogleIcon from '$lib/components/icons/GoogleIcon.svelte'
import GithubIcon from '$lib/components/icons/GithubIcon.svelte'
import { NATIVE_TRIGGER_SERVICES, saveNativeTriggerFromCfg } from './native/utils'

export const CLOUD_DISABLED_TRIGGER_TYPES = [
	'nats',
	'kafka',
	'sqs',
	'mqtt',
	'amqp',
	'gcp',
	'azure',
	'websocket',
	'postgres'
]

export type TriggerType =
	| 'webhook'
	| 'default_email'
	| 'email'
	| 'schedule'
	| 'http'
	| 'websocket'
	| 'postgres'
	| 'kafka'
	| 'nats'
	| 'mqtt'
	| 'amqp'
	| 'sqs'
	| 'gcp'
	| 'azure'
	| 'email'
	| 'poll'
	| 'cli'
	| 'nextcloud'
	| 'google'
	| 'github'

export const jobTriggerKinds: JobTriggerKind[] = [
	'webhook',
	'default_email',
	'http',
	'websocket',
	'kafka',
	'email',
	'nats',
	'mqtt',
	'amqp',
	'sqs',
	'postgres',
	'schedule',
	'gcp',
	'azure',
	'google',
	'github',
	'asset',
	'freshness',
	'app',
	'ui'
]

export type Trigger = {
	type: TriggerType
	path?: string
	isDraft?: boolean
	hasDraft?: boolean
	isPrimary?: boolean
	id?: string
	draftConfig?: Record<string, any>
	captureConfig?: Record<string, any>
	extra?: Record<string, any>
	lightConfig?: Record<string, any>
}

// A deployed trigger has its own draft. Copying that edit into the runnable
// would let a later deploy revive a discarded change. Native triggers have no
// standalone draft editor, so their changes stay with the runnable.
export function standaloneTriggerDraftKind(trigger: Trigger) {
	if (trigger.isDraft || trigger.type in NATIVE_TRIGGER_SERVICES) return
	return `trigger_${trigger.type}` as const
}

export function runnableTriggerDrafts(triggers?: Trigger[] | null): Trigger[] {
	return (triggers ?? []).filter(
		(trigger) => trigger?.draftConfig && !standaloneTriggerDraftKind(trigger)
	)
}

// Map of trigger kinds to icons
export const triggerIconMap = {
	webhook: Webhook,
	email: Mail,
	default_email: Mail,
	schedule: Calendar,
	http: Route,
	websocket: Unplug,
	postgres: Database,
	kafka: KafkaIcon,
	nats: NatsIcon,
	mqtt: MqttIcon,
	amqp: AmqpIcon,
	sqs: AwsIcon,
	gcp: GoogleCloudIcon,
	azure: AzureIcon,
	primary_schedule: Calendar,
	poll: SchedulePollIcon,
	cli: Terminal,
	nextcloud: NextcloudIcon,
	google: GoogleIcon,
	github: GithubIcon,
	// Job-attribution-only kinds (no trigger CRUD page): the pipeline asset cascade,
	// the freshness watchdog and app-component runs. Needed so the Runs filter and job
	// detail render these trigger kinds instead of a blank label / no icon. `ui` is
	// mapped ahead of the backend stamping it, so the day it does nothing renders blank.
	asset: Zap,
	freshness: Timer,
	app: LayoutDashboard,
	ui: MousePointerClick
}

/**
 * Same map with the desaturated variants swapped in, for dropdowns and the sidebar --
 * dense lists where a brand mark sits next to lucide glyphs and a coloured one reads as
 * a different kind of thing. Everything else (tables, panels, job detail, the flow-graph
 * badge itself) uses triggerIconMap. See icons/index.ts for the rule.
 */
export const triggerIconMapMono = {
	...triggerIconMap,
	kafka: KafkaMonoIcon,
	nats: NatsMonoIcon,
	mqtt: MqttMonoIcon,
	amqp: AmqpMonoIcon,
	sqs: AwsMonoIcon,
	gcp: GoogleCloudMonoIcon,
	azure: AzureMonoIcon,
	nextcloud: NextcloudMonoIcon,
	google: GoogleMonoIcon,
	github: GithubMonoIcon
}

export const triggerDisplayNamesMap = {
	schedule: 'Schedule',
	http: 'HTTP',
	websocket: 'WebSocket',
	postgres: 'Postgres',
	kafka: 'Kafka',
	nats: 'NATS',
	mqtt: 'MQTT',
	amqp: 'AMQP',
	sqs: 'SQS',
	gcp: 'GCP Pub/Sub',
	azure: 'Azure Event Grid',
	email: 'Email',
	poll: 'Scheduled Poll',
	webhook: 'Webhook',
	default_email: 'Default Email',
	cli: 'CLI',
	nextcloud: 'Nextcloud',
	google: 'Google',
	github: 'GitHub',
	asset: 'Asset cascade',
	freshness: 'Freshness',
	app: 'App',
	ui: 'UI'
	// `asset` / `freshness` / `app` / `ui` are job-attribution-only (JobTriggerKind,
	// not TriggerType) — hence the union in the satisfies below.
} as const satisfies Record<TriggerType | 'asset' | 'freshness' | 'app' | 'ui', string>

/** What the triggers panel calls each kind: in its list, its add menu and its breadcrumb. */
export const triggerKindLabels: Record<TriggerType, string> = {
	webhook: 'Webhook',
	default_email: 'Email',
	cli: 'CLI',
	schedule: 'Schedule',
	poll: 'Scheduled poll',
	http: 'HTTP route',
	email: 'Custom email address',
	websocket: 'WebSocket',
	postgres: 'Postgres',
	kafka: 'Kafka',
	nats: 'NATS',
	mqtt: 'MQTT',
	amqp: 'AMQP',
	sqs: 'SQS',
	gcp: 'GCP Pub/Sub',
	azure: 'Azure Event Grid',
	nextcloud: 'Nextcloud',
	google: 'Google',
	github: 'GitHub'
}

/**
 * Converts a TriggerType to a CaptureTriggerKind when a mapping exists
 * @param triggerType The trigger type to convert
 * @returns The corresponding CaptureTriggerKind or undefined if no mapping exists
 */
export function triggerTypeToCaptureKind(triggerType: TriggerType): CaptureTriggerKind | undefined {
	// Define types that can be mapped to CaptureTriggerKind
	const capturableTriggerTypes: TriggerType[] = [
		'webhook',
		'email',
		'default_email',
		'http',
		'websocket',
		'postgres',
		'kafka',
		'nats',
		'mqtt',
		'amqp',
		'sqs',
		'gcp',
		'azure',
		'cli'
	]

	if (capturableTriggerTypes.includes(triggerType)) {
		return triggerType as CaptureTriggerKind
	}

	return undefined
}

export function updateTriggersCount(
	triggersCountStore: Writable<TriggersCount | undefined>,
	type: TriggerType,
	action: 'add' | 'remove',
	primaryCfg?: Record<string, any>,
	isPrimary?: boolean
) {
	// Map trigger types to their corresponding count property names
	const countPropertyMap: Record<TriggerType, string | undefined> = {
		webhook: undefined,
		default_email: undefined,
		schedule: 'schedule_count',
		http: 'http_routes_count',
		websocket: 'websocket_count',
		postgres: 'postgres_count',
		kafka: 'kafka_count',
		nats: 'nats_count',
		mqtt: 'mqtt_count',
		amqp: 'amqp_count',
		sqs: 'sqs_count',
		gcp: 'gcp_count',
		azure: 'azure_count',
		email: 'email_count',
		poll: undefined,
		cli: undefined,
		nextcloud: 'nextcloud_count',
		google: 'google_count',
		github: 'github_count'
	}

	const countProperty = countPropertyMap[type]

	triggersCountStore.update((triggersCount) => {
		// Handle special case for schedule
		if (type === 'schedule') {
			if (action === 'add' && primaryCfg) {
				return {
					...(triggersCount ?? {}),
					schedule_count: (triggersCount?.schedule_count ?? 0) + 1,
					primary_schedule: primaryCfg?.schedule
				}
			} else if (action === 'remove') {
				return {
					...(triggersCount ?? {}),
					schedule_count: (triggersCount?.schedule_count ?? 1) - 1,
					primary_schedule: isPrimary ? undefined : triggersCount?.primary_schedule
				}
			}
		}

		// Handle standard count updates
		if (countProperty && action === 'add') {
			return {
				...(triggersCount ?? {}),
				[countProperty]: (triggersCount?.[countProperty] ?? 0) + 1
			}
		} else if (countProperty && action === 'remove') {
			return {
				...(triggersCount ?? {}),
				[countProperty]: (triggersCount?.[countProperty] ?? 1) - 1
			}
		}

		return triggersCount
	})
}

// TODO: Remove this once we've migrated all the trigger kinds to the new TriggerType enum
export function triggerKindToTriggerType(kind: TriggerKind): TriggerType | undefined {
	switch (kind) {
		case 'webhooks':
			return 'webhook'
		case 'emails':
			return 'email'
		case 'default_emails':
			return 'default_email'
		case 'schedules':
			return 'schedule'
		case 'routes':
			return 'http'
		case 'websockets':
			return 'websocket'
		case 'postgres':
			return 'postgres'
		case 'kafka':
			return 'kafka'
		case 'nats':
			return 'nats'
		case 'mqtt':
			return 'mqtt'
		case 'amqp':
			return 'amqp'
		case 'sqs':
			return 'sqs'
		case 'gcp':
			return 'gcp'
		case 'azure':
			return 'azure'
		case 'scheduledPoll':
			return 'poll'
		default:
			throw new Error(`Unknown TriggerKind: ${kind}`)
	}
}

export async function deployTriggers(
	triggersToDeploy: Trigger[],
	workspaceId: string | undefined,
	isAdmin: boolean,
	usedTriggerKinds: Writable<string[]>,
	destination: string
): Promise<Trigger[]> {
	if (!workspaceId) return triggersToDeploy

	type Save = (trigger: Trigger) => Promise<boolean | string | null>
	const triggerSaveFunctions: Record<TriggerType, Save | undefined> = {
		webhook: undefined,
		default_email: undefined,
		schedule: (trigger: Trigger) =>
			saveScheduleFromCfg(trigger.draftConfig ?? {}, !trigger.isDraft, workspaceId),
		http: (trigger: Trigger) =>
			saveHttpRouteFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				isAdmin,
				usedTriggerKinds
			),
		websocket: (trigger: Trigger) =>
			saveWebsocketTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		postgres: (trigger: Trigger) =>
			savePostgresTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		kafka: (trigger: Trigger) =>
			saveKafkaTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		nats: (trigger: Trigger) =>
			saveNatsTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		mqtt: (trigger: Trigger) =>
			saveMqttTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		amqp: (trigger: Trigger) =>
			saveAmqpTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		sqs: (trigger: Trigger) =>
			saveSqsTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		gcp: (trigger: Trigger) =>
			saveGcpTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		azure: (trigger: Trigger) =>
			saveAzureTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		email: (trigger: Trigger) =>
			saveEmailTriggerFromCfg(
				trigger.path ?? trigger.draftConfig?.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				isAdmin,
				usedTriggerKinds
			),
		poll: undefined,
		cli: undefined,
		nextcloud: (trigger: Trigger) =>
			saveNativeTriggerFromCfg(
				'nextcloud',
				trigger.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		google: (trigger: Trigger) =>
			saveNativeTriggerFromCfg(
				'google',
				trigger.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			),
		github: (trigger: Trigger) =>
			saveNativeTriggerFromCfg(
				'github',
				trigger.path ?? '',
				trigger.draftConfig ?? {},
				!trigger.isDraft,
				workspaceId,
				usedTriggerKinds
			)
	}

	const triggers = triggersToDeploy.map((trigger) => ({
		...trigger,
		draftConfig: {
			...trigger.draftConfig,
			script_path: destination,
			...(trigger.type === 'schedule' && trigger.isPrimary ? { path: destination } : {})
		}
	}))
	// Most savers resolve to false on failure, native trigger saves to null.
	// Wait for every result so a retry never includes an already-created trigger.
	const results = await Promise.allSettled(
		triggers.map(async (trigger) => triggerSaveFunctions[trigger.type]?.(trigger))
	)
	return triggers.filter((_, i) => {
		const result = results[i]
		return result.status === 'rejected' || !result.value
	})
}

export function handleSelectTriggerFromKind(
	triggersState: Triggers,
	triggersCountStore: Writable<TriggersCount | undefined>,
	initialPath: string | undefined,
	triggerKind: TriggerKind
) {
	const triggerType = triggerKindToTriggerType(triggerKind)

	if (!triggerType) {
		return
	}

	const existingTriggerIndex = triggersState.triggers.findIndex(
		(trigger) => trigger.type === triggerType
	)

	if (existingTriggerIndex !== -1) {
		triggersState.selectedTriggerIndex = existingTriggerIndex
	} else {
		const newTrigger = triggersState.addDraftTrigger(
			triggersCountStore,
			triggerType,
			triggerType === 'schedule' ? initialPath : undefined
		)
		triggersState.selectedTriggerIndex = newTrigger
	}
}

export function handleConfigChange(
	nCfg: Record<string, any>,
	initialConfig: Record<string, any> | undefined,
	saveDisabled: boolean,
	edit: boolean,
	onConfigChange?: (cfg: Record<string, any>, saveDisabled: boolean, updated: boolean) => void
) {
	let updated = false
	if (!edit || !initialConfig) {
		updated = true
	} else {
		// We ignore changes to enabled
		let newCfg = { ...nCfg }
		if ('enabled' in newCfg) {
			delete newCfg.enabled
		}
		let initialCfg = { ...initialConfig }
		if ('enabled' in initialCfg) {
			delete initialCfg.enabled
		}
		if (JSON.stringify(newCfg) !== JSON.stringify(initialCfg)) {
			updated = true
		}
	}

	onConfigChange?.(nCfg, saveDisabled, updated)
}

export function getLightConfig(
	triggerType: TriggerType,
	trigger: Record<string, any>
): Record<string, any> | undefined {
	if (triggerType === 'schedule') {
		return {
			schedule: trigger.schedule,
			cron_version: trigger.cron_version,
			enabled: trigger.enabled,
			timezone: trigger.timezone,
			summary: trigger.summary
		}
	} else if (triggerType === 'http') {
		return { route_path: trigger.route_path, http_method: trigger.http_method }
	} else if (triggerType === 'websocket') {
		return { url: trigger.url }
	} else if (triggerType === 'postgres') {
		return { postgres_resource_path: trigger.postgres_resource_path }
	} else if (triggerType === 'kafka') {
		return { kafka_resource_path: trigger.kafka_resource_path, topics: trigger.topics }
	} else if (triggerType === 'nats') {
		return { nats_resource_path: trigger.nats_resource_path, subjects: trigger.subjects }
	} else if (triggerType === 'mqtt') {
		return {
			mqtt_resource_path: trigger.mqtt_resource_path,
			subscribe_topics: trigger.subscribe_topics
		}
	} else if (triggerType === 'sqs') {
		return { queue_url: trigger.queue_url }
	} else if (triggerType === 'gcp') {
		return { gcp_resource_path: trigger.gcp_resource_path, topic: trigger.topic }
	} else if (triggerType === 'azure') {
		return {
			azure_resource_path: trigger.azure_resource_path,
			azure_mode: trigger.azure_mode,
			scope_resource_id: trigger.scope_resource_id,
			topic_name: trigger.topic_name
		}
	} else if (triggerType === 'email') {
		return { local_part: trigger.local_part }
	} else if (triggerType === 'nextcloud') {
		return { event: trigger.service_config?.event ?? trigger.event, summary: trigger.summary }
	} else if (triggerType === 'google') {
		return {
			trigger_type: trigger.service_config?.triggerType ?? trigger.trigger_type,
			resource_id: trigger.service_config?.resourceId ?? trigger.resource_id,
			resource_name: trigger.service_config?.resourceName ?? trigger.resource_name,
			calendar_id: trigger.service_config?.calendarId ?? trigger.calendar_id,
			calendar_name: trigger.service_config?.calendarName ?? trigger.calendar_name,
			summary: trigger.summary
		}
	} else if (triggerType === 'github') {
		return {
			owner: trigger.service_config?.owner ?? trigger.owner,
			repo: trigger.service_config?.repo ?? trigger.repo,
			events: trigger.service_config?.events ?? trigger.events,
			summary: trigger.summary
		}
	} else {
		return undefined
	}
}

export function describeTriggerSchedule(trigger: Trigger): string | undefined {
	if (trigger.type !== 'schedule') return
	const { schedule, timezone, cron_version } = trigger.draftConfig ?? trigger.lightConfig ?? {}
	if (typeof schedule !== 'string' || typeof timezone !== 'string') return
	// Numeric weekdays start at 1 on Sunday in legacy cron and at 0 in v2.
	const weekday = schedule.trim().split(/\s+/)[5]
	if (cron_version !== 'v2' && weekday && /\d/.test(weekday)) return
	const cadence = describeCron(schedule)
	if (!cadence) return
	return / at \d/.test(cadence) ? `${cadence} ${timezone}` : cadence
}

export function getTriggerLabel(trigger: Trigger): string {
	const { type, isDraft, draftConfig, lightConfig, path } = trigger
	const config = draftConfig ?? lightConfig

	if (type === 'webhook') {
		return 'Webhook'
	} else if (type === 'default_email') {
		return 'Email'
	} else if (type === 'cli') {
		return 'CLI'
	} else if (type === 'http' && !emptyString(config?.route_path)) {
		return `${(draftConfig?.http_method ?? lightConfig?.http_method ?? 'post').toUpperCase()} ${draftConfig?.route_path ?? lightConfig?.route_path}`
	} else if (type === 'schedule' && config?.summary) {
		return `${config?.summary}`
	} else if (type === 'schedule' && isDraft && trigger.isPrimary) {
		return 'Schedule'
	} else if (type === 'kafka' && config?.topics && config?.kafka_resource_path) {
		return `${config?.kafka_resource_path} - ${config?.topics.join(', ')}`
	} else if (type === 'nats' && config?.subjects && config?.nats_resource_path) {
		return `${config?.nats_resource_path} - ${config?.subjects.join(', ')}`
	} else if (type === 'mqtt' && config?.subscribe_topics && config?.mqtt_resource_path) {
		const topics = config?.subscribe_topics.map((topic: any) => topic.topic).join(', ')
		return `${config?.mqtt_resource_path} - ${topics}`
	} else if (type === 'sqs' && config?.queue_url) {
		return `${config?.queue_url}`
	} else if (type === 'gcp' && config?.gcp_resource_path && config?.topic) {
		return `${config?.gcp_resource_path} - ${config?.topic}`
	} else if (type === 'websocket' && config?.url) {
		return `${config?.url}`
	} else if (type === 'email' && config?.local_part) {
		return `${config?.local_part}`
	} else if (type === 'nextcloud' && config?.summary) {
		return `${config.summary}`
	} else if (type === 'nextcloud' && path) {
		return `${path}`
	} else if (type === 'google' && config?.summary) {
		return `${config.summary}`
	} else if (type === 'google' && path) {
		const triggerType = config?.trigger_type ?? config?.triggerType
		if (triggerType === 'calendar') {
			const name = config?.resource_name ?? config?.calendar_id ?? ''
			return `Calendar: ${name || path}`
		} else {
			const name = config?.resource_name ?? ''
			return name ? `Drive: ${name}` : config?.resource_id ? `Drive: ${path}` : `Drive: All changes`
		}
	} else if (type === 'github' && config?.summary) {
		return `${config.summary}`
	} else if (type === 'github' && config?.owner && config?.repo) {
		return `${config.owner}/${config.repo}`
	} else if (isDraft && draftConfig?.path) {
		return `${draftConfig?.path}`
	} else if (isDraft) {
		return `New ${type.replace(/s$/, '')} trigger`
	} else {
		return path ?? ''
	}
}

/**
 * What sets a trigger apart from the others of its kind: a schedule's cadence, a route, a topic.
 * Undefined for the kinds every runnable has, and for a draft not set up yet, whose only name is
 * the path the editor generated for it.
 */
export function describeTrigger(trigger: Trigger): string | undefined {
	const config = trigger.draftConfig ?? trigger.lightConfig ?? {}
	if (['webhook', 'default_email', 'cli', 'poll'].includes(trigger.type)) return undefined
	if (trigger.type === 'schedule') {
		const cadence = describeTriggerSchedule(trigger) ?? config.schedule
		const text = [config.summary, cadence].filter(Boolean).join(' · ')
		const disabled = !trigger.isDraft && !trigger.draftConfig && config.enabled === false
		return disabled ? ['Disabled', text].filter(Boolean).join(' · ') : text || undefined
	}
	const label = getTriggerLabel(trigger)
	const unnamed = `New ${trigger.type.replace(/s$/, '')} trigger`
	if (trigger.isDraft && (label === config.path || label === unnamed)) return undefined
	return label || undefined
}

export function sortTriggers(triggers: Trigger[]): Trigger[] {
	const triggerTypeOrder = [
		'webhook',
		'cli',
		'default_email',
		'poll',
		'schedule',
		'http',
		'websocket',
		'postgres',
		'kafka',
		'nats',
		'mqtt',
		'sqs',
		'gcp',
		'azure',
		'email',
		'nextcloud',
		'google',
		'github'
	]

	return triggers.sort((a, b) => {
		// Draft triggers always come last
		if (a.isDraft && !b.isDraft) return 1
		if (!a.isDraft && b.isDraft) return -1

		// If both are drafts or both are not drafts, sort by type order
		if (a.isDraft === b.isDraft) {
			const aIndex = triggerTypeOrder.indexOf(a.type)
			const bIndex = triggerTypeOrder.indexOf(b.type)

			// If both types are in the order array, sort by their position
			if (aIndex >= 0 && bIndex >= 0) {
				return aIndex - bIndex
			}

			// If only one type is in the order array, it comes first
			if (aIndex >= 0) return -1
			if (bIndex >= 0) return 1

			// If neither type is in the order array, maintain original order
			return 0
		}

		return 0
	})
}

export type FlowWithDraftAndDraftTriggers = Flow
export type NewScriptWithDraftAndDraftTriggers = NewScript & { hash?: string }
