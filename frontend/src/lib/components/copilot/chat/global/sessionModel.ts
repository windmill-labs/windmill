import { tryGetCurrentModel } from '$lib/aiStore'
import type { GlobalToolHelpers } from './core'

/** The session's model, re-read per call because it can change between turns. A known
 * text-only model fails the turn on the message that hands it a tool's images. */
export function sessionModel(helpers: unknown) {
	const sessionAi = (helpers as GlobalToolHelpers | undefined)?.sessionAi
	return sessionAi ? sessionAi().model : tryGetCurrentModel()
}
