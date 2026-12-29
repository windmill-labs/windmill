export type TimezoneMode = 'naive' | 'local'

/** A date, or a date-time, carrying neither `Z` nor an offset */
export function isZoneless(value: string): boolean {
	return /^\d{4}-\d{2}-\d{2}([T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?)?$/.test(value)
}

/** A naive value's digits are its time: `Date` would read a zone-less date-time as local time */
export function parseDateTime(value: string, timezone: TimezoneMode): Date {
	// A date alone is already read as UTC midnight
	const localToDate = isZoneless(value) && value.length > 'yyyy-mm-dd'.length
	return new Date(timezone === 'naive' && localToDate ? value.replace(' ', 'T') + 'Z' : value)
}

/** The digits the date and time inputs show for a value, or undefined if it is not a date */
export function toDateAndTime(
	value: string,
	timezone: TimezoneMode
): { date: string; time: string } | undefined {
	const naive = timezone === 'naive' || isZoneless(value)
	const d = parseDateTime(value, naive ? 'naive' : 'local')
	if (isNaN(d.getTime())) return undefined

	const pad = (n: number) => n.toString().padStart(2, '0')
	const [year, month, day, hours, minutes] = naive
		? [d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), d.getUTCHours(), d.getUTCMinutes()]
		: [d.getFullYear(), d.getMonth(), d.getDate(), d.getHours(), d.getMinutes()]
	return { date: `${year}-${pad(month + 1)}-${pad(day)}`, time: `${pad(hours)}:${pad(minutes)}` }
}

/** The value for edited inputs, spelled without a timezone when `zoneless` */
export function fromDateAndTime(
	date: string,
	time: string,
	timezone: TimezoneMode,
	zoneless: boolean
): string | undefined {
	const naive = timezone === 'naive' || zoneless
	const d = new Date(`${date}T${time}${naive ? 'Z' : ''}`)
	if (isNaN(d.getTime()) || d.getFullYear() < 1900) return undefined
	return formatDateTime(d, zoneless)
}

export function formatDateTime(d: Date, zoneless: boolean): string {
	const iso = d.toISOString()
	return zoneless ? iso.replace(/\.\d+Z$/, '') : iso
}
