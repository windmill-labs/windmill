const STORAGE_KEY = 'wm_app_seed_consent'
const TTL_MS = 60_000

/** Names one source an editor can be seeded from, as the add page and its callers spell it. */
export function seedKey(
	kind: 'hub' | 'template' | 'template_id',
	id: string | number,
	workspace?: string
): string {
	return kind === 'hub' ? `hub:${id}` : `${kind}:${workspace ?? ''}:${id}`
}

/**
 * Records that the user, through a control of this product, asked to open an editor seeded
 * from `key`, so that editor runs it without asking again. Kept in localStorage, which only
 * code of this origin can write, so a link alone never carries it; a new tab reads it too.
 */
export function consentToSeed(key: string): void {
	try {
		localStorage.setItem(STORAGE_KEY, JSON.stringify({ key, at: Date.now() }))
	} catch (_) {}
}

/** Whether the user just asked for this seed through the product. Answers true once. */
export function takeSeedConsent(key: string, now = Date.now()): boolean {
	try {
		const raw = localStorage.getItem(STORAGE_KEY)
		if (!raw) return false
		const { key: k, at } = JSON.parse(raw)
		const fresh = typeof at === 'number' && now - at >= 0 && now - at < TTL_MS
		if (!fresh) localStorage.removeItem(STORAGE_KEY)
		if (!fresh || k !== key) return false
		localStorage.removeItem(STORAGE_KEY)
		return true
	} catch (_) {
		return false
	}
}
