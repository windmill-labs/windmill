import { formatCron } from '$lib/utils'

const DAY_NAMES = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']
const DAY_ALIASES: Record<string, number> = {
	SUN: 0,
	MON: 1,
	TUE: 2,
	WED: 3,
	THU: 4,
	FRI: 5,
	SAT: 6
}

const isNum = (f: string) => /^\d+$/.test(f)
const everyN = (f: string) => /^\*\/(\d+)$/.exec(f)?.[1]

function time(hour: string, minute: string): string {
	return `${Number(hour)}:${minute.padStart(2, '0')}`
}

function ordinal(n: number): string {
	const rest = n % 100
	if (rest >= 11 && rest <= 13) return `${n}th`
	return `${n}${['th', 'st', 'nd', 'rd'][n % 10] ?? 'th'}`
}

/** Days from Sunday = 0. v1 numbers weekdays 1-7 from Sunday; v2 0-6, with 7 as Sunday again. */
function dayNumber(token: string, v1: boolean): number | undefined {
	const t = token.toUpperCase()
	if (t in DAY_ALIASES) return DAY_ALIASES[t]
	if (!isNum(t)) return undefined
	const n = v1 ? Number(t) - 1 : Number(t)
	return n >= 0 && n <= (v1 ? 6 : 7) ? n : undefined
}

/** `1-5`, `MON-FRI`, `1,3,5`, `6` → sorted day numbers; undefined for anything else. */
function days(field: string, v1: boolean): number[] | undefined {
	const out = new Set<number>()
	for (const part of field.split(',')) {
		const [from, to] = part.split('-')
		const a = dayNumber(from, v1)
		if (a === undefined) return undefined
		if (to === undefined) {
			out.add(a % 7)
			continue
		}
		// v2 reads a closing SUN as 7, so SAT-SUN is the weekend and SUN-SUN the whole week.
		const b = !v1 && to.toUpperCase() === 'SUN' ? 7 : dayNumber(to, v1)
		if (b === undefined || b < a) return undefined
		for (let d = a; d <= b; d++) out.add(d % 7)
	}
	return [...out].sort()
}

function listDays(ds: number[]): string {
	if (ds.length === 7) return 'day'
	if (ds.join() === '1,2,3,4,5') return 'weekday'
	if (ds.join() === '0,6') return 'weekend day'
	const names = ds.map((d) => DAY_NAMES[d])
	return names.length === 1
		? names[0]
		: `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`
}

/**
 * A plain-English reading of a Windmill cron expression — "Every hour",
 * "Every day at 4:00", "Every Monday at 9:30" — or undefined when it is not one
 * of the common shapes, so the caller can show the expression itself.
 *
 * Windmill crons have six fields, seconds first; a five-field entry is padded
 * at the end the way the schedule editor saves it (`formatCron`).
 *
 * `cronVersion` decides which day a weekday number is. Undefined reads as v2: a
 * pipeline recording can lack the version, while a stored schedule without one is
 * v1 and its caller must say so.
 */
export function describeCron(cron: string, cronVersion: string | undefined): string | undefined {
	const fields = formatCron(cron.trim()).split(/\s+/)
	if (fields.length !== 6) return undefined
	const [sec, min, hour, dom, month, dow] = fields
	if (month !== '*') return undefined

	const anyDay = dom === '*' && (dow === '*' || dow === '?')
	if (anyDay && min === '*' && hour === '*') {
		if (sec === '*') return 'Every second'
		const n = everyN(sec)
		if (n) return `Every ${n} seconds`
	}
	if (sec !== '0') return undefined

	if (anyDay) {
		if (hour === '*') {
			if (min === '*') return 'Every minute'
			const n = everyN(min)
			if (n) return `Every ${n} minutes`
			if (min === '0') return 'Every hour'
			if (isNum(min)) return `Every hour at :${min.padStart(2, '0')}`
			return undefined
		}
		const n = everyN(hour)
		if (n && min === '0') return `Every ${n} hours`
		if (isNum(hour) && isNum(min)) return `Every day at ${time(hour, min)}`
		return undefined
	}

	if (!isNum(hour) || !isNum(min)) return undefined
	if (dom === '*') {
		const ds = days(dow, cronVersion === 'v1')
		return ds ? `Every ${listDays(ds)} at ${time(hour, min)}` : undefined
	}
	if (isNum(dom) && (dow === '*' || dow === '?')) {
		return `Every month on the ${ordinal(Number(dom))} at ${time(hour, min)}`
	}
	return undefined
}

function shortZone(timezone: string): string {
	try {
		return (
			new Intl.DateTimeFormat('en-US', { timeZone: timezone, timeZoneName: 'short' })
				.formatToParts(new Date())
				.find((p) => p.type === 'timeZoneName')?.value ?? timezone
		)
	} catch {
		return timezone
	}
}

/** `describeCron` of a schedule, naming its zone whenever the text states a
 * wall-clock time: "Every day at 12:00 UTC". */
export function describeSchedule(
	cron: string,
	cronVersion: string | undefined,
	timezone?: string
): string | undefined {
	const text = describeCron(cron, cronVersion)
	if (!text || !timezone || !/ at \d/.test(text)) return text
	return `${text} ${shortZone(timezone)}`
}
