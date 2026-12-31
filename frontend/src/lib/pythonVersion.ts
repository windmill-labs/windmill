import { SettingService } from '$lib/gen'

// The minors `PyVAlias` (windmill-common/src/worker.rs) knows, which a worker falls back to
// when it cannot list the runtimes uv offers.
const MINORS = [10, 11, 12, 13, 14, 15]
// What a worker runs when `instance_python_version` is unset, unparsable or "default".
const WORKER_DEFAULT_MINOR = 12

type Specifier = (v: number[]) => boolean

function compare(a: number[], b: number[]): number {
	for (let i = 0; i < Math.max(a.length, b.length); i++) {
		const d = (a[i] ?? 0) - (b[i] ?? 0)
		if (d !== 0) return d
	}
	return 0
}

/** A PEP 440 specifier over plain release numbers, or undefined when it does not parse. */
function parseSpecifier(s: string): Specifier | undefined {
	const m = /^\s*(===|==|!=|~=|<=|>=|<|>)\s*(\d+(?:\.\d+)*)(\.\*)?\s*$/.exec(s)
	if (!m) return undefined
	const [, op, raw, star] = m
	const target = raw.split('.').map(Number)
	if (star) {
		if (op !== '==' && op !== '!=') return undefined
		const prefix = (v: number[]) => target.every((n, i) => (v[i] ?? 0) === n)
		return op === '==' ? prefix : (v) => !prefix(v)
	}
	switch (op) {
		case '==':
		case '===':
			return (v) => compare(v, target) === 0
		case '!=':
			return (v) => compare(v, target) !== 0
		case '<=':
			return (v) => compare(v, target) <= 0
		case '>=':
			return (v) => compare(v, target) >= 0
		case '<':
			return (v) => compare(v, target) < 0
		case '>':
			return (v) => compare(v, target) > 0
		case '~=': {
			if (target.length < 2) return undefined
			const stem = target.slice(0, -1)
			return (v) => compare(v, target) >= 0 && stem.every((n, i) => (v[i] ?? 0) === n)
		}
	}
	return undefined
}

/** A comma-separated specifier set; the worker drops the whole set when any part fails. */
function parseSpecifiers(s: string): Specifier[] {
	const parts = s.split(',').map(parseSpecifier)
	return parts.every((p) => p !== undefined) ? (parts as Specifier[]) : []
}

/** The version requirements a script declares, read the way the worker's
 * `parse_python_imports` reads them, and whether it asks for the latest match. */
function scriptRequirements(code: string): { specifiers: Specifier[]; selectLatest: boolean } {
	const specifiers: Specifier[] = []
	let selectLatest = false
	const lines = code.split('\n').map((l) => l.replace(/\r$/, ''))

	// `PythonAnnotations::parse`: leading `#` lines, blank lines skipped.
	for (const line of lines) {
		if (line.trim() === '') continue
		if (!line.startsWith('#')) break
		const key = line.slice(1).trim().split('=')[0]
		const minor = /^py3(1[0-9])$/.exec(key)?.[1]
		if (minor && MINORS.includes(Number(minor))) {
			specifiers.push(...parseSpecifiers(`==3.${minor}.*`))
		} else if (key === 'py_select_latest') {
			selectLatest = true
		}
	}

	// `# py: <specifiers>` lines, up to the first line that is not a comment.
	for (const line of lines) {
		if (line.startsWith('# py:') || line.startsWith('#py:')) {
			specifiers.push(...parseSpecifiers(line.replaceAll('#', '').replace('py:', '').trim()))
		} else if (!line.startsWith('#')) {
			break
		}
	}

	// PEP 723 `requires-python`.
	const start = lines.findIndex((l) => l.startsWith('# /// script'))
	if (start !== -1) {
		for (const line of lines.slice(start + 1)) {
			if (!line.startsWith('#') || line.startsWith('# ///')) break
			const m = /^#\s*requires-python\s*=\s*["']([^"']*)["']/.exec(line)
			if (m) specifiers.push(...parseSpecifiers(m[1]))
		}
	}
	return { specifiers, selectLatest }
}

function gravityMinor(setting: string | undefined): number {
	const m = /^3\.(\d+)(?:\.\d+)?$/.exec(setting ?? '')
	return m ? Number(m[1]) : WORKER_DEFAULT_MINOR
}

/**
 * The `3.x` a worker runs `code` on, following `PyV::resolve`: the instance version when the
 * script's requirements allow it, else the nearest allowed newer minor, else the newest allowed
 * one. With `instanceVersion` unknown, only an answer that does not depend on it is returned.
 */
export function resolveScriptPythonVersion(
	code: string,
	instanceVersion: string | null | undefined
): string | undefined {
	const { specifiers, selectLatest } = scriptRequirements(code)
	// A minor is allowed when one of its patch releases satisfies every specifier.
	const allowed = MINORS.filter((minor) =>
		Array.from({ length: 30 }, (_, patch) => [3, minor, patch]).some((v) =>
			specifiers.every((s) => s(v))
		)
	)
	if (allowed.length === 0) return undefined
	const newest = allowed[allowed.length - 1]
	let minor: number
	if (selectLatest) {
		minor = newest
	} else if (instanceVersion === undefined) {
		if (allowed.length !== 1) return undefined
		minor = allowed[0]
	} else {
		const gravity = gravityMinor(instanceVersion ?? undefined)
		minor = allowed.includes(gravity) ? gravity : (allowed.find((m) => m > gravity) ?? newest)
	}
	return `3.${minor}`
}

let instanceVersionLoad: { at: number; value: Promise<string | null | undefined> } | undefined
let lastInstanceVersion: string | null | undefined

/**
 * The instance Python version setting: null when unset, undefined when this backend does not
 * let the user read it. Cached for a few seconds, since every Python editor on a page asks.
 * A failed read keeps the last value read: an editor reconnects its language servers whenever
 * the resolved version changes, so a network blip must not change it.
 */
export function loadInstancePythonVersion(): Promise<string | null | undefined> {
	if (!instanceVersionLoad || Date.now() - instanceVersionLoad.at > 5000) {
		instanceVersionLoad = {
			at: Date.now(),
			value: SettingService.getGlobal({ key: 'instance_python_version' }).then(
				(v) => (lastInstanceVersion = typeof v === 'string' ? v : null),
				() => lastInstanceVersion
			)
		}
	}
	return instanceVersionLoad.value
}

/** The instance Python version last read by `loadInstancePythonVersion`, without a request. */
export function lastInstancePythonVersion(): string | null | undefined {
	return lastInstanceVersion
}
