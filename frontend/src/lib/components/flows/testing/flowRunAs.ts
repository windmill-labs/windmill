import { deployOnBehalfOfQuestion } from '$lib/components/itemSettings/onBehalfOf'
import type { Flow, User } from '$lib/gen'
import { previewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'

type RunAs = Pick<Flow, 'on_behalf_of' | 'on_behalf_of_email'>

export function flowRunAs(user: Partial<User>, draft: RunAs, deployed: RunAs | undefined) {
	const me = user.username ? `u/${user.username}` : user.email
	const testAs = previewOnBehalfOf(user, draft.on_behalf_of, draft.on_behalf_of_email)
	const test = !testAs || testAs === me || testAs === user.email ? 'You' : testAs
	if (!deployed) return { test }

	const next = deployOnBehalfOfQuestion('flow', user, {
		email: draft.on_behalf_of_email,
		permissionedAs: draft.on_behalf_of,
		savedEmail: deployed.on_behalf_of_email,
		savedPermissionedAs: deployed.on_behalf_of,
		isNew: false
	})
	const fallback = 'Caller or trigger'
	const live = next.savedUser ?? fallback
	const after = next.on ? next.runsAs : fallback
	return { test, live, change: after !== live ? after : undefined }
}
