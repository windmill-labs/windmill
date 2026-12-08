import { OpenAPI } from '$lib/gen'
import { sendUserToast } from '$lib/toast'

/** What a deploy saved without, such as a CI test reference it dropped. Mirrors
 * `DEPLOY_WARNING_HEADER` in `windmill-api-scripts`. */
const DEPLOY_WARNING_HEADER = 'x-windmill-warning'

// Registered once for the session, so every deploy path shows it, not only the editor.
OpenAPI.interceptors.response.use((response) => {
	const raw = response.headers.get(DEPLOY_WARNING_HEADER)
	if (raw) {
		// Repeated headers arrive joined by ", "; the server percent-encodes each value's commas.
		for (const part of raw.split(', ')) {
			let message = part
			try {
				message = decodeURIComponent(part)
			} catch {}
			sendUserToast(message, 'warning', [], undefined, 15000)
		}
	}
	return response
})
