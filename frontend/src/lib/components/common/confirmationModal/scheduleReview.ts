import {
	canPreserveOnBehalfOf,
	deployedPermissionedAs
} from '$lib/components/itemSettings/onBehalfOf'
import { inputFields, safeInputs, type InputSchema } from '$lib/components/runs/inputFields'
import { describeTriggerSchedule, type Trigger } from '$lib/components/triggers/utils'
import type { User } from '$lib/gen'

export function hasScheduleTiming(trigger: Trigger) {
	const { schedule, timezone } = trigger.draftConfig ?? {}
	return (
		typeof schedule === 'string' &&
		!!schedule.trim() &&
		typeof timezone === 'string' &&
		!!timezone.trim()
	)
}

export function scheduleTiming(trigger: Trigger) {
	const { schedule, timezone, paused_until } = trigger.draftConfig ?? {}
	if (!hasScheduleTiming(trigger)) return
	try {
		const format = new Intl.DateTimeFormat('en-GB', {
			timeZone: timezone,
			year: 'numeric',
			month: 'short',
			day: 'numeric',
			hour: '2-digit',
			minute: '2-digit',
			timeZoneName: 'short'
		})
		const pause = Date.parse(paused_until)
		const cadence = describeTriggerSchedule(trigger)
		const numericCron = /^[-\d*?,#LW/ ]{1,100}$/.test(schedule)
		return {
			cadence: cadence ?? `${numericCron ? schedule : 'Custom schedule'} · ${timezone}`,
			pausedUntil: pause > Date.now() ? format.format(pause) : undefined
		}
	} catch {
		return undefined
	}
}

export function scheduledInputs(args: Record<string, unknown> = {}, schema?: InputSchema) {
	const fields = inputFields(safeInputs(args, schema), schema)
	if (!fields.length) return 'No scheduled inputs set'

	// References survive password masking. Never echo strings, nested content or untyped values
	// on the deploy screen, even for a draft created outside the editor.
	const visible: string[] = []
	for (const { key, property, value } of fields) {
		const label = property?.title || key
		if (!property || !/^[\p{L}][\p{L}\d _()-]{0,39}$/u.test(label)) continue
		if (/pass|secret|token|credential|pin|key|otp|auth|code/i.test(key + ' ' + label)) continue
		if (
			(property.type === 'boolean' && typeof value === 'boolean') ||
			((property.type === 'number' || property.type === 'integer') && Number.isFinite(value))
		) {
			visible.push(`${label} = ${value}`)
			if (visible.length === 3) break
		}
	}
	const hidden = fields.length - visible.length
	if (hidden) visible.push(`${hidden} ${hidden === 1 ? 'value' : 'values'} hidden`)
	return 'Scheduled inputs · ' + visible.join(' · ')
}

export function scheduledRunAs(
	trigger: Trigger,
	user: Partial<User> | undefined,
	destination?: string,
	flowRunAs?: string,
	flowRunAsEmail?: string
) {
	if (!user) return
	const cfg = trigger.draftConfig
	const flowOverride = flowRunAs || flowRunAsEmail
	const scheduleUser = cfg?.preserve_permissioned_as ? cfg.permissioned_as : undefined
	const path = trigger.isPrimary ? destination : cfg?.path
	if (canPreserveOnBehalfOf(user)) {
		if (flowRunAsEmail && !flowRunAs) return 'Uses the flow’s run-as account'
		// New items can inherit a folder default that is absent from the draft.
		if (
			!flowOverride &&
			trigger.isDraft &&
			!scheduleUser &&
			typeof path === 'string' &&
			path.startsWith('f/')
		) {
			return 'Uses the folder’s default account if set, otherwise yours'
		}
	}

	const account = deployedPermissionedAs(user, flowOverride ? flowRunAs : scheduleUser)
	const match = typeof account === 'string' && account.match(/^([ug])\/([\p{L}\d._-]+)$/u)
	if (!match) return
	const [, kind, name] = match
	const who = kind === 'g' ? `group ${name}` : name === user.username ? `you (${name})` : name
	return `Runs as ${who} · Set by the ${flowOverride ? 'flow' : 'schedule'}`
}
