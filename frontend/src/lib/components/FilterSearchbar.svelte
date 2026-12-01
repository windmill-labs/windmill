<script lang="ts" module>
	import { z } from 'zod'
	import { useSearchParams } from '$lib/svelte5UtilsKit.svelte'
	import { useHostedPage } from '$lib/components/hostedPage'
	import { formatDatePretty, parsePrettyDate, type IconType } from '$lib/utils'
	import { lazyModule } from '$lib/lazyModule.svelte'

	// Its date-fns would otherwise load with every list page that has a searchbar.
	const calendarModule = lazyModule(() => import('./common/InlineCalendarInput.svelte'))

	export type FilterSchemaRec = Record<string, FilterSchema>
	export type FilterSchema = (
		| {
				type: 'string' | 'number' | 'boolean'
				allowMultiple?: boolean
				format?: 'json'
				/** Boolean only: the value the filter holds while unset (defaults to false).
				 *  Selecting a filter whose default is false sets it to true immediately rather
				 *  than opening a true/false picker whose only useful choice is true. A default-true
				 *  boolean still opens the picker, since choosing false is the meaningful action. */
				default?: boolean
		  }
		| {
				type: 'date'
				mode?: 'single' | 'end' | 'start'
				otherField?: string // For range display
				allowMultiple?: undefined
		  }
		| {
				type: 'oneof'
				options: { value: string; label?: string; description?: string }[]
				allowCustomValue?: boolean
				allowNegative?: boolean
				allowMultiple?: boolean
		  }
	) & {
		label?: string
		description?: string
		icon?: IconType
		hidden?: boolean
	}
	export type FilterInstanceRec<T extends FilterSchemaRec> = {
		[K in keyof T]: FilterInstance<T[K]>
	}
	export type FilterInstance<T extends FilterSchema> = T extends { type: 'string' }
		? string
		: T extends { type: 'number' }
			? number
			: T extends { type: 'boolean' }
				? boolean
				: T extends { type: 'date' }
					? Date
					: T extends { type: 'oneof'; options: any; allowCustomValue?: infer A }
						? A extends true
							? string
							: T['options'] extends { value: string }[]
								? _NegativeFilterInstance<T>
								: never
						: never

	type _NegativeFilterInstance<T extends { options: { value: string }[] }> = T extends {
		allowNegative: true
	}
		? T['options'][number]['value'] | `!${T['options'][number]['value']}`
		: T['options'][number]['value']

	/**
	 * Whether any filter currently narrows the result set — for pages that fetch
	 * server-side and so can't tell an empty workspace from an over-narrow filter.
	 *
	 * `false` does not count: a boolean filter that is off narrows nothing, and
	 * treating it as active makes an empty workspace look filtered.
	 */
	export function hasActiveFilters(val: Record<string, unknown>): boolean {
		return Object.values(val).some((v) => v !== undefined && v !== null && v !== '' && v !== false)
	}

	/**
	 * Whether typed text names a filter: every word of the query must occur in its label or
	 * key, in any order, so "archive" and "archived only" both find "Only archived".
	 */
	export function filterMatchesQuery(key: string, filter: FilterSchema, query: string): boolean {
		const words = query.replace(/\\(.)/g, '$1').toLowerCase().split(/\s+/).filter(Boolean)
		const haystack = [filter.label, key, key.replaceAll('_', ' ')]
			.filter(Boolean)
			.join(' ')
			.toLowerCase()
		return words.every((w) => haystack.includes(w))
	}

	/**
	 * Converts a FilterSchemaRec to a Zod schema for validation
	 */
	export function filterSchemaRecToZodSchema<T extends FilterSchemaRec>(
		schemaRec: T
	): z.ZodObject<{
		[K in keyof T]: z.ZodType<FilterInstance<T[K]>>
	}> {
		const zodSchemaShape: Record<string, z.ZodType> = {}

		for (const [key, filterSchema] of Object.entries(schemaRec)) {
			let fieldSchema: z.ZodType

			if (filterSchema.type === 'string') {
				fieldSchema = z.string().nullable().default(null)
			} else if (filterSchema.type === 'number') {
				fieldSchema = z.number().nullable().default(null)
			} else if (filterSchema.type === 'boolean') {
				fieldSchema = z.boolean().nullable().default(null)
			} else if (filterSchema.type === 'date') {
				fieldSchema = z.string().nullable().default(null)
			} else if (filterSchema.type === 'oneof') {
				if (filterSchema.allowCustomValue) {
					// If custom values are allowed, accept any string
					fieldSchema = z.string().nullable().default(null)
				} else {
					// Extract the enum values from options
					const values = filterSchema.options.map((o) => o.value) as [string, ...string[]]
					fieldSchema = z.enum(values).nullable().default(null)
				}
			} else {
				// Fallback for unknown types
				fieldSchema = z.any().nullable().default(null)
			}

			zodSchemaShape[key] = fieldSchema
		}

		return z.object(zodSchemaShape) as any
	}

	/**
	 * Creates a URL-synced filter instance that automatically syncs with URL search parameters.
	 *
	 * `initial` supplies defaults for keys the URL doesn't carry (a route segment, a persisted
	 * toggle); the returned `seed` re-applies them after a navigation has rewritten the query.
	 */
	export function useUrlSyncedFilterInstance<T extends FilterSchemaRec>(
		schemaRec: T,
		initial?: Partial<FilterInstanceRec<T>>
	): {
		val: Partial<FilterInstanceRec<T>>
		seed: (values: Partial<FilterInstanceRec<T>>) => void
	} {
		// Build the Zod schema from the filter schema
		const zodSchema = filterSchemaRecToZodSchema(schemaRec)

		// Create URL-synced search params
		const urlFilter = useSearchParams(zodSchema) as Record<string, unknown>

		// A default has to arrive as a URL param: the URL→instance effect below drops whatever the
		// URL lacks, so a value written to the instance is undone on the next sync. Going through
		// urlFilter rather than straight to history keeps the search-param cells in step, so it
		// does not matter whether a popstate follows.
		const hosted = useHostedPage()
		function seed(values: Partial<FilterInstanceRec<T>>) {
			const sp = new URLSearchParams(hosted ? untrack(() => hosted.search) : window.location.search)
			for (const [key, value] of Object.entries(values) as [string, unknown][]) {
				if (value === undefined || value === null || sp.has(key)) continue
				urlFilter[key] = value instanceof Date ? value.toISOString() : value
			}
		}
		if (initial) seed(initial)

		// Create the filter instance object
		const filterInstance: { val: Partial<FilterInstanceRec<T>> } = $state({ val: {} })

		// Sync URL params to filter instance, reactively. Reading urlFilter[key] tracked
		// means browser Back/Forward — which mutates useSearchParams' cells on popstate —
		// flows into the instance (chips, kind toggle, results), not just the first render.
		// The write happens untracked so it can't self-trigger, and the equality check plus
		// the reverse effect's own guard keep the two directions from ping-ponging.
		for (const key of Object.keys(schemaRec)) {
			$effect(() => {
				let urlValue = urlFilter[key]
				if (schemaRec[key].type === 'date' && typeof urlValue === 'string') {
					const d = new Date(urlValue)
					urlValue = isNaN(d.getTime()) ? null : d
				}
				untrack(() => {
					const current = (filterInstance.val as any)[key]
					const same =
						urlValue instanceof Date && current instanceof Date
							? urlValue.getTime() === current.getTime()
							: current === (urlValue ?? undefined)
					if (same) return
					if (urlValue !== undefined && urlValue !== null) {
						;(filterInstance.val as any)[key] = urlValue
					} else if (current !== undefined) {
						// Key dropped from the URL (Back to a state without it): clear it so a
						// stale chip / filter doesn't linger against the navigated-to URL.
						delete (filterInstance.val as any)[key]
					}
				})
			})
		}

		// Sync filter instance changes back to URL params
		for (const key of Object.keys(schemaRec)) {
			$effect(() => {
				let filterValue = (filterInstance.val as any)[key]
				if (schemaRec[key].type === 'date' && filterValue instanceof Date) {
					// Convert Date to ISO string for URL
					filterValue = filterValue.toISOString()
				}
				if (untrack(() => urlFilter[key]) == filterValue) return // Avoid unnecessary updates
				if (filterValue !== undefined && filterValue !== null) {
					urlFilter[key] = filterValue
				} else {
					urlFilter[key] = null
				}
			})
		}

		return {
			get val() {
				return filterInstance.val
			},
			set val(v: Partial<FilterInstanceRec<T>>) {
				filterInstance.val = v
			},
			seed
		}
	}

	function filterToText<F extends FilterSchema>(filter: FilterInstance<F>, schema: F): string {
		if (schema.type === 'date') {
			const date =
				typeof filter === 'string'
					? new Date(filter)
					: typeof filter === 'number'
						? new Date(filter)
						: (filter as Date)
			return formatDatePretty(date)
		}
		return String(filter)
	}

	function textToFilter(text: string, schema: FilterSchema): FilterInstance<FilterSchema> | null {
		if (schema.type === 'string') return text
		if (schema.type === 'number') {
			const num = Number(text)
			return isNaN(num) ? null : (num as any)
		}
		if (schema.type === 'boolean') {
			if (text.toLowerCase() === 'true') return true as any
			if (text.toLowerCase() === 'false') return false as any
			return null
		}
		if (schema.type === 'date') {
			const date = parsePrettyDate(text)
			return date ? (date as any) : null
		}
		if (schema.type === 'oneof') {
			return text
		}
		return null
	}

	export type FilterValidationError = { fields: string[]; error: string }

	/**
	 * Validates a filter instance against its schema.
	 * Returns a list of validation errors, each with the affected fields and an error message.
	 */
	export function validateFilterInstance<T extends FilterSchemaRec>(
		schemaRec: T,
		instance: Partial<FilterInstanceRec<T>>
	): FilterValidationError[] {
		const errors: FilterValidationError[] = []

		for (const [key, rawValue] of Object.entries(instance)) {
			const schema = schemaRec[key]
			if (!schema) continue

			if (schema.type === 'date') {
				if (!rawValue || !((rawValue as any) instanceof Date) || isNaN(rawValue.getTime())) {
					errors.push({ fields: [key], error: `Invalid date format` })
				}
			} else if (schema.type === 'oneof') {
				const strValue = String(rawValue)
				const elements = schema.allowMultiple ? strValue.split(',') : [strValue]
				const validValues = schema.options.map((o) => o.value)

				if (schema.allowMultiple && schema.allowNegative) {
					const hasPositive = elements.some((v) => !v.startsWith('!'))
					const hasNegative = elements.some((v) => v.startsWith('!'))
					if (hasPositive && hasNegative) {
						errors.push({
							fields: [key],
							error: `Cannot mix positive and negative values`
						})
						continue
					}
				}

				if (!schema.allowCustomValue) {
					const invalid = elements
						.map((v) => v.replace(/^!/, ''))
						.filter((v) => !validValues.includes(v))
					if (invalid.length > 0) {
						errors.push({
							fields: [key],
							error: `Invalid value${invalid.length > 1 ? 's' : ''}: ${invalid.join(', ')}`
						})
					}
				}
			} else if (schema.type === 'string' && schema.format === 'json') {
				try {
					JSON.parse(String(rawValue))
				} catch (e) {
					errors.push({ fields: [key], error: `Invalid JSON format` })
				}
			}
		}

		return errors
	}
