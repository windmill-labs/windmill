<script lang="ts">
	// First, so its rules precede every component's.
	import '$lib/assets/app.css'
	import { goto } from '$lib/navigation'
	import { page } from '$app/state'
	import { UserService, WorkspaceService } from '$lib/gen'
	import { logoutWithRedirect } from '$lib/logoutKit'
	import { noteSessionEmail } from '$lib/onboardingProfile'
	import {
		clearWorkspaceFromStorage,
		userStore,
		usersWorkspaceStore,
		workspaceStore
	} from '$lib/stores'
	import { getUserExt, recheckUserExt } from '$lib/user'
	import { visitedWorkspaces } from '$lib/utils/recentWorkspaces'
	import { missingWorkspaceId } from '$lib/missingWorkspace'
	import { sendUserToast } from '$lib/toast'
	import { loginErrorDetail, TOTP_SETUP_REQUIRED } from '$lib/loginError'
	import { USER_SETTINGS_HASH } from '$lib/components/sidebar/settings'
	import { switchWorkspace } from '$lib/storeUtils'
	import { forgetForkParent, getRememberedForkParent } from '$lib/forkParentMemory'
	import { onDestroy, onMount } from 'svelte'

	import { refreshSuperadmin } from '$lib/refreshUser'
	import { isInstanceRoute } from '$lib/instanceRoutes'
	// import EditorTheme from '$lib/components/EditorTheme.svelte'
	import { computeDrift } from '$lib/forLater'
	import { setLicense } from '$lib/enterpriseUtils'
	import { applyDarkModeVariant } from '$lib/darkModeVariant'
	import { deepEqual } from 'fast-equals'
	interface Props {
		children?: import('svelte').Snippet
	}

	let { children }: Props = $props()

	// A lazy chunk that failed to load: Chromium, Firefox, Safari, then Vite's CSS preload.
	const chunkLoadErrors = [
		'Failed to fetch dynamically imported',
		'error loading dynamically imported module',
		'Importing a module script failed',
		'Unable to preload CSS'
	]
	// One failed component rejects once per chunk and stylesheet it needed: one toast per
	// page, keyed on the path since this layout outlives client-side navigation.
	let chunkLoadToastPath: string | undefined = undefined

	const monacoEditorUnhandledErrors = [
		'Model not found',
		'Connection is disposed.',
		'Connection got disposed.',
		'Stopping the server timed out',
		'Canceled',
		'Starting server failed',
		'Missing service editorService',
		'Unexpected usage',
		'NetworkError when attempting to fetch resource.',
		"Client got disposed and can't be restarted."
	]

	// The only load of the workspace list for the whole session, and an empty `$userWorkspaces`
	// degrades silently rather than erroring — the edit-in-dev affordance, the no-direct-deploy
	// alert and the fork banner all quietly lose their dev workspace. Retry rather than strand
	// the tab in that state.
	const WORKSPACE_LIST_RETRY_DELAYS_MS = [1000, 3000, 8000]
	async function setUserWorkspaceStore() {
		for (let attempt = 0; ; attempt++) {
			try {
				$usersWorkspaceStore = await WorkspaceService.listUserWorkspaces()
				return
			} catch (e) {
				if (attempt >= WORKSPACE_LIST_RETRY_DELAYS_MS.length) throw e
				console.error('could not load workspace list, retrying', e)
				await new Promise((r) => setTimeout(r, WORKSPACE_LIST_RETRY_DELAYS_MS[attempt]))
			}
		}
	}

	// Requests a page sent before the recovery moved it reject with "workspace <id> not found";
	// they are the deleted workspace's echo, not errors to show.
	const goneChecks = new Map<string, Promise<boolean>>()
	function workspaceGone(id: string): Promise<boolean> {
		let check = goneChecks.get(id)
		if (!check) {
			check = WorkspaceService.existsWorkspace({ requestBody: { id } }).then((e) => !e)
			check.catch(() => goneChecks.delete(id))
			goneChecks.set(id, check)
		}
		return check
	}

	// A fork deleted remotely while the tab was open leaves the client pointing at a
	// dead workspace id: every request 404s and members get logged out. The fork's
	// parent linkage lived only in its own (now deleted) row, so we mirror it to
	// localStorage while the fork is reachable (see forkParentMemory) and use it here
	// to send the user back to the parent. Returns true when it handled the situation
	// so the caller skips normal loading.
	async function tryRecoverFromDeletedWorkspace(workspaceId: string): Promise<boolean> {
		// Only forks are recoverable, identified two ways: the `wm-fork-` id prefix, or
		// a remembered parent. Neither alone is sufficient — dev-workspace forks carry
		// no prefix (only a remembered parent), while a non-member superadmin's fork has
		// the prefix but no remembered parent (the recorder only sees the user's own
		// membership-gated list). A workspace that is neither is left to normal loading.
		const parentId = getRememberedForkParent(workspaceId)
		if (parentId == undefined && !workspaceId.startsWith('wm-fork-')) return false

		// `exists` is not membership-gated, so it settles "is this workspace gone?"
		// identically for members, non-members and superadmins, and it requires a valid
		// session. Only a conclusive `false` means deleted: any rejection (expired
		// session, transient failure) is inconclusive and must leave the normal loading
		// path — including its genuine auth handling — untouched.
		let exists: boolean
		try {
			exists = !(await workspaceGone(workspaceId))
		} catch {
			return false
		}
		if (exists) return false

		forgetForkParent(workspaceId)

		// Send the user to the remembered parent, else to the last workspace they entered that is
		// not a fork; the picker only when neither is reachable, rather than the forced-logout
		// path this recovery exists to avoid.
		const fallbacks = [
			...(parentId != undefined ? [parentId] : []),
			...$visitedWorkspaces.filter(
				(id) => id !== workspaceId && id !== parentId && !id.startsWith('wm-fork-')
			)
		].slice(0, 3)
		for (const target of fallbacks) {
			switchWorkspace(target)
			const targetUser = await getUserExt(target)
			// Silent: a fork is deleted once its work is merged, so landing in its parent is the
			// expected outcome, not an error.
			if (targetUser) {
				$userStore = targetUser
				await goto('/')
				return true
			}
		}

		forgetWorkspace()
		sendUserToast(
			`Workspace ${workspaceId} is no longer available, please pick a workspace.`,
			'warning'
		)
		await goto('/user/workspaces')
		return true
	}

	// Storage is what a reload reads the workspace back from, so dropping only the store
	// leaves the same dead id waiting for the next load (see getWorkspaceFromStorage).
	function forgetWorkspace() {
		try {
			clearWorkspaceFromStorage()
		} catch (e) {
			console.error('Could not clear workspace storage', e)
		}
		workspaceStore.set(undefined)
	}

	// Throws on any `globalWhoami` rejection, which is the caller's cue to log out. The picker
	// redirect waits on that answer: navigating first leaves the logout's `rd` pointing at the
	// picker rather than at where the user was headed.
	async function loadWithoutWorkspace() {
		let user = await UserService.globalWhoami()
		noteSessionEmail(user.email)
		console.log(`Welcome back ${user.email}`)
		if (
			(!page.url.pathname.startsWith('/user/') || page.url.pathname.startsWith('/user/cli')) &&
			// The MCP consent page carries its own workspace picker, so it is left to
			// run without one. Nothing sets `$userStore` on this branch, which is why
			// that page must stay outside the (logged) layout — see its `@(root)` name.
			!page.url.pathname.startsWith('/oauth/mcp_authorize') &&
			// The hub import wizard asks for the destination itself, and may end in a
			// workspace that does not exist yet — bouncing it to the picker would
			// force the very choice it exists to make.
			!page.url.pathname.startsWith('/projects/import') &&
			!((user.devops || user.super_admin) && isInstanceRoute(page.url.pathname))
		) {
			goto(`/user/workspaces?rd=${encodeURIComponent(page.url.href.replace(page.url.origin, ''))}`)
		}
	}

	async function loadUser() {
		try {
			await refreshSuperadmin()

			if ($workspaceStore) {
				if (await tryRecoverFromDeletedWorkspace($workspaceStore)) {
					return
				}
				if ($userStore) {
					console.log(`Welcome back ${$userStore.username} to ${$workspaceStore}`)
				} else {
					const ws = $workspaceStore
					const user = await getUserExt(ws)
					// A switch mid-flight means this answers for the workspace we left, and
					// that switch has already started the fetch answering for the active
					// one: neither this role nor its failure describes where we are now.
					if ($workspaceStore !== ws) {
						return
					}
					if (!user) {
						// The persisted workspace outlives the session that chose it: a login link
						// signs a different account in while storage still names a workspace that
						// account is not a member of. This lookup answers about the workspace, never
						// about the session, so throwing here would log the new session out blind.
						forgetWorkspace()
						await loadWithoutWorkspace()
						return
					}
					$userStore = user
				}
			} else {
				await loadWithoutWorkspace()
			}
		} catch (e) {
			console.error(e)
			if (page.url.pathname != '/user/login' && page.url.pathname != '/user/logout') {
				const url = page.url
				console.log('logout 5', url.href.replace(url.origin, ''))
				await logoutWithRedirect(url.href.replace(url.origin, ''))
			}
		}
	}

	// The instance now requires two-factor authentication and this account has none: the
	// session is no longer renewed. Said once per page, with the way to keep it.
	let totpSetupWarned = false
	async function refreshSession(): Promise<void> {
		try {
			await UserService.refreshUserToken({ ifExpiringInLessThanS: 30 * 60 })
		} catch (e) {
			if (loginErrorDetail(e) !== TOTP_SETUP_REQUIRED) throw e
			if (totpSetupWarned) return
			totpSetupWarned = true
			sendUserToast(
				'This instance now requires two-factor authentication. Set it up to stay logged in: your session ends within 30 minutes otherwise.',
				'warning',
				[{ label: 'Set up', callback: () => (location.hash = USER_SETTINGS_HASH) }],
				undefined,
				30000
			)
		}
	}

	let interval: number | undefined = undefined
	onMount(() => {
		window.onunhandledrejection = (event: PromiseRejectionEvent) => {
			event.preventDefault()

			if (event.reason?.message) {
				const { message, body, status } = event.reason

				// A chunk gone from the server, typically a tab left open across an upgrade: a
				// component loaded on demand would otherwise silently never appear.
				if (chunkLoadErrors.some((m) => message.startsWith(m))) {
					console.warn(message)
					// In dev nothing is ever stale: this is a compile error, already on Vite's overlay.
					if (!import.meta.env.PROD || chunkLoadToastPath === location.pathname) return
					chunkLoadToastPath = location.pathname
					sendUserToast(
						'Part of the page failed to load, Windmill may have been updated',
						true,
						[{ label: 'Reload', callback: () => location.reload() }],
						undefined,
						15000
					)
					return
				}
				if (message === 'Missing service editorService') {
					console.error('Reloading the page to fix a Monaco Editor bug')
					location.reload()
					return
				}
				// Unhandled errors from Monaco Editor don't logout the user
				if (
					monacoEditorUnhandledErrors.includes(message) ||
					message.startsWith('Unable to figure out browser width and height') ||
					message.startsWith('Unable to read file') ||
					message.startsWith('Could not find source file')
				) {
					console.warn(message)
					return
				}
				if (message == 'Client not running') {
					sendUserToast(
						'Unrecoverable error for the smart assistant. Refresh the page to get the full experience again (This issue is WIP and will get fixed)',
						true
					)
					return
				}

				if (status == '401') {
					const url = page.url
					console.log('UNAUTHORIZED', url, url.href.replace(url.origin, ''), url.pathname)
					if (url.pathname != '/user/login' && url.pathname != '/user/logout') {
						console.log('logout 6', url.pathname, url.href.replace(url.origin, ''))
						logoutWithRedirect(url.href.replace(url.origin, ''))
						return
					} else {
						console.log('logout ignored')
						return
					}
				} else if (status == '403') {
					sendUserToast('An endpoint required a privilege which you do not have', true)
				} else {
					const missing = missingWorkspaceId(event.reason)
					if (missing) {
						workspaceGone(missing).then(
							(gone) => gone || sendUserToast(`${body}`, true),
							() => sendUserToast(`${body}`, true)
						)
					} else if (body) {
						sendUserToast(`${body}`, true)
					} else {
						sendUserToast(`${message}`, true)
					}
				}
			} else {
				console.error('Caught unhandled promise rejection without message', event.reason, event)
			}
		}
		setLicense()
		computeDrift()

		if (page.url.pathname != '/user/login') {
			setUserWorkspaceStore().catch((e) => console.error('could not load workspace list', e))
			loadUser()
			refreshSession()
		}

		let i = 0
		interval = setInterval(async () => {
			if (page.url.pathname != '/user/login') {
				i += 1

				// every 15 mins
				if (i % 3 == 0) {
					console.debug('Refreshing user token')
					// every 15 minutes check if session token is expiring in less than 30min
					await refreshSession()
				}

				try {
					const workspace = $workspaceStore
					const user = $userStore

					if (workspace && user) {
						const recheck = await recheckUserExt(workspace)
						const newUser = recheck.kind === 'user' ? recheck.user : undefined
						// Refreshes the workspace that was active when the tick started; a
						// switch mid-flight makes this answer describe the one we left.
						if ($workspaceStore !== workspace) {
							console.debug('workspace changed during user refresh, dropping')
						} else if (recheck.kind === 'signed_out') {
							const url = page.url
							if (url.pathname != '/user/logout') {
								await logoutWithRedirect(url.href.replace(url.origin, ''))
							}
						} else if (recheck.kind === 'failed') {
							console.warn('Could not refresh user, keeping the current one')
						} else if (!deepEqual(newUser, $userStore)) {
							userStore.set(newUser)
							console.info('refreshed user')
						} else {
							console.debug('user is the same')
						}
					}
				} catch (e) {
					console.error('Could not refresh user', e)
				}
			}
			// every 5 minues
		}, 300000)
	})

	onDestroy(() => {
		interval && clearInterval(interval)
	})

	const darkMode =
		window.localStorage.getItem('dark-mode') ??
		(window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light')

	if (darkMode === 'dark') {
		document.documentElement.classList.add('dark')
	} else {
		document.documentElement.classList.remove('dark')
	}

	applyDarkModeVariant()
</script>

{@render children?.()}
