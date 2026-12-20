export function isTableRow(result: unknown): result is unknown[][] {
	return Array.isArray(result) && result.every(Array.isArray)
}

export function isTableCol(result: object, keys: string[]): result is Record<string, unknown[]> {
	return (
		!Array.isArray(result) &&
		keys.every((key) => Array.isArray((result as Record<string, unknown>)[key]))
	)
}

export function isHeaderRow(row: unknown): row is string[] {
	return Array.isArray(row) && row.length > 0 && row.every((cell) => typeof cell === 'string')
}

export function isTableRowObject(json: unknown): boolean {
	if (!Array.isArray(json)) return false
	const header = isHeaderRow(json[0]) && json[0].length <= 50
	return (
		json.length > (header ? 1 : 0) &&
		json.every((row, i) => {
			if (header && i === 0) return true
			if (!row || typeof row !== 'object' || Array.isArray(row)) return false
			const count = Object.keys(row).length
			return count > 0 && (header || count <= 50)
		})
	)
}

export type TableSize = { kind: 'table'; rows: number; columns: number }

// Previews can be visible on dozens of steps. Don't scan a large result to infer
// its columns or guess them from one row. Keep the list length in that case.
export function tableSize(value: object): TableSize | undefined {
	let rows: unknown = value
	if (!Array.isArray(value)) {
		const keys = Object.keys(value)
		const key = keys[0]
		const data = value as Record<string, unknown>
		if (
			keys.length === 1 &&
			(key === 'table-row-object' || key === 'table-row' || key === 'table-col')
		) {
			rows = data[key]
		} else if (keys.length === 1 && key === 'render_all') return
	}
	if (!rows || typeof rows !== 'object') return
	if (!Array.isArray(rows)) {
		const keys = Object.keys(rows)
		if (!keys.length || keys.length > 100 || !isTableCol(rows, keys)) return
		const length = Math.max(...Object.values(rows).map((col) => col.length))
		return { kind: 'table', rows: length, columns: keys.length }
	}
	if (rows.length === 0 || rows.length > 1000) return
	const objects = isTableRowObject(rows)
	if (!objects && !isTableRow(rows)) return
	if (rows.length > 1 && isHeaderRow(rows[0])) {
		return { kind: 'table', rows: rows.length - 1, columns: rows[0].length }
	}
	if (objects && rows.every((row) => typeof row.s3 === 'string')) return
	const columns = objects
		? new Set(rows.flatMap((row) => Object.keys(row))).size
		: Math.max(...rows.map((row) => row.length))
	if (!columns) return
	return { kind: 'table', rows: rows.length, columns }
}