</script>

<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import {
		inputBaseClass,
		inputBorderClass,
		inputLeadingClasses,
		inputSizeClasses
	} from './text_input/TextInput.svelte'
	import { MinusIcon, SearchIcon } from 'lucide-svelte'
	import { assignObjInPlace, clone } from '$lib/utils'
	import GenericDropdown from './select/GenericDropdown.svelte'
	import TaggedTextInput from './TaggedTextInput.svelte'
	import { DebouncedTempValue, useTransformedSyncedValue } from '$lib/svelte5Utils.svelte'
	import { untrack } from 'svelte'
	import CloseButton from './common/CloseButton.svelte'
	import Popover from './meltComponents/Popover.svelte'
	import Button from './common/button/Button.svelte'
	import Badge from './common/badge/Badge.svelte'
	import { fromCalendarDate, toCalendarDate } from './common/calendarDate'
	import { ButtonType } from './common'

	type Props<SchemaT extends FilterSchemaRec> = {
		schema: SchemaT
		value: Partial<FilterInstanceRec<SchemaT>>
		presets?: { name: string; value: string }[]
		class?: string
		placeholder?: string
		autofocus?: boolean
		// Applied as the id of the underlying editable, so a parent can focus it or recognise its
		// key events by id (the searchbar is a contenteditable, not an <input>).
		inputId?: string
		// Free-text mode: while the input holds only free text (no specific filter tag is
		// being edited and no non-default filter is set), suppress the suggestions dropdown
		// so it behaves like a plain search box. This frees the arrow keys for the
		// surrounding UI (e.g. a results list). The dropdown returns the moment a specific
		// filter is present (e.g. `path: u/me/abc`).
		hideDropdownOnFreeText?: boolean
		// Notified whenever the dropdown's effective visibility changes
		onDropdownVisibleChange?: (visible: boolean) => void
		size?: 'sm' | 'md' | 'lg'
		// On the right the icon gives way to the clear button once there is text; on the left
		// it stays put.
		searchIconPosition?: 'left' | 'right'
		// Caps the suggestions dropdown, which otherwise matches the searchbar's width.
		dropdownMaxWidth?: number
		// Gap in px between the searchbar and the dropdown below it.
		dropdownOffsetY?: number
	}

	type SchemaT = FilterSchemaRec // TODO: Generic
	let {
		schema,
		value: valueInput = $bindable(),
		presets: _presets = [],
		class: className,
		placeholder = 'Filter...',
		autofocus,
		hideDropdownOnFreeText = false,
		onDropdownVisibleChange,
		inputId,
		size = 'md',
		searchIconPosition = 'right',
		dropdownMaxWidth,
		dropdownOffsetY = 0
	}: Props<SchemaT> = $props()

	let _value = new DebouncedTempValue(
		() => clone(valueInput),
		(v) => !errors.length && (valueInput = clone(v)),
		(t) => Object.entries(t)
	)
	let value = $derived(_value.current)
	let errors = $derived(validateFilterInstance(schema, value))

	let currentTag: keyof SchemaT | undefined = $state()
	let currentTextSegment = $state({ text: '', start: 0, end: 0 })
	let open = $state(false)

	// A specific filter is in play when a tag is being edited or any non-free-text filter
	// is set.
	let hasSpecificFilter = $derived(
		!!currentTag || Object.keys(value).some((k) => k !== '_default_')
	)
	// A plain search term is being typed (free text, no specific filter).
	let hasFreeText = $derived(!!String(value['_default_'] ?? '').trim())
	// Effective dropdown visibility. Free-text mode suppresses the dropdown ONLY while the
	// user is typing a plain search term: it still opens when the input is empty (so the
	// available filters stay discoverable) and whenever a specific filter is set or being
	// edited. That leaves the arrow keys for the surrounding list only during free-text search.
	let dropdownVisible = $derived(
		open && (!hideDropdownOnFreeText || hasSpecificFilter || !hasFreeText)
	)
	$effect(() => {
		onDropdownVisibleChange?.(dropdownVisible)
	})
	let inputElement: HTMLDivElement | undefined = $state()
	let highlightedIndex = $state(0)
	let taggedTextInput: TaggedTextInput | undefined = $state()

	// A key is letters, digits and `_` in any script; `\b` and `\w` only know ASCII ones.
	const KEY_START = '(?<![\\p{L}\\p{N}_])'

	let tags = $derived(
		Object.entries(schema)
			.filter(([_, s]) => !s.hidden)
			.map(([key, filterSchema]) => ({
				regex: new RegExp(`${KEY_START}${key}:(?:\\\\.|[^\\s])*`, 'gu'),
				id: key,
				onClear: () => (delete value[key], asText.reparse())
			}))
	)

	let keyHighlightRegex = $derived(
		new RegExp(
			`${KEY_START}(${Object.entries(schema)
				.filter(([_, s]) => !s.hidden)
				.map(([k]) => k)
				.join('|')}):`,
			'gu'
		)
	)

	let errorKeys = $derived(new Set(errors.flatMap((e) => e.fields)))
	let errorHighlights = $derived(
		[...errorKeys].map((key) => ({
			regex: new RegExp(`(?<=${KEY_START}${key}:)(?:\\\\.|[^\\s])+`, 'u'),
			classes: 'text-red-500 dark:text-red-400'
		}))
	)

	let menuItems = $derived.by(() => {
		if (!currentTag) {
			const searchText = currentTextSegment.text.trim().toLowerCase()
			return Object.entries(schema)
				.filter(([_, s]) => !s.hidden)
				.filter(([k, _]) => !(k in value))
				.filter(([k, filterSchema]) => filterMatchesQuery(k, filterSchema, searchText))
				.map(([key, filterSchema]) => ({
					type: 'filter' as const,
					key,
					filterSchema,
					onClick: () => {
						const before = asText.val.slice(0, currentTextSegment.start)
						const after = asText.val.slice(currentTextSegment.end)
						if (schema[key].type === 'boolean' && schema[key].default !== true) {
							// Set the only useful value and reparse to canonical text. The space is
							// required: dropping the segment must not fuse the tags that flanked it.
							asText.val = `${before} ${after}`
							value[key] = true as any
							asText.reparse()
							return
						}
						// Replace the text segment with the new (empty) filter tag; the value picker opens.
						asText.val =
							`${before}${before && !before.endsWith(' ') ? ' ' : ''}${key}:\\\u00A0${after}`.trim() +
							'\u00A0'
					}
				}))
		} else {
			const filter = schema[currentTag]
			if (filter.type === 'oneof') {
				// When allowMultiple, split on comma and match against the last segment
				const currentVal = String(value[currentTag!] ?? '')
				let searchSuffix: string
				if (filter.allowMultiple) {
					const parts = currentVal.split(',')
					searchSuffix = parts[parts.length - 1].replace(/^!/, '').trim()
				} else {
					searchSuffix = currentVal
				}

				// Already-selected values (for allowMultiple, to avoid suggesting duplicates)
				const selectedValues = filter.allowMultiple
					? currentVal
							.split(',')
							.slice(0, -1)
							.map((v) => v.replace(/^!/, '').trim())
					: []

				return filter.options
					.filter((o) => {
						if (selectedValues.includes(o.value)) return false
						if (!searchSuffix) return true
						const q = searchSuffix.toLowerCase()
						return [o.value, o.label].some((t) => t?.toLowerCase().includes(q))
					})
					.map((option) => ({
						type: 'option' as const,
						option,
						onClick: () =>
							appendOrSetValueForCurrentTag((currentVal.includes('!') ? '!' : '') + option.value),
						onNegativeClick: filter.allowNegative
							? () => appendOrSetValueForCurrentTag('!' + option.value)
							: undefined
					}))
			} else if (filter.type === 'boolean') {
				return [
					{
						type: 'boolean' as const,
						value: true,
						label: 'True',
						onClick: () => setValueForCurrentTag(true)
					},
					{
						type: 'boolean' as const,
						value: false,
						label: 'False',
						onClick: () => setValueForCurrentTag(false)
					}
				]
			} else if (filter.type === 'string' && filter.format !== 'json') {
				// A plain string filter has no fixed options, but any presets targeting this tag
				// (`<tag>:<value>`) are exactly its useful values — surface them as suggestions so
				// picking one is a click, matching the top-level preset row. Unescape the tagged
				// syntax's `\ ` back to a real space for the stored value.
				const prefix = `${String(currentTag)}:`
				const suffix = String(value[currentTag!] ?? '')
					.trim()
					.toLowerCase()
				return _presets
					.filter((p) => p.value.startsWith(prefix) && !asText.val.includes(p.value))
					.map((p) => {
						const raw = p.value.slice(prefix.length).replace(/^\\ /, '').replace(/\\ /g, ' ')
						return { name: p.name, raw }
					})
					.filter((p) => !suffix || p.raw.toLowerCase().includes(suffix))
					.map((p) => ({
						type: 'option' as const,
						option: { value: p.raw, label: p.name },
						onClick: () => appendOrSetValueForCurrentTag(p.raw),
						onNegativeClick: undefined
					}))
			}
		}
		return []
	})

	// Free-text mode keeps the keyboard for the surrounding list, but a term that names a
	// filter ("archive" → "Only archived") still lists the matching filters, click-only.
	let freeTextFilterHint = $derived(
		open &&
			!dropdownVisible &&
			currentTextSegment.text.trim().length >= 3 &&
			menuItems.some((i) => i.type === 'filter')
	)

	// Reset highlighted index when menu items change
	$effect(() => {
		menuItems
		open
		highlightedIndex = 0
	})

	const kvRegex = new RegExp(`${KEY_START}([\\p{L}\\p{N}_]+):((?:[^\\s\\\\]|\\\\.)*)`, 'gu')

	function parseFromText(text: string): Partial<FilterInstanceRec<SchemaT>> {
		const parsed: Record<string, string> = {}
		const matchedRanges: [number, number][] = []
		let match
		while ((match = kvRegex.exec(text)) !== null) {
			let [fullMatch, key, val] = match
			if (key in schema && key !== '_default_') {
				val ??= ''
				val = val.replace(/\\(.)/g, (_: string, c: string) => {
					if (c === 'n') return '\n'
					if (c === 'r') return '\r'
					return c
				})
				val = val.trim()
				parsed[key] = textToFilter(val, schema[key]) as any
				matchedRanges.push([match.index, match.index + fullMatch.length])
			}
		}

		if ('_default_' in schema) {
			let remaining = ''
			let lastEnd = 0
			matchedRanges.sort((a, b) => a[0] - b[0])
			for (const [start, end] of matchedRanges) {
				remaining += text.slice(lastEnd, start)
				lastEnd = end
			}
			remaining += text.slice(lastEnd)
			remaining = remaining.replace(/\s+/g, ' ').trim()
			if (remaining) {
				parsed['_default_'] = remaining
			}
		}

		return parsed
	}

	function parseToText(v: Partial<FilterInstanceRec<SchemaT>>): string {
		const parts: string[] = []
		let defaultText = ''
		for (const [key, val] of Object.entries(v)) {
			if (key === '_default_') {
				defaultText = String(val)
				continue
			}
			parts.push(
				`${key}: ${filterToText(val as any, schema[key])}`
					.replace(/ /g, '\\ ')
					.replace(/\n/g, '\\n')
					.replace(/\r/g, '\\r')
			)
		}
		let result = parts.join(' ')
		if (defaultText) {
			result = result ? `${result} ${defaultText}` : defaultText
		}
		return result + '\u00A0'
	}

	let asText = useTransformedSyncedValue(
		[() => (Object.entries(value), value), (v) => assignObjInPlace(value, v)],
		parseToText,
		parseFromText
	)

	function setValueForCurrentTag(val: any) {
		if (!currentTag) return
		value[currentTag!] = val
		asText.reparse()
	}

	/**
	 * For allowMultiple fields: appends a new value to the existing comma-separated list,
	 * replacing the last (in-progress) segment. For non-allowMultiple fields, behaves like setValueForCurrentTag.
	 */
	function appendOrSetValueForCurrentTag(val: string) {
		if (!currentTag) return
		const filter = schema[currentTag]
		if (filter.allowMultiple) {
			const existing = String(value[currentTag!] ?? '')
			const parts = existing.split(',')
			// If any existing part is negative, force the new value to be negative too
			const isNegativeContext = parts.slice(0, -1).some((p) => p.startsWith('!'))
			if (isNegativeContext && !val.startsWith('!')) val = '!' + val
			// Replace the last in-progress segment with the selected value
			parts[parts.length - 1] = val
			value[currentTag!] = parts.join(',')
		} else {
			value[currentTag!] = val
		}
		asText.reparse()
	}

	function handleKeyDown(e: KeyboardEvent) {
		// In free-text mode the dropdown is hidden; let arrow/enter keys pass through to
		// the surrounding UI (e.g. list navigation) rather than steering a hidden menu.
		if (!dropdownVisible) {
			// The hint sits over the list's first rows, so it gets out of the way once the list
			// is being navigated; the next typed character brings it back.
			if (freeTextFilterHint && ['Escape', 'ArrowUp', 'ArrowDown', 'Enter'].includes(e.key))
				open = false
			return
		}
		if (e.key === 'Escape') {
			open = false
			return
		}

		if (menuItems.length && e.key === 'ArrowDown') {
			highlightedIndex = (highlightedIndex + 1) % menuItems.length
		} else if (menuItems.length && e.key === 'ArrowUp') {
			highlightedIndex = (highlightedIndex - 1 + menuItems.length) % menuItems.length
		} else if (e.key === 'Enter') {
			if (menuItems[highlightedIndex]) {
				menuItems[highlightedIndex].onClick()
			} else {
				setValueForCurrentTag(value[currentTag!])
				taggedTextInput?.focusAtEnd()
			}
			const currTagSchema = currentTag ? schema[currentTag] : undefined
			if (currTagSchema && 'format' in currTagSchema && currTagSchema.format === 'json') {
				return
			}
		} else {
			return
		}
		e.preventDefault()
	}

	type Preset = { name: string; value: string }
	let presets: Preset[] = $derived(
		_presets.filter((p) => {
			// Only show presets that aren't already applied
			if (asText.val.includes(p.value)) return false
			// For allowMultiple: check if the value is already in the comma-separated list
			const match = p.value.match(/^(\w+):\\\s+(.+)$/)
			if (match) {
				const [, key, val] = match
				const existing = String(value[key] ?? '')
				if (existing.split(',').some((v) => v.trim() === val)) return false
			}
			return true
		})
	)

	function appendFilterAsText(presetValue: string) {
		// For allowMultiple fields, append value with comma to existing filter instead of adding duplicate key
		const match = presetValue.match(/^(\w+):\\\s+(.+)$/)
		if (match) {
			const [, key, newVal] = match
			const filterDef = schema[key]
			if (filterDef?.allowMultiple) {
				const existing = value[key]
				if (existing) {
					value[key] = existing + ',' + newVal
					asText.reparse()
					return
				}
			}
		}
		if (!asText.val.endsWith('\u00A0') && !asText.val.endsWith(' ')) asText.val += ' '
		asText.val += presetValue + '\u00A0'
	}
