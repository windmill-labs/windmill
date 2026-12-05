import { resource } from 'runed'
import { SvelteMap } from 'svelte/reactivity'
import { FolderService, UserService, WorkspaceService } from '$lib/gen'
import { setGrant } from './access'
import { sendUserToast } from '$lib/toast'

export type ServiceAccount = {
	username: string
	email: string
	/** Folders shared with the account by name. */
	folders: string[]
	/** Items shared with it one by one; known only for a pending account. */
	items?: string[]
	/** Chosen in a picker, created when the item deploys. */
	pending?: boolean
}

export type Grant = {
	kind: 'folder' | 'resource' | 'variable' | 'script' | 'flow'
	path: string
	/** A folder is always shared read-only. */
	level?: 'read' | 'write'
}

/** A service account picked before it exists: the deploy creates it, then gives it the rest. */
export type PendingServiceAccount = {
	username: string
	/** Folders by name. */
	grants: Grant[]
}

// The deploy dialog's run-as field needs an email for the account before it exists; the deploy
// replaces it with the real one, which only the server's creation knows.
export const PENDING_EMAIL_DOMAIN = 'pending.sa.wm.dev'

/** A run-as email for display: the placeholder of an account the deploy creates is not one. */
export function runAsEmailLabel(email: string | undefined): string | undefined {
	return email?.endsWith(`@${PENDING_EMAIL_DOMAIN}`)
		? `${email.split('@')[0]} (created when you deploy)`
		: email
}

const pending = new SvelteMap<string, PendingServiceAccount>()
// Another item in the tab may still hold the placeholder of an account a deploy created: it must
// resolve to the real email, or that item's deploy would run as its deployer.
const created = new Map<string, string>()
const key = (workspace: string, permissionedAs: string) => `${workspace}:${permissionedAs}`

export function setPendingServiceAccount(workspace: string, account: PendingServiceAccount): void {
	pending.set(key(workspace, `u/${account.username}`), account)
}

export function getPendingServiceAccount(
	workspace: string,
	permissionedAs: string | undefined
): PendingServiceAccount | undefined {
	return permissionedAs ? pending.get(key(workspace, permissionedAs)) : undefined
}

/** Whether a deploy as `permissionedAs` must go through `createPendingServiceAccount` first. */
export function isPlannedServiceAccount(
	workspace: string,
	permissionedAs: string | undefined
): boolean {
	return (
		!!permissionedAs &&
		(!!getPendingServiceAccount(workspace, permissionedAs) ||
			created.has(key(workspace, permissionedAs)))
	)
}

/** Usernames this tab plans to create in `workspace`, which a new account must not reuse. */
export function pendingUsernames(workspace: string): string[] {
	return [...pending.entries()]
		.filter(([k]) => k.startsWith(`${workspace}:`))
		.map(([, a]) => a.username)
}

/** Clears a run-as that names a placeholder email this tab no longer holds an account for, as a
 *  draft saved before its deploy does after a reload: the server knows no such user. */
export function dropStalePending(
	workspace: string | undefined,
	item: { on_behalf_of?: string; on_behalf_of_email?: string }
): void {
	const email = item.on_behalf_of_email
	if (!workspace || !email?.endsWith(`@${PENDING_EMAIL_DOMAIN}`)) return
	const permissionedAs = `u/${email.split('@')[0]}`
	if (getPendingServiceAccount(workspace, permissionedAs)) return
	const createdEmail = created.get(key(workspace, permissionedAs))
	if (createdEmail) {
		item.on_behalf_of_email = createdEmail
		return
	}
	item.on_behalf_of = undefined
	item.on_behalf_of_email = undefined
}

const TTL_MS = 60_000
const asked = new Map<string, { at: number; accounts: Promise<ServiceAccount[]> }>()

