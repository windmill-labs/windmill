import { noteSessionEmail } from './onboardingProfile'
import { accountSetup } from './components/sidebar/accountSetup.svelte'
import { UserService } from '$lib/gen'
import { clearStores } from './storeUtils'
import { clearPersistedCache } from './persistedCache.svelte'
import { forgetLastSession } from './lastSession'
import { clearHomeSnapshot } from './homeSnapshot'

// Note: logout and logoutWithRedirect have been moved to logoutKit.ts
// as they depend on SvelteKit navigation

// Every browser-storage entry that can hold a credential must go on logout. The impersonation
// backup is the impersonator's own auth token; `oauth-callback` and `mcp-oauth-callback` carry a
// connected account's token response when the OAuth popup had no opener to post it to;
// `test_dev_token` is the session token of the /test_dev pages.
function clearCredentialsFromStorage(): void {
	try {
		sessionStorage.removeItem('pre_impersonation_token')
		sessionStorage.removeItem('pre_impersonation_email')
		localStorage.removeItem('oauth-callback')
		localStorage.removeItem('mcp-oauth-callback')
		localStorage.removeItem('test_dev_token')
	} catch (e) {
		console.error('error interacting with browser storage', e)
	}
}

/**
 * Returns the identity provider's sign-out URL when the session signed in through an SSO
 * provider configured with one. Only an explicit sign-out should follow it: the provider may
 * itself load /user/logout (front-channel logout), and a session expiry is not a sign-out.
 */
export async function clearUser(): Promise<string | undefined> {
	try {
		// Before clearStores: the cache is found by the email it clears.
		await clearPersistedCache()
		forgetLastSession()
		clearHomeSnapshot()
		noteSessionEmail(undefined)
		accountSetup.reset()
		clearStores()
		clearCredentialsFromStorage()
		const res = await UserService.logout()
		if (typeof res === 'string' && /^https?:\/\//.test(res)) {
			return res
		}
	} catch (error) {}
	return undefined
}
