import { expect, it, vi } from 'vitest'
import { ScriptService } from '$lib/gen'
import { hubStepDescription, rememberHubStep } from './hubStepDescription'

it('keeps Hub descriptions specific to the selected version and current role', async () => {
	const path = 'hub/42/slack/send_message'
	const unrestricted = { hub: true, allowed: undefined, allows: () => true }
	const readOnly = { ...unrestricted, allows: (_: string, read?: boolean) => read === true }
	const top = vi.spyOn(ScriptService, 'getTopHubScripts').mockResolvedValue({ asks: [] })
	try {
		rememberHubStep({ path, app: 'slack', description: 'Post a message.', read_only: false })
		expect(await hubStepDescription(path, unrestricted)).toBe('Post a message.')
		expect(top).not.toHaveBeenCalled()
		expect(await hubStepDescription(path, readOnly)).toBeUndefined()
		expect(await hubStepDescription('hub/41/slack/send_message', unrestricted)).toBeUndefined()
	} finally {
		top.mockRestore()
	}
})
