/** Internal representation of a data table reference */
export interface DataTableRef {
	/** The datatable name from workspace settings */
	datatable: string
	/** Optional schema filter */
	schema?: string
	/** Optional table filter */
	table?: string
}

/** Top-level data configuration for raw apps */
export interface RawAppData {
	/** Table references for the app */
	tables: string[]
	/** The datatable name for table creation (if specified) */
	datatable: string | undefined
	/** The schema for table creation (if specified) */
	schema: string | undefined
	/** The role the app uses each data table through, by data table name. A data table without
	 * an entry is used as its default role, then `admin`. */
	roles?: Record<string, string>
}

export function appDatatableRole(
	roles: Record<string, string> | undefined,
	datatable: string
): string | undefined {
	return roles?.[datatable]
}

/** `roles` with `datatable` set to `role`, or without it when `role` is undefined. */
export function withAppDatatableRole(
	roles: Record<string, string> | undefined,
	datatable: string,
	role: string | undefined
): Record<string, string> | undefined {
	const next = { ...roles }
	if (role === undefined) delete next[datatable]
	else next[datatable] = role
	return Object.keys(next).length > 0 ? next : undefined
}

/** Default data configuration */
export const DEFAULT_DATA: RawAppData = {
	tables: [],
	datatable: undefined,
	schema: undefined
}

/**
 * Normalize a raw-app value's data config to `RawAppData`, handling the old
 * nested `creation` shape and the legacy top-level `datatables`. Shared by the
 * editor loader and the deployed-vs-draft diff so both project identically.
 * Returns `undefined` when the value carries no data config.
 */
export function extractDataConfig(value: any): RawAppData | undefined {
	if (value?.data) {
		const d = value.data
		// Handle old nested creation format
		if (d.creation) {
			return {
				tables: d.tables ?? [],
				datatable: d.creation.datatable,
				schema: d.creation.schema
			}
		}
		// A `data` written by hand (raw_app.yaml through the CLI) can omit `tables`, and the
		// editor maps over it unguarded.
		return { ...d, tables: Array.isArray(d.tables) ? d.tables : [] }
	} else if (value?.datatables) {
		return { ...DEFAULT_DATA, tables: value.datatables }
	}
	return undefined
}

/**
 * Parse a string ref into a DataTableRef object
 * Format: <datatableName>/<schema>:<table> or <datatableName>/<table> (for public schema)
 */
export function parseDataTableRef(ref: string): DataTableRef {
	const slashIdx = ref.indexOf('/')
	if (slashIdx === -1) {
		return { datatable: ref }
	}
	const datatable = ref.slice(0, slashIdx)
	const rest = ref.slice(slashIdx + 1)

	const colonIdx = rest.indexOf(':')
	if (colonIdx === -1) {
		// No colon means public schema: <datatableName>/<table>
		return { datatable, schema: 'public', table: rest }
	}
	// Has colon: <datatableName>/<schema>:<table>
	const schema = rest.slice(0, colonIdx)
	const table = rest.slice(colonIdx + 1)
	return { datatable, schema, table }
}

/**
 * Format a DataTableRef object into a string
 * Format: <datatableName>/<schema>:<table> or <datatableName>/<table> (for public schema)
 */
export function formatDataTableRef(ref: DataTableRef): string {
	if (!ref.table) {
		return ref.datatable
	}
	if (!ref.schema || ref.schema === 'public') {
		return `${ref.datatable}/${ref.table}`
	}
	return `${ref.datatable}/${ref.schema}:${ref.table}`
}
