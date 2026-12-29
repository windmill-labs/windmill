import { OpenAPI } from '$lib/gen'
import { readonly, writable } from 'svelte/store'

/** Mirrors `HUB_SEARCH_HEADER` in `windmill-api-embeddings`. */
const HUB_SEARCH_HEADER = 'x-windmill-hub-search'

const byText = writable(false)

/** Whether the last Hub script search only matched words, the server having no embeddings of the
 *  Hub's scripts. A property of the instance, so every picker shares it. */
export const hubSearchByText = readonly(byText)

OpenAPI.interceptors.response.use((response) => {
	const mode = response.headers.get(HUB_SEARCH_HEADER)
	if (mode) byText.set(mode === 'text')
	return response
})
