<script lang="ts">
	import { onMount } from 'svelte'
	import { OauthService } from '$lib/gen'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import Alert from '$lib/components/common/alert/Alert.svelte'
	import { Loader2 } from 'lucide-svelte'
	import { page } from '$app/state'
	import { urlParamsToObject } from '$lib/utils'
	import { postErrorToOpener, postToOpener, sendOAuthChannel } from '$lib/oauthChannel'
	import NativeOAuthCallback from '$lib/components/triggers/native/NativeOAuthCallback.svelte'
	import { decodeNativeOAuthState } from '$lib/components/triggers/native/utils'

	let client_name = page.params.client_name
	let error = page.url.searchParams.get('error')
	let code = page.url.searchParams.get('code') ?? undefined
	let oauthState = page.url.searchParams.get('state') ?? undefined
	// Integration trigger connections made with an instance client land on its one callback too.
	const nativeTrigger = !!oauthState && !!decodeNativeOAuthState(oauthState)

	type Outcome = { type: 'success'; [k: string]: unknown } | { type: 'error'; error: string }

	/** Shown when the result reached no window, which then has nothing to show for it. */
	let undelivered: Outcome | undefined = $state(undefined)

	type Delivery = { message: Outcome; channel?: string; openerOrigin?: string }

	/** A failure carries no return target, so it is looked up from the connect's state. */
	async function failure(error: string): Promise<Delivery> {
		const message: Outcome = { type: 'error', error }
		if (!oauthState) return { message }
		try {
			const { channel, opener_origin } = await OauthService.connectReturn({ state: oauthState })
			return { message, channel, openerOrigin: opener_origin }
		} catch {
			return { message }
		}
	}

	async function outcome(): Promise<Delivery> {
		if (error) {
			return failure(`Error trying to add ${client_name} connection: ${error}`)
		}
		if (!code || !oauthState) {
			return failure('Missing code or state as query params')
		}
		const params = Object.fromEntries(
			Array.from(Object.entries(urlParamsToObject(page.url.searchParams))).filter(
				([key]) => key !== 'code' && key !== 'state' && key !== 'error'
			)
		)
		try {
			const { channel, opener_origin, ...res } = await OauthService.connectCallback({
				clientName: client_name ?? '',
				requestBody: { code, state: oauthState, params }
			})
			return {
				message: { type: 'success', res, resource_type: client_name },
				channel,
				openerOrigin: opener_origin
			}
		} catch (e) {
			return failure(`Error trying to add ${client_name} connection: ${e.body}`)
		}
	}

	onMount(async () => {
		if (nativeTrigger) return
		const { message, channel, openerOrigin } = await outcome()
		// The success message carries the provider's tokens: it goes to the opening window on
		// this origin or on the one the server confirmed, or, when the provider severed
		// `window.opener`, to the channel that window named when it started the connect.
		if (postToOpener(message, openerOrigin)) {
			close()
		} else if (await sendOAuthChannel(channel, message)) {
			close()
		} else if (message.type === 'error' && postErrorToOpener(message)) {
			close()
		} else {
			undelivered = message
		}
	})
</script>

{#if nativeTrigger}
	<NativeOAuthCallback />
{:else}
	<CenteredPage>
		<PageHeader title="Connection to {client_name}" />
		{#if undelivered?.type === 'error'}
			<Alert type="error" title="Could not connect the account">{undelivered.error}</Alert>
		{:else if undelivered}
			<Alert type="warning" title="Connection not saved">
				The window this connection was started from is no longer waiting for it. Start the
				connection again from there.
			</Alert>
		{:else}
			<div class="mx-auto w-0">
				<Loader2 class="animate-spin" />
			</div>
		{/if}
	</CenteredPage>
{/if}