async function loadServiceAccounts(workspace: string): Promise<ServiceAccount[]> {
	const [users, folders] = await Promise.all([
		UserService.listUsers({ workspace }),
		FolderService.listFolders({ workspace, perPage: 1000 }).catch(() => [])
	])
	return users
		.filter((u) => u.is_service_account && !u.disabled)
		.map((u) => {
			const principal = `u/${u.username}`
			return {
				username: u.username,
				email: u.email,
				folders: folders
					.filter(
						(f) =>
							f.owners.includes(principal) ||
							Object.keys((f.extra_perms ?? {}) as Record<string, boolean>).includes(principal)
					)
					.map((f) => f.name)
			}
		})
}

function fetchServiceAccounts(workspace: string): Promise<ServiceAccount[]> {
	const hit = asked.get(workspace)
	if (hit && Date.now() - hit.at < TTL_MS) return hit.accounts
	const accounts = loadServiceAccounts(workspace).catch(() => [])
	asked.set(workspace, { at: Date.now(), accounts })
	return accounts
}

/** The workspace's service accounts with the folders each reads, followed by the ones picked in
 *  this tab that a deploy has yet to create. */
export function useServiceAccounts(workspace: () => string | undefined) {
	const accounts = resource(workspace, (ws) =>
		ws ? fetchServiceAccounts(ws) : Promise.resolve([])
	)
	return {
		get current(): ServiceAccount[] {
			const ws = workspace()
			const existing = accounts.current ?? []
			const waiting = [...pending.entries()]
				.filter(
					([k, p]) => k.startsWith(`${ws}:`) && !existing.some((a) => a.username === p.username)
				)
				.map(([, p]) => ({
					username: p.username,
					email: `${p.username}@${PENDING_EMAIL_DOMAIN}`,
					folders: p.grants.filter((g) => g.kind === 'folder').map((g) => g.path),
					items: p.grants.filter((g) => g.kind !== 'folder').map((g) => g.path),
					pending: true
				}))
			return [...waiting, ...existing]
		},
		get loading(): boolean {
			return accounts.loading
		}
	}
}

/**
 * Creates the pending account `permissionedAs` names and gives it what was chosen with it, and
 * returns its email, or the email of one this tab already created under that name; `undefined`
 * when neither. Each step can rerun, so a deploy that fails partway retries against the account it
 * already made.
 */
export async function createPendingServiceAccount(
	workspace: string,
	permissionedAs: string | undefined
): Promise<string | undefined> {
	if (!permissionedAs) return undefined
	const account = getPendingServiceAccount(workspace, permissionedAs)
	if (!account) return created.get(key(workspace, permissionedAs))
	const { username } = account
	const existing = await UserService.getUser({ workspace, username }).catch(() => undefined)
	// Someone may have taken the name since it was picked: granting to it would hand a person, or
	// a disabled account, what was meant for the new one.
	if (existing && (!existing.is_service_account || existing.disabled)) {
		throw new Error(`${username} is already taken by a user that is not an enabled service account`)
	}
	if (!existing) {
		await WorkspaceService.createServiceAccount({
			workspace,
			requestBody: { username, operator: true }
		})
	}
	for (const grant of account.grants) {
		await setGrant(workspace, grant.kind, grant.path, permissionedAs, grant.level ?? 'read')
	}
	const { email } = await UserService.getUser({ workspace, username })
	created.set(key(workspace, permissionedAs), email)
	pending.delete(key(workspace, permissionedAs))
	asked.delete(workspace)
	return email
}

/** Creates the pending account an app's policy runs as, and points the policy at its email.
 *  False, after telling the user, when that failed and the deploy must not go ahead. */
export async function createPolicyServiceAccount(
	workspace: string,
	policy: { on_behalf_of?: string; on_behalf_of_email?: string }
): Promise<boolean> {
	dropStalePending(workspace, policy)
	try {
		const email = await createPendingServiceAccount(workspace, policy.on_behalf_of)
		if (email) policy.on_behalf_of_email = email
		return true
	} catch (e) {
		sendUserToast(`Could not create ${policy.on_behalf_of}: ${e?.body ?? e?.message ?? e}`, true)
		return false
	}
}
