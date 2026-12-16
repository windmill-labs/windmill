import type { ParamMatcher } from '@sveltejs/kit'
import { isItemPath } from '$lib/itemPath'

/** A rest parameter naming an item (`u/alice/script`, a hash, a job id). SvelteKit decodes the
 * parameter, so `%2F` and `%2e` arrive here as `/` and `.`: anything that would address another
 * API route when placed back in a request path does not match, and the route 404s. */
export const match: ParamMatcher = (param) => isItemPath(param)
