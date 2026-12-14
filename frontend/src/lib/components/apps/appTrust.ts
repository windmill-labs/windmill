// A viewer's "Continue" on the trust prompt. The viewer frame and the editors read the same
// keys, so one answer covers viewing and editing. Keyed by email so another sign-in does not
// inherit it.
//
// The answer is remembered for the member who deployed the version (`deployer_key`, their
// account rather than their reusable username), so a teammate's next deploy of this or any of
// their apps does not ask again. Per app would let a different member's deploy run on an answer
// about someone else; per version re-asks on every deploy. Without a deployer key (the
// deploying account is gone) the answer holds for that version of that app only.
/** Where a sandboxed app that stops working is reported. */
export const SANDBOX_ISSUE_URL =
	'https://github.com/windmill-labs/windmill/issues/new?title=' +
	encodeURIComponent('Sandboxed app: ')

export type TrustSubject = { version: number; deployer_key?: string }

function deployerKey(email: string, workspace: string, deployer: string): string {
	return `wm_app_trust_deployer:${email}:${workspace}:${deployer}`
}

function versionKey(email: string, workspace: string, path: string): string {
	return `wm_app_trust:${email}:${workspace}:${path}`
}

export function hasStoredAppTrust(
	email: string,
	workspace: string,
	path: string,
	subject: TrustSubject
): boolean {
	try {
		return (
			(subject.deployer_key != undefined &&
				localStorage.getItem(deployerKey(email, workspace, subject.deployer_key)) === '1') ||
			localStorage.getItem(versionKey(email, workspace, path)) === String(subject.version)
		)
	} catch (_) {
		return false
	}
}

export function storeAppTrust(
	email: string,
	workspace: string,
	path: string,
	subject: TrustSubject
) {
	try {
		if (subject.deployer_key != undefined) {
			localStorage.setItem(deployerKey(email, workspace, subject.deployer_key), '1')
		} else {
			localStorage.setItem(versionKey(email, workspace, path), String(subject.version))
		}
	} catch (_) {}
}

// A version this browser deployed is the viewer's own, whatever account the server names: the
// prompt about a version under their name (on the cloud) is not shown for it.
export function rememberOwnDeploy(
	email: string | undefined,
	workspace: string,
	path: string,
	version: number
) {
	if (email) storeAppTrust(email, workspace, path, { version })
}

// A create answers with no version: the app's first is this deploy's only while it has no other.
export async function rememberOwnCreate(
	email: string | undefined,
	workspace: string,
	path: string
) {
	try {
		// Imported here: public app pages load this module, and must not load the generated
		// client statically (see publicAppApi.ts).
		const { AppService } = await import('$lib/gen')
		const app = await AppService.getAppLiteByPath({ workspace, path })
		const versions = (app as { versions?: number[] }).versions
		if (versions?.length === 1) rememberOwnDeploy(email, workspace, path, versions[0])
	} catch (_) {}
}
