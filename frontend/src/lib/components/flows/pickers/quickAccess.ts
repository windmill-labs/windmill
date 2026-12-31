const MIN_PICKS = 3

export type QuickPick = { kind: 'language' | 'integration'; id: string }

export function quickAccess(workspace: string, username: string) {
	const key = `flowStep:recent:${workspace}::${username}`

	function read(): QuickPick[] {
		if (!workspace || !username) return []
		try {
			const stored = JSON.parse(localStorage.getItem(key) ?? '[]')
			if (!Array.isArray(stored)) return []
			return stored.filter(
				(pick) =>
					(pick?.kind === 'language' || pick?.kind === 'integration') && typeof pick.id === 'string'
			)
		} catch {
			return []
		}
	}

	function remember(kind: QuickPick['kind'], id: string) {
		if (!workspace || !username || !id) return
		const others = read().filter((pick) => pick.kind !== kind || pick.id !== id)
		try {
			localStorage.setItem(key, JSON.stringify([{ kind, id }, ...others]))
		} catch {}
	}

	return {
		recent: read(),
		rememberLanguage: (id: string) => remember('language', id),
		rememberIntegration: (id: string) => remember('integration', id)
	}
}

export function quickPicks(
	languages: string[],
	integrations: string[],
	recent: QuickPick[]
): QuickPick[] {
	const remaining = { language: new Set(languages), integration: new Set(integrations) }
	const picks = recent.filter(({ kind, id }) => remaining[kind].delete(id))
	return picks.length >= MIN_PICKS ? picks : []
}
