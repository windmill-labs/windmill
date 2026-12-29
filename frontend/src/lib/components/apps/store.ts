import { handoffStore } from '$lib/handoffStore'
import type { Policy } from '$lib/gen'

export const importStore = handoffStore<{ summary: string; value: any; policy: Policy }>()
