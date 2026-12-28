import { handoffStore } from '$lib/handoffStore'
import type { NewScript } from '$lib/gen'

export const importScriptStore = handoffStore<NewScript>()
