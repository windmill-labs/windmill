import type { SchemaProperty } from '$lib/common'
import type { InputCat } from '$lib/utils'
import { randomUUID } from '$lib/utils/uuid'

const EMAIL_PATTERN = '^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\\.[a-zA-Z]{2,}$'
const IPV4_PATTERN =
	'^((25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\\.){3}(25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)$'
const UUID_PATTERN = '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
const IPV6_PATTERN =
	'^(([0-9a-fA-F]{1,4}:){7,7}[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,7}:|([0-9a-fA-F]{1,4}:){1,6}:[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,5}(:[0-9a-fA-F]{1,4}){1,2}|([0-9a-fA-F]{1,4}:){1,4}(:[0-9a-fA-F]{1,4}){1,3}|([0-9a-fA-F]{1,4}:){1,3}(:[0-9a-fA-F]{1,4}){1,4}|([0-9a-fA-F]{1,4}:){1,2}(:[0-9a-fA-F]{1,4}){1,5}|[0-9a-fA-F]{1,4}:((:[0-9a-fA-F]{1,4}){1,6})|:((:[0-9a-fA-F]{1,4}){1,7}|:)|fe80:(:[0-9a-fA-F]{0,4}){0,4}%[0-9a-zA-Z]{1,}|::(ffff(:0{1,4}){0,1}:){0,1}((25[0-5]|(2[0-4]|1{0,1}[0-9]){0,1}[0-9])\\.){3,3}(25[0-5]|(2[0-4]|1{0,1}[0-9]){0,1}[0-9])|([0-9a-fA-F]{1,4}:){1,4}:((25[0-5]|(2[0-4]|1{0,1}[0-9]){0,1}[0-9])\\.){3,3}(25[0-5]|(2[0-4]|1{0,1}[0-9]){0,1}[0-9]))$'

function testRegex(pattern: string, value: any): boolean {
	try {
		const regex = new RegExp(pattern)
		return regex.test(value)
	} catch (err) {
		return false
	}
}

type InputRules = Partial<SchemaProperty> & { nonEmpty?: boolean }

// The test button also needs the values the form would supply before it has mounted.
export function implicitInputValue(
	category: string | undefined,
	required: boolean,
	property: InputRules
) {
	switch (category) {
		case 'string':
			if (property.nullable) return null
			return property.format === 'uuid' && property['x-auto-generate'] ? randomUUID() : ''
		case 'enum': {
			const first = required ? property.enum?.[0] : undefined
			return typeof first === 'string' ? first : first?.value
		}
		case 'boolean':
			return false
		case 'list':
			return property.nullable ? null : []
	}
}

export function inputError(
	value: any,
	category: InputCat,
	required: boolean,
	property: InputRules
): string {
	if (value == null || value === '') {
		return required && !property.nullable && category !== 'object' ? 'Required' : ''
	}
	// References resolve at runtime, so the literal path needn't match a format or pattern.
	if (typeof value === 'string' && /^\$(var|res|jsonvar):/.test(value)) return ''
	if (category === 'list') {
		if (!Array.isArray(value)) return 'Expected an array, got ' + typeof value + ' instead'
		if (required && property.nonEmpty && !value.length) return 'Required'
	}
	if (category === 'number' && typeof value === 'number') {
		if (typeof property.min === 'number' && value < property.min)
			return `Should be greater than or equal to ${property.min}`
		if (typeof property.max === 'number' && value > property.max)
			return `Should be less than or equal to ${property.max}`
		return ''
	}
	const { type, format, pattern, customErrorMessage } = property
	if (type === 'string') {
		if (format === 'email' && !testRegex(EMAIL_PATTERN, value)) return 'Invalid email address'
		if (format === 'ipv4' && !testRegex(IPV4_PATTERN, value)) return 'Invalid IPv4 address'
		if (format === 'ipv6' && !testRegex(IPV6_PATTERN, value)) return 'Invalid IPv6 address'
		if (format === 'uuid' && !testRegex(UUID_PATTERN, value)) return 'Invalid UUID'
	}
	if (pattern && !testRegex(pattern, value)) {
		return (
			customErrorMessage ||
			(format === 'email' ? 'Invalid email address' : `Should match ${pattern}`)
		)
	}
	return ''
}