</script>

<svelte:window onmousedown={() => (open = false)} onkeydown={handleKeyDown} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
	class={twMerge(
		'flex items-center rounded-md bg-surface-input overflow-clip',
		inputBorderClass({ error: errors.length > 0, forceFocus: open }),
		ButtonType.UnifiedHeightClasses[size],
		className
	)}
	onmousedown={(e) => {
		if (!open) {
			e.preventDefault()
			if (!asText.val.endsWith('\u00A0') && !asText.val.endsWith(' ')) asText.val += '\u00A0'
			taggedTextInput?.focusAtEnd()
		}
		open = true
		e.stopPropagation()
	}}
	bind:this={inputElement}
>
	{#if searchIconPosition === 'left'}
		<SearchIcon size={16} class="ml-2.5 shrink-0 text-hint" />
	{/if}
	<TaggedTextInput
		bind:this={taggedTextInput}
		id={inputId}
		bind:value={asText.val}
		{tags}
		highlights={[
			{ regex: /![a-zA-Z0-9_\-\/]+/, classes: 'text-yellow-600 dark:text-yellow-500' },
			{ regex: keyHighlightRegex, classes: 'text-hint' },
			{ regex: /,/, classes: 'text-hint mr-0.5' },
			...errorHighlights
		]}
		onCurrentTagChange={(tag) => (currentTag = tag ? (tag.id as keyof SchemaT) : undefined)}
		onTextSegmentAtCursorChange={(segment) => (currentTextSegment = segment)}
		class={twMerge(
			'overflow-x-auto !pr-24 bg-surface-input outline-none scrollbar-hidden text-nowrap flex-1 mr-2 mt-0.5',
			inputBaseClass,
			inputSizeClasses[size],
			// The editable's own 2px top margin is what centres the text at md height, where its box
			// is shorter than the row. At sm the two are the same height, so that margin only pushes
			// the text below centre: drop it and take the leading the shared table defines, which is
			// the row's height less its padding.
			size === 'sm' && twMerge('!mt-0', inputLeadingClasses.sm),
			size === 'lg' && '!pt-[0.7rem]',
			searchIconPosition === 'left' && '!pl-1.5'
		)}
		{placeholder}
		onKeyDown={(e) => {
			// A shortcut aimed elsewhere (Ctrl/Cmd+K for global search) must not open the dropdown: it
			// is portaled above every modal, so it would cover the overlay the shortcut opens. AltGr
			// reports Ctrl+Alt, so a character typed with it still opens; so do chords that edit the text.
			if (['Control', 'Meta', 'Alt', 'Shift'].includes(e.key)) return
			if (
				(e.ctrlKey || e.metaKey) &&
				!e.altKey &&
				!['v', 'x', 'z', 'y', 'backspace', 'delete'].includes(e.key.toLowerCase())
			)
				return
			// In free-text mode the searchbar coexists with a list that owns Arrow/Enter, so opening
			// the dropdown on a bare navigation key would steal them from an empty box. Typing, click,
			// or an already-open dropdown still open/keep it. Other searchbars keep opening on any key.
			if (
				!hideDropdownOnFreeText ||
				!['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Enter', 'Escape', 'Tab'].includes(
					e.key
				)
			) {
				open = true
			}
		}}
		{autofocus}
	/>
	{#if asText.val}
		<CloseButton
			small
			class="mr-1.5"
			onClick={() => {
				_value.current = {}
				// On a closed bar this click's mousedown just wrote the text, and the text skips the
				// filter change that follows its own write: left to that sync, the old text stays.
				asText.reparse()
			}}
		/>
	{:else if searchIconPosition === 'right'}
		<div class="mr-3">
			<SearchIcon size={16} class="text-hint" />
		</div>
	{/if}
</div>

<GenericDropdown
	open={dropdownVisible || freeTextFilterHint}
	instantClose={hideDropdownOnFreeText}
	getInputRect={() => {
		const r = inputElement?.getBoundingClientRect() ?? new DOMRect()
		const width = dropdownMaxWidth ? Math.min(r.width, dropdownMaxWidth) : r.width
		return new DOMRect(r.x, r.y, width, r.height + dropdownOffsetY)
	}}
	innerClass="!max-h-[25rem]"
	strictWidth
>
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<div class="py-1 p-2 overflow-y-auto" onmousedown={(e) => e.stopPropagation()}>
		{#if !currentTag || !schema[currentTag]}
			{#if presets.length && !freeTextFilterHint}
				<div class="text-2xs uppercase tracking-wide font-semibold text-secondary px-2 my-2">
					Presets
				</div>
				<div class="mb-3 px-2 flex gap-2 flex-wrap max-h-24 overflow-y-auto">
					{#each presets as preset}
						{@render presetTag(preset)}
					{/each}
				</div>
			{/if}
			<div class="text-2xs uppercase tracking-wide font-semibold text-secondary px-2 my-2">
				Filters
			</div>
			{#each menuItems as item, index}
				{#if item.type === 'filter' && item.filterSchema}
					{@render menuItem({
						Icon: item.filterSchema.icon || SearchIcon,
						onClick: item.onClick,
						label: item.filterSchema.label || item.key,
						description: item.filterSchema.description,
						highlighted: index === highlightedIndex && !freeTextFilterHint
					})}
				{/if}
			{/each}
		{:else}
			{#key currentTag}
				{@render suggestion(schema[currentTag])}
			{/key}
		{/if}
	</div>
</GenericDropdown>

{#snippet suggestion(filter: FilterSchema)}
	{#if filter.description}
		<div class="text-xs text-secondary px-2 my-2">{filter.description}</div>
	{/if}
	{#if filter.allowMultiple && (filter.type === 'string' || filter.type === 'oneof')}
		<div class="text-2xs text-hint px-2 -mt-1 mb-2">Separate multiple values with commas</div>
	{/if}
	{#if filter.type === 'oneof'}
		<div class="max-h-60 overflow-y-auto">
			{#each menuItems as item, index}
				{#if item.type === 'option' && item.option}
					{@render menuItem({
						onClick: item.onClick,
						label: item.option.label || item.option.value,
						highlighted: index === highlightedIndex,
						onNegativeClick: item.onNegativeClick
					})}
				{/if}
			{/each}
		</div>
	{:else if filter.type === 'boolean'}
		{#each menuItems as item, index}
			{#if item.type === 'boolean' && item.label}
				{@render menuItem({
					onClick: item.onClick,
					label: item.label,
					highlighted: index === highlightedIndex
				})}
			{/if}
		{/each}
	{:else if filter.type === 'date'}
		{@const filterMode = filter.mode}
		<div class="p-3 mb-1">
			{#await calendarModule.load() then { default: InlineCalendarInput }}
				{#if !filterMode || filterMode === 'single'}
					<InlineCalendarInput
						bind:value={
							() => toCalendarDate(value[currentTag!]),
							(v) => {
								setValueForCurrentTag(fromCalendarDate(v))
								taggedTextInput?.preventCursorMoveOnNextSync()
							}
						}
					/>
				{:else}
					{@const curr = toCalendarDate(value[currentTag!])}
					{@const obj =
						filterMode === 'end'
							? { start: toCalendarDate(value[filter.otherField as keyof SchemaT]), end: curr }
							: { end: toCalendarDate(value[filter.otherField as keyof SchemaT]), start: curr }}
					<InlineCalendarInput
						mode="range"
						onClickBehavior={`set-${filterMode}`}
						infiniteRange
						bind:value={
							() => obj,
							(v) => {
								setValueForCurrentTag(fromCalendarDate(v[filterMode]))
								taggedTextInput?.preventCursorMoveOnNextSync()
							}
						}
					/>
				{/if}
			{/await}
		</div>
	{:else if filter.type === 'string' && filter.format === 'json'}
		<div class="px-2 pb-2">
			<!-- Dynamic: monaco would otherwise load with every list page that has a searchbar. -->
			{#await import('./SimpleEditor.svelte') then SimpleEditor}
				<SimpleEditor.default
					autofocus={String(value[currentTag!] ?? '').length === 0}
					lang="json"
					autoHeight
					small
					bind:code={
						() => String(value[currentTag!] ?? ''),
						(v) => {
							setValueForCurrentTag(v ?? '')
							taggedTextInput?.preventCursorMoveOnNextSync()
						}
					}
					class="border border-border-light rounded min-h-[4rem]"
				/>
			{/await}
		</div>
	{:else if filter.type === 'string'}
		{#if menuItems.length}
			<div class="max-h-60 overflow-y-auto">
				{#each menuItems as item, index}
					{#if item.type === 'option' && item.option}
						{@render menuItem({
							onClick: item.onClick,
							label: item.option.label || item.option.value,
							highlighted: index === highlightedIndex
						})}
					{/if}
				{/each}
			</div>
		{/if}
	{/if}
{/snippet}

{#snippet menuItem({
	Icon,
	onClick,
	label,
	description,
	highlighted = false,
	onNegativeClick
}: {
	Icon?: IconType
	onClick: () => void
	label: string
	description?: string
	highlighted?: boolean
	onNegativeClick?: () => void
})}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<div
		class={twMerge(
			'py-1.5 px-2 rounded-md hover:bg-surface-hover cursor-pointer text-xs text-primary flex items-center gap-2',
			highlighted && 'bg-surface-hover'
		)}
		onclick={onClick}
	>
		{#if Icon}
			<Icon size={14} class="inline shrink-0" />
		{/if}
		<div class="inline flex-1 relative min-w-0">
			<div class="ellipsize">{label}</div>
			{#if description}
				<div class="text-2xs text-hint">{description}</div>
			{/if}
		</div>
		{#if onNegativeClick}
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<!-- svelte-ignore a11y_click_events_have_key_events -->
			<Popover openOnHover portal={null}>
				{#snippet trigger()}
					<Button
						onClick={(e) => (e?.stopPropagation(), onNegativeClick?.())}
						iconOnly
						endIcon={{ icon: MinusIcon }}
						unifiedSize="xs"
						destructive
					/>
				{/snippet}
				{#snippet content()}
					<div class="text-xs">Exclude {label}</div>
				{/snippet}
			</Popover>
		{/if}
	</div>
{/snippet}

{#snippet presetTag({ name, value }: Preset)}
	<Badge onclick={() => appendFilterAsText(value)} clickable>
		{name}
	</Badge>
{/snippet}
