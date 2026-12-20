import { tick } from 'svelte'
import {
	describeTriggerSchedule,
	triggerDisplayNamesMap,
	triggerTypeToCaptureKind,
	type Trigger
} from '$lib/components/triggers/utils'
import type { TriggerContext } from '$lib/components/triggers'
import {
	FLOW_OVERVIEW_ID,
	type SelectIntentOptions,
	type SelectionManager
} from '$lib/components/graph/selectionUtils.svelte'

/** Opens one trigger in the panel. Flow details lists them all, so with none to open it opens
 *  Flow details: the triggers panel shows one trigger and has no list of its own. */
export async function openTrigger(
	select: (id: string, options: SelectIntentOptions) => void,
	{ triggersState }: Pick<TriggerContext, 'triggersState'>,
	index: number | undefined
): Promise<void> {
	if (index === undefined || index === -1) {
		select(FLOW_OVERVIEW_ID, { openPanel: true })
		return
	}
	select('Trigger', { openPanel: true })
	await tick()
	triggersState.selectedTriggerIndex = index
}

/** The trigger a click on how the flow starts opens: the one it names, when it names one. */
export function startTriggerIndex(triggers: Trigger[], deployed: boolean): number | undefined {
	const added = addedTriggers(triggers, deployed)
	return added.length === 1 ? triggers.indexOf(added[0]) : undefined
}

/** The trigger "Listen for an event" opens: the first one someone added that can receive an
 *  event, else the webhook every flow has. The CLI runs the flow directly, with nothing to receive. */
export function listenTriggerIndex(triggers: Trigger[]): number {
	const added = triggers.findIndex(
		(t) =>
			t.type !== 'webhook' &&
			t.type !== 'default_email' &&
			t.type !== 'cli' &&
			!!triggerTypeToCaptureKind(t.type)
	)
	return added !== -1 ? added : triggers.findIndex((t) => t.type === 'webhook')
}

/** Opens that trigger's test section, which starts listening as it opens. */
export async function listenForEvent(
	selectionManager: SelectionManager,
	{ triggersState, showCaptureHint }: TriggerContext
): Promise<void> {
	const index = listenTriggerIndex(triggersState.triggers)
	if (index === -1) return
	await openTrigger(
		(id, options) => selectionManager.selectId(id, options),
		{ triggersState },
		index
	)
	showCaptureHint.set(true)
}

// Trigger labels can contain full URLs or resource paths. The overview only needs the kind
// and, for schedules, the cadence. The trigger editor owns the configuration details.
function triggerSummary(trigger: Trigger): string {
	const kind = triggerDisplayNamesMap[trigger.type]
	const cadence = describeTriggerSchedule(trigger)
	if (trigger.isDraft || trigger.draftConfig) {
		const state = trigger.isDraft ? 'Draft' : 'Modified'
		return cadence ? `${state} · ${cadence}` : `${kind} (${state.toLowerCase()})`
	}
	if (trigger.type === 'schedule') {
		const { enabled } = trigger.lightConfig ?? {}
		if (enabled === false) return 'Schedule (disabled)'
		if (enabled && cadence) return cadence
	}
	return kind
}

/** The triggers someone added: every deployed flow can be run by webhook, by email and from the
 *  CLI, so those say nothing about this flow. */
export function addedTriggers(triggers: Trigger[], deployed: boolean): Trigger[] {
	return triggers.filter(
		(t) =>
			t.type !== 'webhook' &&
			t.type !== 'default_email' &&
			t.type !== 'cli' &&
			(deployed || t.draftConfig)
	)
}

// The start node sits in an editor where every step is a draft too, so it leaves a trigger's
// draft state, and a schedule's time zone, to its tooltip and the triggers panel.
function startSummary(trigger: Trigger): string {
	if (trigger.type !== 'schedule') return triggerDisplayNamesMap[trigger.type]
	const config = trigger.draftConfig ?? trigger.lightConfig
	if (!trigger.draftConfig && config?.enabled === false) return 'Schedule (disabled)'
	const cadence = describeTriggerSchedule(trigger)
	if (!cadence) return triggerDisplayNamesMap.schedule
	const zone = ` ${config?.timezone}`
	return cadence.endsWith(zone) ? cadence.slice(0, -zone.length) : cadence
}

/** How the flow starts, as its start node says it, and the same in full for its tooltip. Without
 *  a trigger of its own, it names the ways every flow starts: "Starts manually" read as if the
 *  flow had no trigger at all. */
export function startLabel(
	triggers: Trigger[],
	deployed: boolean
): { label: string; detail: string } {
	const added = addedTriggers(triggers, deployed)
	if (!added.length) {
		return {
			label: 'Manual, webhook or email',
			detail:
				'Runs from Windmill, from its webhook URL or from its email address. Add a trigger to run it on a schedule or on an event.'
		}
	}
	return {
		label: [...new Set(added.map(startSummary))].join(', '),
		detail: [...new Set(added.map(triggerSummary))].join(', ')
	}
}

export function flowTriggers(
	triggers: Trigger[],
	{ chat, deployed }: { chat: boolean; deployed: boolean }
): string {
	const labels = new Set(addedTriggers(triggers, deployed).map(triggerSummary))
	if (chat) labels.add(deployed ? 'Chat' : 'Chat (draft)')
	if (!deployed) return [...labels].join(', ') || 'Manual'
	if (triggers.some((t) => t.type === 'webhook')) labels.add('Webhook')
	if (!labels.has('Email') && triggers.some((t) => t.type === 'default_email')) {
		labels.add(labels.size ? 'email' : 'Email')
	}
	return [...labels].join(', ') || 'View triggers'
}
