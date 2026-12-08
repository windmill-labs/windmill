// A viewer's "Continue" on the trust prompt, remembered as the app version they trusted.
// The viewer frame and the editors read the same key, so one answer covers viewing and
// editing that version. Keyed by email so another sign-in does not inherit it.
function appTrustKey(email: string, workspace: string, path: string): string {
	return `wm_app_trust:${email}:${workspace}:${path}`
}

export function hasStoredAppTrust(
	email: string,
	workspace: string,
	path: string,
	version: number
): boolean {
	try {
		return localStorage.getItem(appTrustKey(email, workspace, path)) === String(version)
	} catch (_) {
		return false
	}
}

export function storeAppTrust(email: string, workspace: string, path: string, version: number) {
	try {
		localStorage.setItem(appTrustKey(email, workspace, path), String(version))
	} catch (_) {}
}
