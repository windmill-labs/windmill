<script lang="ts">
	import { onMount } from 'svelte'
	import { OauthService } from '$lib/gen'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import { Loader2 } from 'lucide-svelte'
	import { sendUserToast } from '$lib/toast'
	import { page } from '$app/state'
	import { urlParamsToObject } from '$lib/utils'
	import NativeOAuthCallback from '$lib/components/triggers/native/NativeOAuthCallback.svelte'
	import { decodeNativeOAuthState } from '$lib/components/triggers/native/utils'

	let client_name = page.params.client_name
	let error = page.url.searchParams.get('error')
	let code = page.url.searchParams.get('code') ?? undefined
	let state = page.url.searchParams.get('state') ?? undefined
	// Integration trigger connections made with an instance client land on its one callback too.
	const nativeTrigger = !!state && !!decodeNativeOAuthState(state)

	/** The connect popup is opened from this instance's own pages, and the success message
	 * carries the provider's tokens: it is posted to this origin only. Without an opener it
	 * goes through localStorage, which the opening page reads and removes. */
	function relay(message: object) {
		if (window.opener) {
			window.opener.postMessage(message, window.location.origin)
		} else {
			localStorage.setItem('oauth-callback', JSON.stringify(message))
		}
	}

	onMount(async () => {
		if (nativeTrigger) return
		if (error) {
			sendUserToast(`Error trying to add ${client_name} connection: ${error}`, true)
			relay({
				type: 'error',
				error: `Error trying to add ${client_name} connection: ${error}`
			})
		} else if (code && state) {
			try {
				const params = Object.fromEntries(
					Array.from(Object.entries(urlParamsToObject(page.url.searchParams))).filter(
						([key]) => key !== 'code' && key !== 'state' && key !== 'error'
					)
				)
				const res = await OauthService.connectCallback({
					clientName: client_name ?? '',
					requestBody: { code, state, params }
				})
				sendUserToast('successful', false)
				relay({ type: 'success', res, resource_type: client_name })
			} catch (e) {
				sendUserToast(`Error trying to add ${client_name} connection: ${e.body}`, true)
				relay({ type: 'error', error: `Error parsing the response token, ${e.body}` })
			}
		} else {
			sendUserToast('Missing code or state as query params', true)
			relay({ type: 'error', error: 'Missing code or state as query params' })
		}
		close()
	})
</script>

{#if nativeTrigger}
	<NativeOAuthCallback />
{:else}
	<CenteredPage>
		<PageHeader title="Connection to {client_name} in progress" />
		<div class="mx-auto w-0">
			<Loader2 class="animate-spin" />
		</div>
	</CenteredPage>
{/if}
